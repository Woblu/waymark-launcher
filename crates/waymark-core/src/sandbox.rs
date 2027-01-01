//! Playing with the game shut in: mods can use the instance's own folder, the game's
//! files and what the player allows, and nothing else on the computer. They can't read
//! browsers, documents or the launcher's sign-in, and they never see the account's
//! token, only a stand-in that works for joining servers while the game runs.
//!
//! The walls are the operating system's own, set up by Modrinth's sandbox library in
//! `crates/modrinth-sandbox`.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

use modrinth_sandbox::api::{SandboxApiChild, SandboxApiLauncher, SandboxApiService};
use modrinth_sandbox::minecraft::{MinecraftCommand, setup_minecraft_command};
use modrinth_sandbox::{ElevationDeclined, PathRule, SandboxChild, SandboxEnv, SandboxStdio};
use serde::{Deserialize, Serialize};
use tokio::sync::{OnceCell, oneshot};
use uuid::Uuid;
use walkdir::WalkDir;

use crate::Core;
use crate::auth::Session;
use crate::brand::PRODUCT_NAME;
use crate::error::{Error, Result};
use crate::instance::Instance;
use crate::launch::Launch;
use crate::lock::{Lockfile, SHELVES, Source};

/// Windows keeps what a sandbox may open under this name, so it never changes.
const NAME: &str = "WaymarkLauncherSandbox";
/// Where the game asks for what it can't do by itself, on this computer only. The
/// Modrinth App uses 28881.
const PORT: u16 = 28917;
/// Folders the game fills by itself. Nothing in them is shared with other instances.
const ITS_OWN: [&str; 5] = ["saves", "logs", "screenshots", "crash-reports", "backups"];

/// Arguments the sandbox works out for itself, because its folders are different.
const REPLACED: [&str; 5] = [
    "-Djava.library.path=",
    "-Djna.tmpdir=",
    "-Dorg.lwjgl.system.SharedLibraryExtractPath=",
    "-Dio.netty.native.workdir=",
    "-Duser.home=",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SandboxMode {
    #[default]
    Never,
    /// Only with a mod or pack that didn't come from Modrinth or CurseForge.
    Unknown,
    Always,
}

/// When the game is shut in, and what it can reach then.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SandboxSettings {
    pub mode: SandboxMode,
    pub network: bool,
    /// The Downloads folder, to read.
    pub downloads: bool,
    /// The Documents folder, to read.
    pub documents: bool,
    /// Folders the game can read and change.
    pub folders: Vec<String>,
}

impl Default for SandboxSettings {
    fn default() -> Self {
        SandboxSettings {
            mode: SandboxMode::Never,
            network: true,
            downloads: false,
            documents: false,
            folders: Vec::new(),
        }
    }
}

/// Swaps the stand-in token for the real one when the game joins a server.
#[derive(Default)]
struct Tokens(Mutex<HashMap<Uuid, Arc<str>>>);

impl SandboxApiLauncher for Tokens {
    fn login(&self, uuid: Uuid, token: oneshot::Sender<Arc<str>>) {
        if let Some(known) = self.0.lock().expect("token list poisoned").get(&uuid) {
            let _ = token.send(known.clone());
        }
    }
}

static TOKENS: LazyLock<Arc<Tokens>> = LazyLock::new(Arc::default);
static SERVICE: LazyLock<SandboxApiService> =
    LazyLock::new(|| SandboxApiService::new(PORT, TOKENS.clone()));
static ENVIRONMENT: OnceCell<std::result::Result<SandboxEnv, String>> = OnceCell::const_new();

/// Has to run before anything else in a program that starts games. The sandbox starts
/// the program again for steps that need more rights, and then this does them and says
/// to stop there.
pub fn ran_as_helper() -> bool {
    match modrinth_sandbox::helper::run_default() {
        Ok(ran) => ran,
        Err(error) => {
            eprintln!("could not set up the sandbox: {error:#}");
            std::process::exit(1);
        }
    }
}

async fn environment() -> Result<SandboxEnv> {
    ENVIRONMENT
        .get_or_init(|| async { SandboxEnv::new().await.map_err(|e| format!("{e:#}")) })
        .await
        .clone()
        .map_err(|reason| {
            tracing::warn!(reason, "the sandbox isn't available");
            Error::Other(if cfg!(target_os = "linux") {
                "The sandbox needs Bubblewrap on Linux. Install the bubblewrap package, or turn the sandbox off for this instance.".into()
            } else {
                format!("The sandbox doesn't work on this computer: {reason}")
            })
        })
}

/// Whether Windows may ask for administrator rights. Checks of a development build turn
/// it off, since nobody is there to answer. The game then can't reach the launcher, so
/// it gets the session as it is.
pub(crate) fn may_ask() -> bool {
    !cfg!(debug_assertions) || std::env::var_os("WAYMARK_SANDBOX_QUIET").is_none()
}

/// A session the game can be given, with what keeps its token working.
pub(crate) struct StandIn {
    pub session: Session,
    keep: SandboxApiChild,
}

/// Swaps a session's token for one that means nothing outside this game.
pub(crate) fn stand_in(session: &Session) -> Result<StandIn> {
    let uuid = Uuid::parse_str(&session.uuid)
        .map_err(|_| Error::Other("this account's id couldn't be read".into()))?;
    TOKENS
        .0
        .lock()
        .expect("token list poisoned")
        .insert(uuid, session.access_token.as_str().into());
    let keep = SERVICE.clone().start(uuid);
    Ok(StandIn {
        session: Session {
            access_token: keep.get_dummy_access_token().to_string(),
            ..session.clone()
        },
        keep,
    })
}

/// Whether anything switched on in an instance didn't come from a store.
fn has_unknown(lock: &Lockfile) -> bool {
    SHELVES
        .iter()
        .flat_map(|kind| lock.shelf(*kind))
        .any(|entry| entry.enabled && entry.source == Source::Manual)
}

/// Java's arguments, taken apart where the sandbox has to put in its own.
#[derive(Debug, PartialEq, Eq)]
struct Parts {
    classpath: Vec<PathBuf>,
    java: Vec<String>,
    main: String,
    game: Vec<String>,
}

fn take_apart(args: &[String], main: &str) -> Option<Parts> {
    let flag = args
        .iter()
        .position(|arg| matches!(arg.as_str(), "-cp" | "-classpath" | "--class-path"))?;
    let classpath = std::env::split_paths(args.get(flag + 1)?).collect();
    let main = flag + 2 + args[flag + 2..].iter().position(|arg| arg == main)?;
    let java = args[..flag]
        .iter()
        .chain(&args[flag + 2..main])
        .filter(|arg| !REPLACED.iter().any(|ours| arg.starts_with(ours)))
        .cloned()
        .collect();
    Some(Parts {
        classpath,
        java,
        main: args[main].clone(),
        game: args[main + 1..].to_vec(),
    })
}

/// Files named in Java's arguments that it has to be able to read.
fn named_files(java: &[String]) -> Vec<PathBuf> {
    java.iter()
        .filter_map(|arg| {
            arg.strip_prefix("-javaagent:")
                .map(|agent| agent.split('=').next().unwrap_or(agent))
                .or_else(|| arg.strip_prefix("-Dlog4j.configurationFile="))
        })
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        .collect()
}

#[cfg(windows)]
fn links(path: &Path) -> std::io::Result<u32> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };

    let file = fs::File::open(path)?;
    let mut about = BY_HANDLE_FILE_INFORMATION::default();
    // The handle is open for as long as the call takes, and `about` is ours.
    let known = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &raw mut about) };
    if known == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(about.nNumberOfLinks)
}

#[cfg(unix)]
fn links(path: &Path) -> std::io::Result<u32> {
    use std::os::unix::fs::MetadataExt;
    Ok(u32::try_from(fs::metadata(path)?.nlink()).unwrap_or(u32::MAX))
}

/// Gives an instance files of its own where it shares them with the store or other
/// instances. A mod that rewrote a shared file would reach every instance with it, and
/// those may not be shut in.
fn own_files(game: &Path) -> Result<()> {
    let files = WalkDir::new(game)
        .min_depth(1)
        .into_iter()
        .filter_entry(|entry| {
            entry.depth() != 1
                || !ITS_OWN
                    .iter()
                    .any(|folder| entry.file_name().eq_ignore_ascii_case(folder))
        })
        .filter_map(std::result::Result::ok)
        .filter(|entry| entry.file_type().is_file());
    for file in files {
        if links(file.path())? > 1 {
            crate::store::unlink(file.path())?;
        }
    }
    Ok(())
}

impl Core {
    /// How an instance is shut in when it's played, or `None` if it isn't.
    pub(crate) fn sandbox_for(&self, instance: &Instance) -> Result<Option<SandboxSettings>> {
        let settings = match &instance.options.sandbox {
            Some(own) => own.clone(),
            None => self.settings()?.sandbox,
        };
        let on = match settings.mode {
            SandboxMode::Never => false,
            SandboxMode::Always => true,
            SandboxMode::Unknown => has_unknown(&self.lockfile(&instance.id)?),
        };
        Ok(on.then_some(settings))
    }

    /// Whether playing an instance shuts the game in.
    pub fn plays_in_sandbox(&self, id: &str) -> Result<bool> {
        Ok(self.sandbox_for(&self.instance(id)?)?.is_some())
    }

    /// Says why the sandbox can't be used here, if it can't.
    pub async fn sandbox_problem(&self) -> Option<String> {
        environment().await.err().map(|error| error.to_string())
    }

    /// Starts a game shut in. Windows asks the player for the rights that setting it up
    /// takes, which it does the first time.
    pub(crate) async fn start_shut_in(
        &self,
        instance: &Instance,
        launch: &Launch,
        settings: &SandboxSettings,
        stand_in: Option<StandIn>,
        env: Vec<(String, String)>,
    ) -> Result<SandboxChild> {
        let environment = environment().await?;
        // Versions before 1.6 find their folder through `APPDATA`, which Windows needs
        // for the sandbox itself.
        let parts = take_apart(&launch.args, &launch.main_class)
            .filter(|_| launch.appdata.is_none())
            .ok_or_else(|| {
                Error::Other("This version of Minecraft can't be played in the sandbox. Turn the sandbox off in this instance's settings.".into())
            })?;
        let runtime = launch
            .java
            .parent()
            .filter(|bin| bin.ends_with("bin"))
            .and_then(Path::parent)
            .ok_or_else(|| {
                Error::Other(
                    "The sandbox needs a full Java folder. Choose the java file in its bin folder."
                        .into(),
                )
            })?;
        let game = self.paths.game(&instance.id);
        let own = game.clone();
        tokio::task::spawn_blocking(move || own_files(&own))
            .await
            .map_err(|e| Error::Other(e.to_string()))??;

        let folders = directories::UserDirs::new();
        let allowed = |on: bool, folder: Option<&Path>| {
            folder
                .filter(|folder| on && folder.is_dir())
                .map(Path::to_path_buf)
        };
        let mut read = vec![self.paths.libraries()];
        read.extend(named_files(&parts.java));
        read.extend(allowed(
            settings.downloads,
            folders.as_ref().and_then(|user| user.download_dir()),
        ));
        read.extend(allowed(
            settings.documents,
            folders.as_ref().and_then(|user| user.document_dir()),
        ));

        let mut command = MinecraftCommand::default();
        command.sandbox_name = NAME.into();
        command.sandbox_description = format!("Minecraft played from {PRODUCT_NAME}").into();
        command.allow_elevation = may_ask();
        command.sandbox_api_child = stand_in.map(|stand_in| stand_in.keep);
        command.jre_path = runtime.to_path_buf();
        command.classpath = parts.classpath;
        command.natives_path = launch.natives.clone();
        command.assets_path = self.paths.assets();
        command.instance_path = game;
        command.persistent_dir = Some(self.paths.sandbox().join("home"));
        command.launcher_files_dir = Some(self.paths.sandbox().join("launcher"));
        command.read_only_paths = read;
        command.read_write_paths = settings
            .folders
            .iter()
            .map(PathBuf::from)
            .filter(|folder| folder.is_absolute() && folder.is_dir())
            .collect();
        // Folders the player allows can't open any of this to the game.
        command.path_rules = vec![
            PathRule::SoftBlock(self.paths.root().to_path_buf()),
            PathRule::HardBlock(self.paths.accounts()),
            PathRule::HardBlock(self.paths.settings()),
        ];
        command.allow_network = settings.network;
        command.jvm_args = parts.java.into_iter().map(Into::into).collect();
        command.main_class = parts.main.into();
        command.main_class_args = parts.game.into_iter().map(Into::into).collect();
        command.extra_environment = env
            .into_iter()
            .map(|(key, value)| (key.into(), value.into()))
            .collect();
        command.stdin = SandboxStdio::Null;
        command.stdout = SandboxStdio::Pipe;
        command.stderr = SandboxStdio::Pipe;

        let failed = |error: anyhow::Error| {
            tracing::warn!(error = format!("{error:#}"), "the sandbox didn't start");
            if error.chain().any(|cause| cause.is::<ElevationDeclined>()) {
                Error::Other("Windows has to allow the sandbox once before the game can start in it. Press Play again and choose Yes.".into())
            } else {
                Error::Other(format!("The sandbox couldn't start: {error:#}"))
            }
        };
        let command = setup_minecraft_command(command).await.map_err(failed)?;
        environment.spawn(command).await.map_err(failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lock::{Loader, LockedMod, Origin, Side};

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(ToString::to_string).collect()
    }

    fn entry(source: Source, enabled: bool) -> LockedMod {
        LockedMod {
            name: "Mod".into(),
            file: "mod.jar".into(),
            hash: "0".into(),
            size: 1,
            enabled,
            source,
            origin: Origin::Manual,
            side: Side::Both,
            version: None,
            icon: None,
            group: None,
            tags: Vec::new(),
            requires: Vec::new(),
            remote_hash: None,
        }
    }

    /// A program that says which of the files it's given it can read, and whether it can
    /// write next to them.
    const PROBE: &str = r#"
        import java.nio.file.*;
        public class Probe {
            public static void main(String[] args) {
                for (String arg : args) {
                    Path path = Path.of(arg);
                    boolean read = false, write = false;
                    try { Files.readAllBytes(path); read = true; } catch (Exception e) {}
                    try {
                        Files.writeString(path.resolveSibling("written"), "x");
                        write = true;
                    } catch (Exception e) {}
                    System.out.println("PROBE " + path.getFileName() + " " + read + " " + write);
                }
            }
        }
    "#;

    /// Runs a program the way a game is run and checks what's in reach. Needs a JDK.
    #[tokio::test]
    #[ignore = "sets up a sandbox on this computer and needs a JDK"]
    async fn live_a_shut_in_program_only_reaches_what_it_was_given() {
        use std::io::Read;

        // Nobody is here to answer Windows.
        unsafe { std::env::set_var("WAYMARK_SANDBOX_QUIET", "1") };
        let dir = tempfile::tempdir().unwrap();
        let core = Core::new(dir.path().join("root"), crate::event::silent()).unwrap();
        let instance = |name: &str| {
            core.register_instance(name, "1.21.4", Loader::default(), "1.21.4".into(), None)
                .unwrap()
        };
        let (own, other) = (instance("Own"), instance("Other"));
        let (allowed, private) = (dir.path().join("allowed"), dir.path().join("private"));
        let classes = core.paths.libraries();
        for folder in [&allowed, &private, &classes, &core.paths.natives("1.21.4")] {
            fs::create_dir_all(folder).unwrap();
        }
        let files = [
            (core.paths.game(&own.id).join("own.txt"), "true true"),
            (allowed.join("allowed.txt"), "true true"),
            (classes.join("library.txt"), "true false"),
            (core.paths.game(&other.id).join("other.txt"), "false false"),
            (private.join("private.txt"), "false false"),
            (core.paths.accounts(), "false false"),
        ];
        for (file, _) in &files {
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "secret").unwrap();
        }
        fs::write(classes.join("Probe.java"), PROBE).unwrap();
        let home = PathBuf::from(std::env::var("WAYMARK_JDK").expect("WAYMARK_JDK is a JDK 17"));
        let built = std::process::Command::new(home.join("bin/javac"))
            .arg(classes.join("Probe.java"))
            .status()
            .unwrap();
        assert!(built.success());

        let mut args = strings(&["-Xmx128M", "-cp", classes.to_str().unwrap(), "Probe"]);
        args.extend(files.iter().map(|(file, _)| file.display().to_string()));
        let launch = Launch {
            java: home
                .join("bin")
                .join(if cfg!(windows) { "javaw.exe" } else { "java" }),
            args,
            appdata: None,
            main_class: "Probe".into(),
            natives: core.paths.natives("1.21.4"),
        };
        let settings = SandboxSettings {
            mode: SandboxMode::Always,
            folders: vec![allowed.display().to_string()],
            ..SandboxSettings::default()
        };
        let mut child = core
            .start_shut_in(&own, &launch, &settings, None, Vec::new())
            .await
            .unwrap();
        let mut said = String::new();
        let mut out = child.stdout.take().unwrap();
        let mut wrong = child.stderr.take().unwrap();
        out.read_to_string(&mut said).unwrap();
        wrong.read_to_string(&mut said).unwrap();
        println!("{said}");
        assert!(child.wait().await.unwrap().success());
        for (file, reach) in &files {
            let name = file.file_name().unwrap().to_str().unwrap();
            assert!(said.contains(&format!("PROBE {name} {reach}")), "{name}");
        }
    }

    #[test]
    fn a_command_comes_apart_without_the_folders_the_sandbox_sets_itself() {
        let classpath = std::env::join_paths(["a.jar", "b.jar"]).unwrap();
        let args = strings(&[
            "-Xmx4096M",
            "-Djava.library.path=/natives",
            "-Djna.tmpdir=/natives",
            "-cp",
            classpath.to_str().unwrap(),
            "--add-opens",
            "java.base/java.lang=ALL-UNNAMED",
            "net.minecraft.client.main.Main",
            "--username",
            "net.minecraft.client.main.Main",
        ]);
        let parts = take_apart(&args, "net.minecraft.client.main.Main").unwrap();
        assert_eq!(
            parts,
            Parts {
                classpath: vec!["a.jar".into(), "b.jar".into()],
                java: strings(&[
                    "-Xmx4096M",
                    "--add-opens",
                    "java.base/java.lang=ALL-UNNAMED"
                ]),
                main: "net.minecraft.client.main.Main".into(),
                game: strings(&["--username", "net.minecraft.client.main.Main"]),
            }
        );
        assert_eq!(take_apart(&args, "another.Main"), None);
        assert_eq!(take_apart(&strings(&["-cp"]), "Main"), None);
    }

    #[test]
    fn only_a_switched_on_file_from_elsewhere_counts_as_unknown() {
        let store = Source::Modrinth {
            project: "p".into(),
            version: "v".into(),
        };
        let mut lock = Lockfile::new("1.21.4", Loader::default());
        lock.mods = vec![entry(store, true), entry(Source::Manual, false)];
        assert!(!has_unknown(&lock));
        lock.resource_packs = vec![entry(Source::Manual, true)];
        assert!(has_unknown(&lock));
    }

    #[test]
    fn an_instance_s_own_choice_comes_before_the_launcher_s() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::new(dir.path(), crate::event::silent()).unwrap();
        let mut instance = core
            .register_instance("Pack", "1.21.4", Loader::default(), "1.21.4".into(), None)
            .unwrap();
        let id = instance.id.clone();
        assert!(!core.plays_in_sandbox(&id).unwrap());

        let mut settings = core.settings().unwrap();
        settings.sandbox.mode = SandboxMode::Always;
        core.save_settings(&settings).unwrap();
        assert!(core.plays_in_sandbox(&id).unwrap());

        instance.options.sandbox = Some(SandboxSettings::default());
        core.save_instance(&instance).unwrap();
        assert!(!core.plays_in_sandbox(&id).unwrap());
    }

    #[test]
    fn a_shut_in_instance_stops_sharing_its_files() {
        let dir = tempfile::tempdir().unwrap();
        let shared = dir.path().join("store.jar");
        fs::write(&shared, "the mod").unwrap();
        let mut sealed = fs::metadata(&shared).unwrap().permissions();
        sealed.set_readonly(true);
        fs::set_permissions(&shared, sealed).unwrap();
        let game = dir.path().join("game");
        for folder in ["mods", "saves"] {
            fs::create_dir_all(game.join(folder)).unwrap();
            fs::hard_link(&shared, game.join(folder).join("a.jar")).unwrap();
        }

        own_files(&game).unwrap();

        let own = game.join("mods/a.jar");
        assert_eq!(links(&own).unwrap(), 1);
        fs::write(&own, "rewritten").unwrap();
        assert_eq!(fs::read_to_string(&shared).unwrap(), "the mod");
        // The game makes everything in here itself, so it isn't looked through.
        assert_eq!(links(&game.join("saves/a.jar")).unwrap(), 2);
    }
}
