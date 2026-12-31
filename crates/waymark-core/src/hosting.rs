//! Running an instance as a server on the player's own computer. It uses the
//! same folder the server export builds, and it never agrees to Minecraft's
//! EULA by itself: that takes the player's own tick, each time a server is
//! set up, after being shown where to read it.

use std::fs;
use std::net::{IpAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{Notify, mpsc};

use crate::Core;
use crate::error::{Error, Result};
use crate::event::{Event, Task};
use crate::gamelog::next_line_lossy;
use crate::install::safe_relative;
use crate::instance::Instance;
use crate::lock::Loader;
use crate::port_map;

const EULA_FILE: &str = "eula.txt";
const EULA_ACCEPTED: &str = "eula=true\n";
const PROPERTIES_FILE: &str = "server.properties";
const DEFAULT_PORT: u16 = 25565;
/// How long a server gets to save and close before it's stopped by force.
const STOP_TIMEOUT: Duration = Duration::from_secs(120);
/// What the launcher put in a server folder, and for which instance.
const RECORD_FILE: &str = "waymark-server.json";
/// Tells the start script nobody is there to press a key.
const HOSTED: &str = "WAYMARK_HOSTED";
/// The player's to edit, so a rebuild only adds these if they're missing.
const PLAYERS_OWN: [&str; 4] = ["config", "defaultconfigs", "kubejs", "user_jvm_args.txt"];

#[derive(Debug, Serialize, Deserialize)]
struct HostRecord {
    minecraft: String,
    loader: Loader,
    /// Names get reused, so this is what tells an instance from an earlier one.
    #[serde(with = "time::serde::rfc3339")]
    instance_created: OffsetDateTime,
    /// The mods the launcher copied in. Any others are the player's.
    mods: Vec<String>,
}

fn read_record(folder: &Path) -> Option<HostRecord> {
    serde_json::from_slice(&fs::read(folder.join(RECORD_FILE)).ok()?).ok()
}

/// Whether a server folder was made for this instance, not for one deleted since
/// that had the same name. Its world, and above all its EULA, aren't this one's.
fn made_for(instance: &Instance, folder: &Path) -> bool {
    if let Some(record) = read_record(folder) {
        return record.instance_created == instance.created_at;
    }
    // Folders from before there was a record. File times can be a moment behind.
    const SLACK: Duration = Duration::from_secs(5);
    fs::metadata(folder)
        .and_then(|meta| meta.created())
        .map_or(true, |made| {
            OffsetDateTime::from(made) + SLACK >= instance.created_at
        })
}

/// Start scripts end by waiting for a key, so a window opened by hand can be read.
/// Here that would keep a server that has stopped looking like it's running.
/// Forge's own script does it too.
fn skip_pause(folder: &Path) -> Result<()> {
    for name in ["start.bat", "run.bat"] {
        let path = folder.join(name);
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let fixed: String = text
            .split_inclusive('\n')
            .map(|line| {
                if line.trim().eq_ignore_ascii_case("pause") {
                    format!("if not defined {HOSTED} pause\r\n")
                } else {
                    line.to_string()
                }
            })
            .collect();
        if fixed != text {
            fs::write(path, fixed)?;
        }
    }
    Ok(())
}

/// Ends a server that wouldn't stop. The process started here is only the script,
/// and ending just that would leave the server itself running unseen.
async fn force_stop(child: &mut tokio::process::Child) {
    if cfg!(windows)
        && let Some(id) = child.id()
    {
        let mut command = Command::new("taskkill");
        command.args(["/T", "/F", "/PID", &id.to_string()]);
        crate::loaders::hide_console(&mut command);
        let _ = command.output().await;
    }
    let _ = child.kill().await;
}

/// How the running server is reached.
#[derive(Clone)]
pub(crate) struct Host {
    input: mpsc::UnboundedSender<String>,
    stop: Arc<Notify>,
}

/// A running server the player has opened to their friends.
#[derive(Clone)]
pub(crate) struct OpenHost {
    pub id: String,
    pub title: String,
    pub address: String,
    pub code: String,
    /// Whether the router agreed to pass the port through.
    pub internet: bool,
    pub port: u16,
    pub renewed: Instant,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostStatus {
    /// Whether the server folder has been built.
    pub ready: bool,
    pub eula_accepted: bool,
    pub running: bool,
    /// The address for people on the same network.
    pub address: Option<String>,
    pub port: u16,
    /// What friends were given, once the player opens this server to them.
    pub friends: Option<FriendAccess>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FriendAccess {
    pub address: String,
    /// False means only friends on the same network can reach it.
    pub internet: bool,
}

/// The computer's address on its own network. This sends nothing: connecting
/// a UDP socket only asks the system which route it would use.
fn local_address() -> Option<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    socket.local_addr().ok().map(|address| address.ip())
}

fn port_in(properties: &str) -> Option<u16> {
    properties.lines().find_map(|line| {
        line.trim()
            .strip_prefix("server-port=")?
            .trim()
            .parse()
            .ok()
    })
}

fn has_accepted(eula: &str) -> bool {
    eula.lines().any(|line| line.trim() == "eula=true")
}

impl Core {
    fn host_folder(&self, id: &str) -> PathBuf {
        self.paths
            .root()
            .join("servers")
            .join(format!("{id}-server"))
    }

    pub fn host_path(&self, id: &str) -> PathBuf {
        self.host_folder(id)
    }

    pub fn host_running(&self, id: &str) -> bool {
        self.hosts
            .lock()
            .expect("host list poisoned")
            .contains_key(id)
    }

    pub fn any_host_running(&self) -> bool {
        !self.hosts.lock().expect("host list poisoned").is_empty()
    }

    pub fn host_status(&self, id: &str) -> Result<HostStatus> {
        let instance = self.instance(id)?;
        let folder = self.host_folder(id);
        let ours = made_for(&instance, &folder);
        let eula = fs::read_to_string(folder.join(EULA_FILE)).unwrap_or_default();
        let properties = fs::read_to_string(folder.join(PROPERTIES_FILE)).unwrap_or_default();
        let port = port_in(&properties).unwrap_or(DEFAULT_PORT);
        let friends = self
            .open_host
            .lock()
            .expect("open host poisoned")
            .as_ref()
            .filter(|open| open.id == id)
            .map(|open| FriendAccess {
                address: open.address.clone(),
                internet: open.internet,
            });
        Ok(HostStatus {
            ready: ours && folder.join("start.bat").is_file(),
            eula_accepted: ours && has_accepted(&eula),
            running: self.host_running(id),
            address: local_address().map(|ip| format!("{ip}:{port}")),
            port,
            friends,
        })
    }

    /// Lets friends see a running server and join it, or takes that back. Opening
    /// it asks the router to pass its port through and gives friends this computer's
    /// internet address, so it only ever happens when the player asks.
    pub async fn open_host_to_friends(&self, id: &str, open: bool) -> Result<HostStatus> {
        if !open {
            self.close_host_to_friends().await;
            return self.host_status(id);
        }
        let status = self.host_status(id)?;
        if !status.running {
            return Err(Error::Other("start the server first".into()));
        }
        self.close_host_to_friends().await;
        let local = local_address()
            .ok_or_else(|| Error::Other("this computer isn't on a network".into()))?;
        let outside = port_map::open(local, status.port).await;
        let shared = OpenHost {
            id: id.to_string(),
            title: self.instance(id)?.name,
            internet: outside.is_some(),
            address: outside.unwrap_or_else(|| format!("{local}:{}", status.port)),
            code: self.share_code(id)?.code,
            port: status.port,
            renewed: Instant::now(),
        };
        *self.open_host.lock().expect("open host poisoned") = Some(shared);
        self.host_status(id)
    }

    pub(crate) async fn close_host_to_friends(&self) {
        let open = self.open_host.lock().expect("open host poisoned").take();
        if let Some(open) = open.filter(|open| open.internet) {
            port_map::close(open.port).await;
        }
    }

    /// Takes a server that has stopped back from friends, unless it's another one
    /// that's open to them.
    async fn close_stopped_host(&self, id: &str) {
        let open = self
            .open_host
            .lock()
            .expect("open host poisoned")
            .as_ref()
            .is_some_and(|open| open.id == id);
        if open {
            self.close_host_to_friends().await;
        }
    }

    /// Keeps the router's promise alive for as long as the server runs.
    pub(crate) async fn renew_open_host(&self) {
        let due = self
            .open_host
            .lock()
            .expect("open host poisoned")
            .as_ref()
            .filter(|open| open.internet && open.renewed.elapsed() >= port_map::RENEW_EVERY)
            .map(|open| open.port);
        let (Some(port), Some(local)) = (due, local_address()) else {
            return;
        };
        if port_map::open(local, port).await.is_some()
            && let Some(open) = self.open_host.lock().expect("open host poisoned").as_mut()
        {
            open.renewed = Instant::now();
        }
    }

    /// Builds the server folder, or brings its mods up to date. Worlds and
    /// server settings in an existing folder are left alone.
    pub async fn prepare_host(&self, id: &str) -> Result<HostStatus> {
        if self.host_running(id) {
            return Err(Error::Other("stop the server first".into()));
        }
        let instance = self.instance(id)?;
        let task = Task::start(
            &self.events,
            format!("Setting up a server for {}", instance.name),
        );
        match self.set_up_host(&instance, &task).await {
            Ok(()) => {
                task.finish();
                self.host_status(id)
            }
            Err(error) => {
                task.fail(error.to_string());
                Err(error)
            }
        }
    }

    async fn set_up_host(&self, instance: &Instance, task: &Task) -> Result<()> {
        let folder = self.host_folder(&instance.id);
        let script = folder.join("start.bat");
        if !script.is_file() || !made_for(instance, &folder) {
            clear_for_rebuild(&folder)?;
        }
        let record = read_record(&folder);
        let current = record.as_ref().is_some_and(|record| {
            record.minecraft == instance.minecraft && record.loader == instance.loader
        });
        if !script.is_file() || !current {
            self.build_host(instance, &folder, task).await?;
        }
        self.refresh_host(instance, &folder, record)
    }

    /// Builds the server beside its folder and moves it in, so a build that fails
    /// changes nothing. In a folder that already holds a server, this swaps the
    /// loader and Minecraft version and leaves the worlds and settings where they are.
    async fn build_host(&self, instance: &Instance, folder: &Path, task: &Task) -> Result<()> {
        let staging = folder.with_file_name(format!(".building-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&staging)?;
        let moved = match self.build_server(instance, &staging, task).await {
            Ok(built) => move_in(&built.folder, folder),
            Err(error) => Err(error),
        };
        let _ = fs::remove_dir_all(&staging);
        moved
    }

    /// Swaps the mods the launcher put there for the instance's current ones.
    fn refresh_host(
        &self,
        instance: &Instance,
        folder: &Path,
        record: Option<HostRecord>,
    ) -> Result<()> {
        let lock = self.lockfile(&instance.id)?;
        let mods = folder.join("mods");
        match record {
            Some(record) => {
                for name in record.mods {
                    match fs::remove_file(mods.join(safe_relative(&name)?)) {
                        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                            return Err(error.into());
                        }
                        _ => {}
                    }
                }
            }
            // No telling which were the player's, so they're all kept to one side.
            None if mods.is_dir() => {
                let stamp = OffsetDateTime::now_utc().unix_timestamp();
                fs::rename(&mods, folder.join(format!("mods-before-{stamp}")))?;
            }
            None => {}
        }
        let (kept, _) = crate::export::split_mods(&lock);
        for entry in &kept {
            self.store.place(
                &entry.hash,
                &mods.join(&entry.file),
                crate::store::Placement::Copy,
            )?;
        }
        let record = HostRecord {
            minecraft: instance.minecraft.clone(),
            loader: instance.loader.clone(),
            instance_created: instance.created_at,
            mods: kept.iter().map(|entry| entry.file.clone()).collect(),
        };
        crate::atomic::write(&folder.join(RECORD_FILE), &serde_json::to_vec(&record)?)?;
        Ok(())
    }

    /// Records that the player has accepted the EULA. Only ever called from
    /// their own action.
    pub fn accept_eula(&self, id: &str) -> Result<()> {
        let folder = self.host_folder(id);
        if !folder.is_dir() {
            return Err(Error::NotFound("this instance's server".into()));
        }
        fs::write(folder.join(EULA_FILE), EULA_ACCEPTED)?;
        Ok(())
    }

    pub fn start_host(&self, id: &str) -> Result<()> {
        if self.host_running(id) {
            return Err(Error::Other("this server is already running".into()));
        }
        let status = self.host_status(id)?;
        if !status.ready {
            return Err(Error::Other("set up the server first".into()));
        }
        if !status.eula_accepted {
            return Err(Error::Other(
                "the Minecraft EULA has to be accepted first".into(),
            ));
        }
        let folder = self.host_folder(id);
        skip_pause(&folder)?;
        let mut command = if cfg!(windows) {
            let mut command = Command::new("cmd");
            command.arg("/C").arg("start.bat");
            command
        } else {
            let mut command = Command::new("sh");
            command.arg("start.sh");
            command
        };
        command
            .current_dir(&folder)
            .env(HOSTED, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        crate::loaders::hide_console(&mut command);
        let mut child = command.spawn()?;

        let log_key = format!("server:{id}");
        for (stream, error) in [
            (child.stdout.take().map(boxed), false),
            (child.stderr.take().map(boxed), true),
        ] {
            let Some(stream) = stream else { continue };
            let (events, key) = (self.events.clone(), log_key.clone());
            tokio::spawn(async move {
                let mut lines = BufReader::new(stream);
                while let Some(line) = next_line_lossy(&mut lines).await {
                    events(Event::GameLog {
                        instance: key.clone(),
                        line,
                        error,
                    });
                }
            });
        }

        let (input, mut commands) = mpsc::unbounded_channel::<String>();
        let stop = Arc::new(Notify::new());
        self.hosts.lock().expect("host list poisoned").insert(
            id.to_string(),
            Host {
                input,
                stop: stop.clone(),
            },
        );

        let core = self.clone();
        let id = id.to_string();
        let mut stdin = child.stdin.take();
        tokio::spawn(async move {
            let finished = async {
                loop {
                    tokio::select! {
                        status = child.wait() => return status.ok(),
                        Some(line) = commands.recv() => {
                            if let Some(pipe) = stdin.as_mut() {
                                let _ = pipe.write_all(format!("{line}\n").as_bytes()).await;
                                let _ = pipe.flush().await;
                            }
                        }
                        () = stop.notified() => {
                            if let Some(pipe) = stdin.as_mut() {
                                let _ = pipe.write_all(b"stop\n").await;
                                let _ = pipe.flush().await;
                            }
                            match tokio::time::timeout(STOP_TIMEOUT, child.wait()).await {
                                Ok(status) => return status.ok(),
                                Err(_) => {
                                    force_stop(&mut child).await;
                                    return None;
                                }
                            }
                        }
                    }
                }
            };
            finished.await;
            core.hosts.lock().expect("host list poisoned").remove(&id);
            core.close_stopped_host(&id).await;
            (core.events)(Event::ServerStopped { instance: id });
        });
        Ok(())
    }

    /// Asks the server to save and close.
    pub fn stop_host(&self, id: &str) -> Result<()> {
        let hosts = self.hosts.lock().expect("host list poisoned");
        let host = hosts
            .get(id)
            .ok_or_else(|| Error::Other("this server isn't running".into()))?;
        host.stop.notify_one();
        Ok(())
    }

    /// Asks every server to save and close, and waits until they have. For when the
    /// launcher itself is closing, since nothing else could stop them afterwards.
    pub async fn stop_all_hosts(&self) {
        for host in self.hosts.lock().expect("host list poisoned").values() {
            host.stop.notify_one();
        }
        while self.any_host_running() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    pub fn host_command(&self, id: &str, line: &str) -> Result<()> {
        let hosts = self.hosts.lock().expect("host list poisoned");
        let host = hosts
            .get(id)
            .ok_or_else(|| Error::Other("this server isn't running".into()))?;
        host.input
            .send(line.to_string())
            .map_err(|_| Error::Other("this server isn't running".into()))
    }
}

fn boxed<R: tokio::io::AsyncRead + Send + Unpin + 'static>(
    stream: R,
) -> Box<dyn tokio::io::AsyncRead + Send + Unpin> {
    Box::new(stream)
}

/// Moves a fresh build into a server folder. The start script goes last, because
/// it's what marks the folder as ready.
fn move_in(built: &Path, folder: &Path) -> Result<()> {
    fs::create_dir_all(folder)?;
    let mut names: Vec<_> = fs::read_dir(built)?
        .map(|entry| Ok(entry?.file_name()))
        .collect::<std::io::Result<_>>()?;
    names.sort_by_key(|name| name == "start.bat");
    for name in names {
        let target = folder.join(&name);
        let keep = name == "mods" || PLAYERS_OWN.iter().any(|own| name == *own);
        if target.exists() && keep {
            continue;
        }
        if target.is_dir() {
            fs::remove_dir_all(&target)?;
        } else if target.exists() {
            fs::remove_file(&target)?;
        }
        crate::atomic::rename(&built.join(&name), &target)?;
    }
    Ok(())
}

/// Makes way for a fresh server folder. A half-built one goes, but one that
/// holds a world is set aside under a new name instead, because a missing
/// start script (an antivirus quarantine, say) is no reason to lose a world.
fn clear_for_rebuild(folder: &std::path::Path) -> Result<()> {
    if !folder.exists() {
        return Ok(());
    }
    let has_world = walkdir::WalkDir::new(folder)
        .max_depth(3)
        .into_iter()
        .filter_map(|entry| entry.ok())
        .any(|entry| entry.file_name() == "level.dat");
    if has_world {
        let name = folder
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let stamp = time::OffsetDateTime::now_utc().unix_timestamp();
        let aside = folder.with_file_name(format!("{name}-kept-{stamp}"));
        fs::rename(folder, &aside)?;
        tracing::warn!(kept = %aside.display(), "server folder had no start script; its worlds were set aside");
    } else {
        fs::remove_dir_all(folder)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lock::Loader;

    #[test]
    fn a_server_folder_with_a_world_is_set_aside_not_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("abc-server");
        fs::create_dir_all(folder.join("world")).unwrap();
        fs::write(folder.join("world/level.dat"), b"precious").unwrap();

        clear_for_rebuild(&folder).unwrap();

        assert!(!folder.exists());
        let kept: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .collect();
        assert_eq!(kept.len(), 1);
        assert!(
            kept[0]
                .file_name()
                .to_string_lossy()
                .starts_with("abc-server-kept-")
        );
        assert_eq!(
            fs::read(kept[0].path().join("world/level.dat")).unwrap(),
            b"precious"
        );
    }

    #[test]
    fn a_half_built_server_folder_is_cleared() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("abc-server");
        fs::create_dir_all(folder.join("libraries")).unwrap();
        clear_for_rebuild(&folder).unwrap();
        assert!(fs::read_dir(dir.path()).unwrap().next().is_none());
    }

    fn setup() -> (tempfile::TempDir, Core, String) {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::new(dir.path(), crate::event::silent()).unwrap();
        let instance = core
            .register_instance("Test", "1.21.4", Loader::default(), "x".into(), None)
            .unwrap();
        (dir, core, instance.id)
    }

    #[test]
    fn reads_the_port_from_server_properties() {
        assert_eq!(port_in("motd=hi\nserver-port=25570\n"), Some(25570));
        assert_eq!(port_in("motd=hi\n"), None);
        assert_eq!(port_in("server-port=nonsense"), None);
    }

    #[test]
    fn the_eula_only_counts_when_it_says_true() {
        assert!(has_accepted("#comment\neula=true\n"));
        assert!(!has_accepted("#eula=true\neula=false\n"));
        assert!(!has_accepted(""));
    }

    #[tokio::test]
    async fn a_server_never_starts_without_the_eula() {
        let (_dir, core, id) = setup();
        assert!(core.start_host(&id).is_err(), "nothing is set up yet");
        let folder = core.host_folder(&id);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("start.bat"), "exit\n").unwrap();
        fs::write(folder.join("eula.txt"), "eula=false\n").unwrap();

        let refused = core.start_host(&id).unwrap_err().to_string();
        assert!(refused.contains("EULA"), "{refused}");
        assert!(!core.host_status(&id).unwrap().eula_accepted);

        core.accept_eula(&id).unwrap();
        assert!(core.host_status(&id).unwrap().eula_accepted);
    }

    #[test]
    fn a_new_loader_moves_in_around_the_world_and_settings() {
        let dir = tempfile::tempdir().unwrap();
        let (built, folder) = (dir.path().join("new"), dir.path().join("server"));
        let write = |root: &Path, path: &str, text: &str| {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        for (path, text) in [
            ("start.bat", "old"),
            ("libraries/old.jar", "old"),
            ("config/mine.toml", "mine"),
            ("mods/extra.jar", "mine"),
            ("world/level.dat", "mine"),
            ("eula.txt", "eula=true"),
        ] {
            write(&folder, path, text);
        }
        for path in [
            "start.bat",
            "libraries/new.jar",
            "config/mine.toml",
            "mods/a.jar",
        ] {
            write(&built, path, "new");
        }
        move_in(&built, &folder).unwrap();

        let read = |path: &str| fs::read_to_string(folder.join(path)).ok();
        assert_eq!(read("start.bat").as_deref(), Some("new"));
        assert_eq!(read("libraries/new.jar").as_deref(), Some("new"));
        assert_eq!(read("libraries/old.jar"), None);
        for kept in ["config/mine.toml", "mods/extra.jar", "world/level.dat"] {
            assert_eq!(read(kept).as_deref(), Some("mine"), "{kept}");
        }
        assert_eq!(read("eula.txt").as_deref(), Some("eula=true"));
    }

    #[test]
    fn updating_mods_leaves_the_ones_the_player_added_to_the_server() {
        let (_dir, core, id) = setup();
        let instance = core.instance(&id).unwrap();
        let folder = core.host_folder(&id);
        let mods = folder.join("mods");
        fs::create_dir_all(&mods).unwrap();
        fs::write(mods.join("unknown.jar"), b"x").unwrap();

        // Without a record nobody can say whose that mod is, so it's set aside.
        core.refresh_host(&instance, &folder, None).unwrap();
        assert!(!mods.join("unknown.jar").exists());
        let aside = fs::read_dir(&folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| path.join("unknown.jar").is_file());
        assert!(aside.is_some());

        fs::create_dir_all(&mods).unwrap();
        fs::write(mods.join("theirs.jar"), b"x").unwrap();
        fs::write(mods.join("ours.jar"), b"x").unwrap();
        let mut record = read_record(&folder).unwrap();
        record.mods = vec!["ours.jar".into(), "already-gone.jar".into()];
        core.refresh_host(&instance, &folder, Some(record)).unwrap();
        assert!(mods.join("theirs.jar").is_file());
        assert!(!mods.join("ours.jar").exists());
    }

    #[test]
    fn a_new_instance_does_not_inherit_an_old_one_s_server_or_eula() {
        let (_dir, core, id) = setup();
        let mut instance = core.instance(&id).unwrap();
        let folder = core.host_folder(&id);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("start.bat"), "x").unwrap();
        fs::write(folder.join(EULA_FILE), EULA_ACCEPTED).unwrap();
        core.refresh_host(&instance, &folder, None).unwrap();
        let status = core.host_status(&id).unwrap();
        assert!(status.ready && status.eula_accepted);

        instance.created_at += Duration::from_secs(60);
        core.save_instance(&instance).unwrap();
        let status = core.host_status(&id).unwrap();
        assert!(!status.ready && !status.eula_accepted);
        fs::remove_file(folder.join(RECORD_FILE)).unwrap();
        assert!(
            !core.host_status(&id).unwrap().ready,
            "nor without a record"
        );
    }

    #[tokio::test]
    async fn a_running_server_takes_commands_and_stops() {
        let (_dir, core, id) = setup();
        let folder = core.host_folder(&id);
        fs::create_dir_all(&folder).unwrap();
        // Stands in for a server: prints a line, then waits for its console to close.
        fs::write(
            folder.join("start.bat"),
            "@echo ready\r\n@set /p line=\r\n@echo got %line%\r\npause\r\n",
        )
        .unwrap();
        fs::write(
            folder.join("start.sh"),
            "echo ready\nread line\necho got $line\n",
        )
        .unwrap();
        fs::write(folder.join("eula.txt"), EULA_ACCEPTED).unwrap();

        core.start_host(&id).unwrap();
        assert!(core.host_running(&id));
        assert!(core.start_host(&id).is_err(), "only one at a time");
        core.stop_host(&id).unwrap();

        for _ in 0..200 {
            if !core.host_running(&id) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(!core.host_running(&id));
    }
}
