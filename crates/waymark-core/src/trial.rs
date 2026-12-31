//! A scratch copy of an instance, where the game is started out of sight with one set
//! of mods after another. The real instance isn't touched, so its settings and worlds
//! are safe from mods that turn out not to work, and the player can go on using it.
//!
//! Mods are links into the store, so changing the set takes no time or disk space.

use std::future::Future;

use crate::error::Result;
use crate::lock::Lockfile;

/// How a start went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Loaded,
    Failed {
        reason: String,
        /// Everything the game wrote about it.
        text: String,
    },
    /// Closed with no crash report or loader error. On a hidden desktop that is as
    /// likely the graphics or sound driver as a mod.
    #[cfg_attr(not(windows), allow(dead_code))]
    Unexplained,
    OutOfTime,
    Cancelled,
}

/// Starts a game with the mods of a lockfile. The searches are written against this,
/// so tests can answer for the game.
pub(crate) trait Starts: Send {
    fn start(&mut self, lock: &Lockfile) -> impl Future<Output = Result<Outcome>> + Send;
}

#[cfg(windows)]
pub(crate) use hidden::Trial;

#[cfg(windows)]
mod hidden {
    use std::collections::BTreeMap;
    use std::ffi::OsString;
    use std::fs;
    use std::io::{Read, Seek, SeekFrom};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::{Duration, Instant, SystemTime};

    use tokio::sync::Notify;
    use walkdir::WalkDir;

    use super::{Outcome, Starts};
    use crate::Core;
    use crate::auth::Session;
    use crate::content::{ContentKind, remove_if_there};
    use crate::crash;
    use crate::error::{Error, Result};
    use crate::event::Task;
    use crate::hidden_game::HiddenGame;
    use crate::instance::Instance;
    use crate::lock::{Lockfile, UNPACKED, content_folder};
    use crate::paths::TRIAL;
    use crate::store::{Placement, Store};
    use crate::waymarks::{TRACKED_FILES, is_linked};

    /// How long one start may take. Big packs need minutes, more so at low priority.
    const LIMIT: Duration = Duration::from_secs(420);

    const LOG: &str = "start.log";
    /// Lines that mean it's over. Loaders often show these in an error window and
    /// wait for a click, which nobody could give on this desktop, so waiting for
    /// the game to exit isn't enough.
    const BROKEN: [&str; 8] = [
        "Some of your mods are incompatible",
        "Incompatible mods found",
        "Could not execute entrypoint",
        "Failed to create mod instance",
        "LoadingFailedException",
        "Missing or unsupported mandatory dependencies",
        "---- Minecraft Crash Report ----",
        "Crash report saved to",
    ];
    /// How long the game has to stay up once loaded, because some mods fail just afterwards.
    const SETTLE: Duration = Duration::from_secs(15);
    /// How long it gets to finish writing down what went wrong.
    const LAST_WORDS: Duration = Duration::from_secs(3);
    const TICK: Duration = Duration::from_secs(1);
    /// Enough of the last read to catch a line split across two.
    const OVERLAP: usize = 80;

    /// Copied afresh for every start. A newer version of a mod can rewrite its settings
    /// in a way the older one can't read, and that would look like the older one's fault.
    const SETTINGS: [&str; 3] = ["config", "defaultconfigs", "kubejs"];
    /// What the game doesn't need to start. Packs come from the store like mods do.
    const LEFT_OUT: [&str; 9] = [
        "mods",
        "resourcepacks",
        "shaderpacks",
        "saves",
        "logs",
        "crash-reports",
        "screenshots",
        "backups",
        "downloads",
    ];
    /// Bigger folders are maps and caches, which mods make again.
    const TOO_BIG: u64 = 256 * 1024 * 1024;

    pub(crate) struct Trial<'a> {
        core: Core,
        /// The instance under the copy's id.
        instance: Instance,
        original: PathBuf,
        session: Session,
        stop: Arc<Notify>,
        task: &'a Task,
        /// Shown while the game starts.
        pub saying: String,
        /// The store files in the copy now.
        placed: BTreeMap<PathBuf, String>,
    }

    impl<'a> Trial<'a> {
        /// Copies what the game needs from an instance, which has to be claimed meanwhile.
        pub async fn new(
            core: &Core,
            instance: &Instance,
            session: Session,
            stop: Arc<Notify>,
            task: &'a Task,
        ) -> Result<Trial<'a>> {
            let mut copy = instance.clone();
            copy.id = format!("{TRIAL}{}", uuid::Uuid::new_v4().simple());
            let trial = Trial {
                core: core.clone(),
                original: core.paths.game(&instance.id),
                instance: copy,
                session,
                stop,
                task,
                saying: "Checking that the game still starts".into(),
                placed: BTreeMap::new(),
            };
            let lock = core.lockfile(&instance.id)?;
            let (from, to) = (trial.original.clone(), trial.game());
            tokio::task::spawn_blocking(move || copy_game(&from, &to, &lock))
                .await
                .map_err(|error| Error::Other(error.to_string()))??;
            Ok(trial)
        }

        fn game(&self) -> PathBuf {
            self.core.paths.game(&self.instance.id)
        }

        async fn watch(&self) -> Result<Outcome> {
            let launch = self
                .core
                .prepare_launch(&self.instance, &self.session, None, self.task)
                .await?;
            let game_dir = self.game();
            let log = self.core.paths.instance(&self.instance.id).join(LOG);
            let mut environ: Vec<(OsString, OsString)> = self
                .instance
                .options
                .env
                .iter()
                .map(|(key, value)| (key.into(), value.into()))
                .collect();
            if let Some(folder) = &launch.appdata {
                environ.push(("APPDATA".into(), folder.into()));
            }
            self.task.progress(0, 1, &self.saying);
            let began = SystemTime::now();
            let started = Instant::now();
            let game = HiddenGame::start(&launch.java, &launch.args, &environ, &game_dir, &log)?;
            let mut tail = LogTail {
                seen: 0,
                kept: String::new(),
            };
            let mut loaded: Option<Instant> = None;
            loop {
                tokio::select! {
                    () = self.stop.notified() => {
                        game.stop();
                        return Ok(Outcome::Cancelled);
                    }
                    () = tokio::time::sleep(TICK) => {}
                }
                let fresh = tail.read(&log).unwrap_or_default();
                let broken = broken_line(&fresh);
                if broken.is_some() || game.exited() {
                    let since = Instant::now();
                    while !game.exited() && since.elapsed() < LAST_WORDS {
                        tokio::time::sleep(TICK).await;
                    }
                    game.stop();
                    let written = fs::read(&log).unwrap_or_default();
                    let text = crash::written(&game_dir, began, &String::from_utf8_lossy(&written));
                    return Ok(match crash::headline(&text).or(broken) {
                        Some(reason) if !crash::blames_driver(&text) => {
                            Outcome::Failed { reason, text }
                        }
                        _ => Outcome::Unexplained,
                    });
                }
                if loaded.is_none() && crash::got_through_loading(&fresh) {
                    loaded = Some(Instant::now());
                }
                if loaded.is_some_and(|at| at.elapsed() >= SETTLE) {
                    game.stop();
                    return Ok(Outcome::Loaded);
                }
                if started.elapsed() >= LIMIT {
                    game.stop();
                    return Ok(Outcome::OutOfTime);
                }
            }
        }
    }

    impl Starts for Trial<'_> {
        async fn start(&mut self, lock: &Lockfile) -> Result<Outcome> {
            let (from, to, store) = (self.original.clone(), self.game(), self.core.store.clone());
            let (placed, lock) = (std::mem::take(&mut self.placed), lock.clone());
            self.placed = tokio::task::spawn_blocking(move || {
                copy_settings(&from, &to)?;
                place(&to, &store, placed, &lock)
            })
            .await
            .map_err(|error| Error::Other(error.to_string()))??;
            self.watch().await
        }
    }

    impl Drop for Trial<'_> {
        fn drop(&mut self) {
            let folder = self.core.paths.instance(&self.instance.id);
            // Virus scanners hold on to jars for a moment after the game lets go.
            // What still can't be removed goes at the next start of the launcher.
            std::thread::spawn(move || {
                for _ in 0..10 {
                    if fs::remove_dir_all(&folder).is_ok() || !folder.exists() {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(500));
                }
            });
        }
    }

    impl Core {
        /// Removes copies left behind by a launcher that was closed in the middle.
        pub(crate) fn clear_trials(&self) {
            let folder = self.paths.trials();
            if folder.exists()
                && let Err(error) = fs::remove_dir_all(&folder)
            {
                tracing::warn!(%error, "could not clear out old test copies");
            }
        }
    }

    fn copy_game(from: &Path, to: &Path, lock: &Lockfile) -> Result<()> {
        fs::create_dir_all(to.join("mods"))?;
        for entry in fs::read_dir(from)? {
            let path = entry?.path();
            let Some(name) = path.file_name().map(|name| name.to_string_lossy()) else {
                continue;
            };
            let settings = SETTINGS.contains(&&*name) || TRACKED_FILES.contains(&&*name);
            if !settings && !LEFT_OUT.contains(&&*name) && !is_linked(&path) {
                copy(&path, &to.join(&*name))?;
            }
        }
        // Old loaders keep more in the mods folder than the lockfile lists.
        let Ok(mods) = fs::read_dir(from.join("mods")) else {
            return Ok(());
        };
        for entry in mods {
            let path = entry?.path();
            let Some(name) = path.file_name().map(|name| name.to_string_lossy()) else {
                continue;
            };
            let known = lock.mods.iter().any(|entry| entry.disk_name() == name);
            if !known && !name.ends_with(".disabled") {
                copy(&path, &to.join("mods").join(&*name))?;
            }
        }
        Ok(())
    }

    fn copy_settings(from: &Path, to: &Path) -> Result<()> {
        for name in SETTINGS.iter().chain(&TRACKED_FILES) {
            let (from, to) = (from.join(name), to.join(name));
            if to.is_dir() {
                fs::remove_dir_all(&to)?;
            }
            if from.exists() {
                copy(&from, &to)?;
            }
        }
        Ok(())
    }

    /// Copies a file, or a folder unless it's too big to be worth it.
    fn copy(from: &Path, to: &Path) -> Result<()> {
        if from.is_file() {
            fs::copy(from, to)?;
            return Ok(());
        }
        let mut size = 0;
        let mut files = Vec::new();
        // Something that can't be read is left out like something too big is.
        for entry in WalkDir::new(from)
            .into_iter()
            .filter_map(|entry| entry.ok())
        {
            if entry.file_type().is_file() {
                size += entry.metadata().map_or(0, |meta| meta.len());
                if size > TOO_BIG {
                    return Ok(());
                }
                files.push(entry.into_path());
            }
        }
        fs::create_dir_all(to)?;
        for file in files {
            let Ok(relative) = file.strip_prefix(from) else {
                continue;
            };
            let target = to.join(relative);
            if let Some(folder) = target.parent() {
                fs::create_dir_all(folder)?;
            }
            fs::copy(&file, target)?;
        }
        Ok(())
    }

    /// Swaps the store files in the copy for the ones `lock` has switched on.
    fn place(
        game: &Path,
        store: &Store,
        placed: BTreeMap<PathBuf, String>,
        lock: &Lockfile,
    ) -> Result<BTreeMap<PathBuf, String>> {
        let wanted: BTreeMap<PathBuf, String> = lock
            .everything()
            .filter(|(kind, entry)| {
                *kind != ContentKind::DataPack && entry.enabled && !entry.hash.starts_with(UNPACKED)
            })
            .map(|(kind, entry)| {
                let path = content_folder(kind, entry).join(&entry.file);
                (path, entry.hash.clone())
            })
            .collect();
        for (path, hash) in &placed {
            if wanted.get(path) != Some(hash) {
                remove_if_there(&game.join(path))?;
            }
        }
        for (path, hash) in &wanted {
            if placed.get(path) != Some(hash) {
                store.place(hash, &game.join(path), Placement::Link)?;
            }
        }
        Ok(wanted)
    }

    /// What has been written since the last look, with a little of what came before.
    struct LogTail {
        seen: u64,
        kept: String,
    }

    impl LogTail {
        fn read(&mut self, path: &Path) -> Option<String> {
            let mut file = fs::File::open(path).ok()?;
            file.seek(SeekFrom::Start(self.seen)).ok()?;
            let mut bytes = Vec::new();
            self.seen += file.read_to_end(&mut bytes).ok()? as u64;
            let fresh = format!("{}{}", self.kept, String::from_utf8_lossy(&bytes));
            let tail = fresh.len().saturating_sub(OVERLAP);
            let tail = (tail..=fresh.len())
                .find(|at| fresh.is_char_boundary(*at))
                .unwrap_or(fresh.len());
            self.kept = fresh[tail..].to_string();
            Some(fresh)
        }
    }

    /// The game's own words for what went wrong. Newer versions log as XML, so the
    /// line is taken from the first of the tags around it that holds any text.
    fn broken_line(text: &str) -> Option<String> {
        let line = text
            .lines()
            .find(|line| BROKEN.iter().any(|mark| line.contains(mark)))?;
        let line = line.rsplit("<![CDATA[").next().unwrap_or(line);
        let line = line.split("]]>").next().unwrap_or(line);
        let line = line
            .split_once("Exception: ")
            .map_or(line, |(_, rest)| rest);
        Some(line.trim().to_string())
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::lock::{Loader, LockedMod, Origin, Side, Source};

        #[test]
        fn a_loader_s_error_is_found_in_plain_and_xml_logs() {
            let xml = "<log4j:Event>\n<log4j:Throwable><![CDATA[net.fabricmc.loader.impl.FormattedException: Some of your mods are incompatible with the game or each other!\n";
            assert_eq!(
                broken_line(xml).unwrap(),
                "Some of your mods are incompatible with the game or each other!"
            );
            let plain = "[main/INFO]: fine\n---- Minecraft Crash Report ----\n";
            assert_eq!(
                broken_line(plain).unwrap(),
                "---- Minecraft Crash Report ----"
            );
        }

        #[test]
        fn a_healthy_log_is_left_alone() {
            let log = "[Render thread/INFO]: Sound engine started\n[main/WARN]: Missing sound for event\n";
            assert_eq!(broken_line(log), None);
        }

        #[test]
        fn a_line_split_across_two_reads_is_still_seen() {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("log");
            let mut tail = LogTail {
                seen: 0,
                kept: String::new(),
            };
            fs::write(&path, "first line\nSound eng").unwrap();
            assert!(!tail.read(&path).unwrap().contains("Sound engine started"));
            fs::write(&path, "first line\nSound engine started\n").unwrap();
            assert!(tail.read(&path).unwrap().contains("Sound engine started"));
        }

        fn stored(store: &Store, dir: &Path, name: &str, enabled: bool) -> LockedMod {
            let path = dir.join(name);
            fs::write(&path, name).unwrap();
            let file = store.add(&path, Placement::Copy).unwrap();
            LockedMod {
                name: name.into(),
                file: name.into(),
                hash: file.hash,
                size: file.size,
                enabled,
                source: Source::Manual,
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

        fn names(folder: &Path) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(folder)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        }

        #[test]
        fn the_copy_has_what_the_game_needs_and_leaves_worlds_behind() {
            let dir = tempfile::tempdir().unwrap();
            let store = Store::new(dir.path().join("store"));
            let (real, copy) = (dir.path().join("real"), dir.path().join("copy"));
            for folder in ["mods/1.7.10", "config", "saves/World", "patchouli_books"] {
                fs::create_dir_all(real.join(folder)).unwrap();
            }
            for file in [
                "mods/a.jar",
                "mods/off.jar.disabled",
                "mods/1.7.10/old.jar",
                "config/a.toml",
                "saves/World/level.dat",
                "patchouli_books/book.json",
                "options.txt",
            ] {
                fs::write(real.join(file), file).unwrap();
            }
            let mut lock = Lockfile::new("1.21.4", Loader::default());
            lock.mods = vec![
                stored(&store, dir.path(), "a.jar", true),
                stored(&store, dir.path(), "off.jar", false),
            ];

            copy_game(&real, &copy, &lock).unwrap();
            copy_settings(&real, &copy).unwrap();
            let placed = place(&copy, &store, BTreeMap::new(), &lock).unwrap();
            assert_eq!(
                names(&copy),
                ["config", "mods", "options.txt", "patchouli_books"]
            );
            assert_eq!(names(&copy.join("mods")), ["1.7.10", "a.jar"]);

            // A mod that rewrote its settings doesn't leave that for the next start.
            fs::write(copy.join("config/a.toml"), "from a newer version").unwrap();
            fs::write(copy.join("config/extra.toml"), "").unwrap();
            lock.mods[0].enabled = false;
            lock.mods[1].enabled = true;
            copy_settings(&real, &copy).unwrap();
            place(&copy, &store, placed, &lock).unwrap();
            assert_eq!(names(&copy.join("mods")), ["1.7.10", "off.jar"]);
            assert_eq!(names(&copy.join("config")), ["a.toml"]);
            assert_eq!(
                fs::read_to_string(copy.join("config/a.toml")).unwrap(),
                "config/a.toml"
            );
            assert_eq!(
                names(&real.join("mods")),
                ["1.7.10", "a.jar", "off.jar.disabled"]
            );
        }
    }
}
