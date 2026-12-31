//! Backups of worlds. Waymarks leave worlds alone, but changing an instance's
//! mods can still ruin one: a world opened without a mod loses that mod's blocks
//! for good. So the first time an instance is played after its mods change, the
//! worlds played most recently are zipped first, while they're still untouched.
//!
//! Backups sit in the instance's own `backups` folder, which is where the game
//! puts the ones it makes, so those are listed and can be put back too.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use time::OffsetDateTime;
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::Core;
use crate::error::{Error, Result};
use crate::event::{Event, Task};
use crate::install::safe_relative;
use crate::instance::Instance;
use crate::library::BISECT_FILE;
use crate::lock::Lockfile;
use crate::trash::{TrashKind, Trashed};
use crate::worlds::{LEVEL_FILE, level_from, read_world};

const BACKUPS_DIR: &str = "backups";
/// How a backup the launcher took by itself ends. Only these are ever cleared
/// out, so one the player or the game made stays until the player deletes it.
const AUTOMATIC: &str = ".auto.zip";
/// Automatic backups kept for each world.
const KEEP: usize = 3;
/// Worlds backed up before playing. Speedrunning instances can hold hundreds.
const MAX_WORLDS: usize = 3;
/// What the instance's mods were the last time it was played.
const PLAYED_WITH: &str = ".waymarks/played-with";
const RESTORING: &str = ".restoring-";
/// The game holds this one open, and a world opens fine without it.
pub(crate) const SESSION_LOCK: &str = "session.lock";
/// Already compressed by the game, so squeezing them again only costs time.
const COMPRESSED: [&str; 7] = ["mca", "mcr", "dat", "dat_old", "nbt", "png", "gz"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BackupKind {
    /// Taken by the launcher before playing with different mods.
    Automatic,
    /// Made with Back up.
    Manual,
    /// Made by the game, or put in the folder by hand.
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldBackup {
    /// The zip's name, which is how it's asked for.
    pub file: String,
    /// The folder the world goes back to.
    pub folder: String,
    pub name: String,
    /// Milliseconds since 1970.
    pub at: i64,
    pub size: u64,
    pub kind: BackupKind,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoredBackup {
    pub name: String,
    /// The world that was in the way, which is in the trash now.
    pub replaced: Option<Trashed>,
}

/// Reads who made a backup and when from its name, `<world>-<seconds>.zip`.
fn read_name(file: &str) -> (BackupKind, Option<i64>) {
    let (kind, stem) = match file.strip_suffix(AUTOMATIC) {
        Some(stem) => (BackupKind::Automatic, stem),
        None => (
            BackupKind::Manual,
            file.strip_suffix(".zip").unwrap_or(file),
        ),
    };
    let seconds = stem
        .rsplit_once('-')
        .map(|(_, digits)| digits)
        .filter(|digits| digits.len() >= 10 && digits.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|digits| digits.parse::<i64>().ok());
    match seconds.and_then(|at| at.checked_mul(1000)) {
        Some(at) => (kind, Some(at)),
        None => (BackupKind::Other, None),
    }
}

fn millis(at: SystemTime) -> i64 {
    at.duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|since| i64::try_from(since.as_millis()).ok())
        .unwrap_or(0)
}

fn modified(path: &Path) -> Option<i64> {
    fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .map(millis)
}

/// Some tools write Windows separators into a zip, whatever the format says.
fn entry_path(name: &str) -> Result<PathBuf> {
    safe_relative(
        name.trim_end_matches(['/', '\\'])
            .replace('\\', "/")
            .as_str(),
    )
}

/// The world folder a zip holds: the one with a `level.dat` directly inside.
fn world_in(archive: &mut ZipArchive<fs::File>) -> Option<(String, usize)> {
    (0..archive.len()).find_map(|index| {
        let entry = archive.by_index_raw(index).ok()?;
        let path = entry_path(&entry.name().ok()?).ok()?;
        let folder = path.parent()?.to_str()?;
        let direct = path.components().count() == 2 && path.file_name()? == LEVEL_FILE;
        direct.then(|| (folder.to_string(), index))
    })
}

fn read_backup(path: &Path) -> Option<WorldBackup> {
    let file = path.file_name()?.to_str()?.to_string();
    let meta = fs::metadata(path).ok()?;
    let mut archive = ZipArchive::new(fs::File::open(path).ok()?).ok()?;
    let (folder, level) = world_in(&mut archive)?;
    let (kind, at) = read_name(&file);
    let level = archive.by_index(level).ok().and_then(level_from);
    Some(WorldBackup {
        file,
        name: level
            .and_then(|level| level.name)
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| folder.clone()),
        folder,
        at: at.or_else(|| meta.modified().ok().map(millis)).unwrap_or(0),
        size: meta.len(),
        kind,
    })
}

/// Zips a world folder. Anything that can't be read fails the whole backup,
/// because one with holes in it is worse than none when it's needed.
fn zip_world(world: &Path, target: &Path, progress: impl Fn(u64, u64)) -> Result<()> {
    let folder = world
        .file_name()
        .ok_or_else(|| Error::NotFound(world.display().to_string()))?;
    let mut files = Vec::new();
    for entry in WalkDir::new(world) {
        let entry = entry.map_err(io::Error::from)?;
        if entry.file_type().is_file() && entry.file_name() != SESSION_LOCK {
            let size = entry.metadata().map_err(io::Error::from)?.len();
            files.push((entry.into_path(), size));
        }
    }
    let total = files.iter().map(|(_, size)| size).sum();
    let mut zip = ZipWriter::new(fs::File::create(target)?);
    let mut done = 0;
    for (path, size) in files {
        progress(done, total);
        let mut source = match fs::File::open(&path) {
            Ok(source) => source,
            // The game swaps files like level.dat for new ones as it saves.
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        };
        let relative = path
            .strip_prefix(world)
            .map_err(|error| Error::Other(error.to_string()))?;
        let name = Path::new(folder)
            .join(relative)
            .to_string_lossy()
            .replace('\\', "/");
        let squeezed = path
            .extension()
            .and_then(|ending| ending.to_str())
            .is_some_and(|ending| COMPRESSED.contains(&ending.to_ascii_lowercase().as_str()));
        let method = if squeezed {
            CompressionMethod::Stored
        } else {
            CompressionMethod::Deflated
        };
        let options = SimpleFileOptions::default()
            .compression_method(method)
            .large_file(size >= u64::from(u32::MAX));
        zip.start_file(name, options)?;
        io::copy(&mut source, &mut zip)?;
        done += size;
    }
    // A backup that only exists in memory isn't one yet.
    zip.finish()?.sync_all()?;
    Ok(())
}

/// Unpacks the world in a backup into `into`, and returns its folder's name.
fn unzip_world(backup: &Path, into: &Path, progress: impl Fn(u64, u64)) -> Result<String> {
    let mut archive = ZipArchive::new(fs::File::open(backup)?)?;
    let (folder, _) = world_in(&mut archive)
        .ok_or_else(|| Error::Other("there's no world in that backup".into()))?;
    let total = archive.len() as u64;
    for index in 0..archive.len() {
        progress(index as u64, total);
        let mut entry = archive.by_index(index)?;
        let path = entry_path(&entry.name()?)?;
        if !path.starts_with(&folder) {
            continue;
        }
        let dest = into.join(path);
        if entry.is_dir() {
            fs::create_dir_all(dest)?;
            continue;
        }
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        io::copy(&mut entry, &mut fs::File::create(dest)?)?;
    }
    Ok(folder)
}

/// Everything about an instance that decides which blocks and items exist.
fn mods_mark(instance: &Instance, lock: &Lockfile) -> String {
    let mut hashes: Vec<&str> = lock
        .mods
        .iter()
        .filter(|entry| entry.enabled)
        .map(|entry| entry.hash.as_str())
        .collect();
    hashes.sort_unstable();
    let mut hasher = blake3::Hasher::new();
    for part in std::iter::once(instance.version_id.as_str()).chain(hashes) {
        hasher.update(part.as_bytes());
        hasher.update(b"\n");
    }
    hasher.finalize().to_hex().to_string()
}

impl Core {
    fn backups_dir(&self, id: &str) -> PathBuf {
        self.paths.game(id).join(BACKUPS_DIR)
    }

    fn backup_path(&self, id: &str, file: &str) -> Result<PathBuf> {
        let missing = || Error::NotFound(format!("the backup {file}"));
        if safe_relative(file)?.components().count() != 1 {
            return Err(missing());
        }
        let path = self.backups_dir(id).join(file);
        if path.is_file() {
            Ok(path)
        } else {
            Err(missing())
        }
    }

    /// Every world backup in an instance, newest first, whoever made it.
    pub fn world_backups(&self, id: &str) -> Result<Vec<WorldBackup>> {
        let entries = match fs::read_dir(self.backups_dir(id)) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut backups: Vec<WorldBackup> = entries
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| {
                path.extension()
                    .is_some_and(|ending| ending.eq_ignore_ascii_case("zip"))
            })
            .filter_map(|path| read_backup(&path))
            .collect();
        backups.sort_by_key(|backup| std::cmp::Reverse(backup.at));
        Ok(backups)
    }

    /// Zips a world into the instance's `backups` folder, and returns that folder.
    pub fn back_up_world(&self, id: &str, folder: &str) -> Result<PathBuf> {
        self.make_backup(id, folder, ".zip")?;
        Ok(self.backups_dir(id))
    }

    fn make_backup(&self, id: &str, folder: &str, ending: &str) -> Result<()> {
        let world = self.world_path(id, folder)?;
        let name = read_world(&world).map_or_else(|| folder.to_string(), |world| world.name);
        let task = Task::start(&self.events, format!("Backing up {name}"));
        let backups = self.backups_dir(id);
        let stamp = OffsetDateTime::now_utc().unix_timestamp();
        let target = backups.join(format!("{folder}-{stamp}{ending}"));
        let part = crate::atomic::temp_beside(&target);
        let made = fs::create_dir_all(&backups)
            .map_err(Error::from)
            .and_then(|()| {
                zip_world(&world, &part, |done, total| {
                    task.progress(done, total, "Copying the world")
                })
            })
            .and_then(|()| Ok(crate::atomic::rename(&part, &target)?));
        match made {
            Ok(()) => {
                task.finish();
                Ok(())
            }
            Err(error) => {
                let _ = fs::remove_file(&part);
                task.fail(error.to_string());
                Err(error)
            }
        }
    }

    /// Puts a world back the way it was in a backup. The one there now goes to
    /// the trash first, so a restore can be taken back for 30 days.
    pub fn restore_backup(&self, id: &str, file: &str) -> Result<RestoredBackup> {
        let backup = self.backup_path(id, file)?;
        let _claim = self.claim(id)?;
        let found =
            read_backup(&backup).ok_or_else(|| Error::Other("that backup can't be read".into()))?;
        let task = Task::start(&self.events, format!("Restoring {}", found.name));
        let home = self.paths.instance(id);
        // Left over from a launcher that was closed halfway.
        for entry in fs::read_dir(&home)?.filter_map(|entry| entry.ok()) {
            if entry.file_name().to_string_lossy().starts_with(RESTORING) {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
        let staged = home.join(format!("{RESTORING}{}", uuid::Uuid::new_v4().simple()));
        let swapped = unzip_world(&backup, &staged, |done, total| {
            task.progress(done, total, "Unpacking the world")
        })
        .and_then(|folder| self.swap_world(id, &staged.join(&folder), &folder, found.at));
        let _ = fs::remove_dir_all(&staged);
        match swapped {
            Ok(replaced) => {
                task.finish();
                Ok(RestoredBackup {
                    name: found.name,
                    replaced,
                })
            }
            Err(error) => {
                task.fail(error.to_string());
                Err(error)
            }
        }
    }

    fn swap_world(
        &self,
        id: &str,
        unpacked: &Path,
        folder: &str,
        at: i64,
    ) -> Result<Option<Trashed>> {
        // Dated to the backup, so it doesn't look played since and get backed up again.
        if let Ok(at) = u64::try_from(at)
            && let Ok(level) = fs::OpenOptions::new()
                .write(true)
                .open(unpacked.join(LEVEL_FILE))
        {
            let _ = level.set_modified(UNIX_EPOCH + Duration::from_millis(at));
        }
        let saves = self.paths.game(id).join("saves");
        fs::create_dir_all(&saves)?;
        let target = saves.join(folder);
        let replaced = if target.exists() {
            let name = read_world(&target).map_or_else(|| folder.to_string(), |world| world.name);
            Some(self.send_to_trash(&target, TrashKind::World, &name, Some(id))?)
        } else {
            None
        };
        if let Err(error) = crate::atomic::rename(unpacked, &target) {
            // The world that was there matters more than the one that didn't arrive.
            if let Some(item) = &replaced {
                self.restore_trashed(&item.id)?;
            }
            return Err(error.into());
        }
        Ok(replaced)
    }

    pub fn delete_backup(&self, id: &str, file: &str) -> Result<Trashed> {
        let path = self.backup_path(id, file)?;
        let name = read_backup(&path).map_or_else(|| file.to_string(), |backup| backup.name);
        self.send_to_trash(&path, TrashKind::Backup, &name, Some(id))
    }

    /// Called just before the game starts. If the instance's mods aren't what it
    /// was last played with, its recent worlds are backed up. Nothing here stops
    /// the game: a backup that fails is reported, and Play goes on.
    pub(crate) fn guard_worlds(&self, instance: &Instance) -> Result<()> {
        let lock = self.lockfile(&instance.id)?;
        let now = mods_mark(instance, &lock);
        let marker = self.paths.instance(&instance.id).join(PLAYED_WITH);
        let before = fs::read_to_string(&marker).ok();
        if before.as_deref() == Some(now.as_str()) {
            return Ok(());
        }
        // A crash search changes the mods every round. The marker stays as it was
        // until the search is over, so each world is only backed up once, from
        // before the first round.
        let searching = self
            .paths
            .instance(&instance.id)
            .join(BISECT_FILE)
            .is_file();
        if before.is_some() && self.settings()?.back_up_worlds {
            let since = searching.then(|| modified(&marker)).flatten();
            self.back_up_recent(&instance.id, since)?;
        }
        if before.is_none() || !searching {
            crate::atomic::write(&marker, now.as_bytes())?;
        }
        Ok(())
    }

    fn back_up_recent(&self, id: &str, since: Option<i64>) -> Result<()> {
        // If the folder can't be read, making a backup fails too, and that's reported.
        let backups = self.world_backups(id).unwrap_or_default();
        let saves = self.paths.game(id).join("saves");
        for world in self.worlds(id)?.worlds.into_iter().take(MAX_WORLDS) {
            let newest = backups
                .iter()
                .find(|backup| backup.folder == world.folder)
                .map(|backup| backup.at);
            // Backups are dated to the second, so a world saved within the same one
            // counts as changed.
            let changed = modified(&saves.join(&world.folder).join(LEVEL_FILE));
            let covered = newest.is_some_and(|at| {
                changed.is_some_and(|changed| changed <= at)
                    || since.is_some_and(|since| at > since)
            });
            if covered {
                continue;
            }
            match self.make_backup(id, &world.folder, AUTOMATIC) {
                Ok(()) => {
                    if let Err(error) = self.prune_backups(id, &world.folder) {
                        tracing::warn!(%error, instance = id, "could not clear out old backups");
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, instance = id, "could not back up a world before playing");
                    (self.events)(Event::BackupFailed {
                        instance: id.to_string(),
                        world: world.name,
                        message: error.to_string(),
                    });
                }
            }
        }
        Ok(())
    }

    /// Clears out a world's oldest automatic backups, and never any other kind.
    fn prune_backups(&self, id: &str, folder: &str) -> Result<()> {
        let old = self
            .world_backups(id)?
            .into_iter()
            .filter(|backup| backup.folder == folder && backup.kind == BackupKind::Automatic)
            .skip(KEEP);
        for backup in old {
            fs::remove_file(self.backups_dir(id).join(backup.file))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lock::{Loader, LoaderKind};
    use crate::worlds::gzip_level;
    use std::io::{Read, Write};
    use std::sync::{Arc, Mutex};

    fn setup() -> (tempfile::TempDir, Core, Instance) {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::new(dir.path(), crate::event::silent()).unwrap();
        let loader = Loader {
            kind: LoaderKind::Fabric,
            version: None,
        };
        let instance = core
            .register_instance("Test", "1.21.4", loader, "1.21.4".into(), None)
            .unwrap();
        (dir, core, instance)
    }

    fn add_world(core: &Core, id: &str, folder: &str, chunks: &[u8]) -> PathBuf {
        let path = core.paths.game(id).join("saves").join(folder);
        fs::create_dir_all(path.join("region")).unwrap();
        fs::write(path.join(LEVEL_FILE), gzip_level(folder)).unwrap();
        fs::write(path.join("region/r.0.0.mca"), chunks).unwrap();
        fs::write(path.join(SESSION_LOCK), b"held").unwrap();
        path
    }

    /// Puts a mod in and records it, the way setting a waymark at launch does.
    fn add_mod(core: &Core, id: &str, name: &str) {
        fs::write(core.paths.game(id).join("mods").join(name), name).unwrap();
        core.instance_content(id, crate::content::ContentKind::Mod)
            .unwrap();
    }

    fn chunks(core: &Core, id: &str, folder: &str) -> Vec<u8> {
        let world = core.paths.game(id).join("saves").join(folder);
        fs::read(world.join("region/r.0.0.mca")).unwrap()
    }

    fn write_backup(core: &Core, id: &str, file: &str, entries: &[(&str, &[u8])]) {
        let folder = core.backups_dir(id);
        fs::create_dir_all(&folder).unwrap();
        let mut zip = ZipWriter::new(fs::File::create(folder.join(file)).unwrap());
        for (name, bytes) in entries {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn a_backup_is_a_zip_of_the_world() {
        let (_dir, core, instance) = setup();
        add_world(&core, &instance.id, "Home", b"chunks");
        let folder = core.back_up_world(&instance.id, "Home").unwrap();

        let zips: Vec<PathBuf> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(zips.len(), 1, "nothing half-written is left behind");
        let mut archive = ZipArchive::new(fs::File::open(&zips[0]).unwrap()).unwrap();
        assert!(archive.by_name("Home/session.lock").is_err());
        let mut text = String::new();
        archive
            .by_name("Home/region/r.0.0.mca")
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        assert_eq!(text, "chunks");
    }

    #[test]
    fn restoring_swaps_the_world_and_keeps_the_one_it_replaced() {
        let (_dir, core, instance) = setup();
        let id = &instance.id;
        let world = add_world(&core, id, "Home", b"before");
        core.back_up_world(id, "Home").unwrap();
        fs::write(world.join("region/r.0.0.mca"), b"ruined").unwrap();
        fs::write(world.join("region/r.9.9.mca"), b"made later").unwrap();

        let backup = core.world_backups(id).unwrap().remove(0);
        assert_eq!(
            (backup.name.as_str(), backup.kind),
            ("Home", BackupKind::Manual)
        );
        let restored = core.restore_backup(id, &backup.file).unwrap();

        assert_eq!(chunks(&core, id, "Home"), b"before");
        assert!(!world.join("region/r.9.9.mca").exists());
        let replaced = restored.replaced.expect("the ruined world is kept");
        core.restore_trashed(&replaced.id).unwrap();
        assert_eq!(chunks(&core, id, "Home-2"), b"ruined");
        let leftovers = fs::read_dir(core.paths.instance(id))
            .unwrap()
            .filter(|entry| {
                let name = entry.as_ref().unwrap().file_name();
                name.to_string_lossy().starts_with(RESTORING)
            })
            .count();
        assert_eq!(leftovers, 0);
    }

    #[test]
    fn a_deleted_world_comes_back_from_its_backup() {
        let (_dir, core, instance) = setup();
        add_world(&core, &instance.id, "Home", b"chunks");
        core.back_up_world(&instance.id, "Home").unwrap();
        core.delete_world(&instance.id, "Home").unwrap();

        let backup = core.world_backups(&instance.id).unwrap().remove(0);
        let restored = core.restore_backup(&instance.id, &backup.file).unwrap();
        assert!(restored.replaced.is_none());
        assert_eq!(chunks(&core, &instance.id, "Home"), b"chunks");
    }

    #[test]
    fn backups_the_game_made_are_listed_and_other_zips_are_not() {
        let (_dir, core, instance) = setup();
        let id = &instance.id;
        let level = gzip_level("My Base");
        let made_by_the_game = "2026-12-01_18-30-00_New World.zip";
        write_backup(
            &core,
            id,
            made_by_the_game,
            &[
                ("New World/data/raids.dat", b"x"),
                ("New World/level.dat", &level),
            ],
        );
        write_backup(&core, id, "notes-1700000000.zip", &[("readme.txt", b"x")]);
        fs::write(core.backups_dir(id).join("broken.zip"), b"not a zip").unwrap();

        let found = core.world_backups(id).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].file, made_by_the_game);
        assert_eq!(found[0].kind, BackupKind::Other);
        assert_eq!(found[0].folder, "New World");
        assert_eq!(found[0].name, "My Base");
    }

    #[test]
    fn a_backup_cannot_write_outside_the_world_or_be_asked_for_by_path() {
        let (_dir, core, instance) = setup();
        let id = &instance.id;
        add_world(&core, id, "Home", b"mine");
        let level = gzip_level("Home");
        write_backup(
            &core,
            id,
            "Home-1700000000.zip",
            &[
                ("Home/level.dat", &level),
                ("Home/../../../escaped.txt", b"x"),
            ],
        );
        assert!(core.restore_backup(id, "Home-1700000000.zip").is_err());
        assert_eq!(chunks(&core, id, "Home"), b"mine", "the world stays put");
        assert!(core.trashed().unwrap().is_empty());
        for path in ["../instance.toml", "..", "", "C:\\x.zip"] {
            assert!(core.restore_backup(id, path).is_err(), "{path}");
            assert!(core.delete_backup(id, path).is_err(), "{path}");
        }
    }

    #[test]
    fn a_deleted_backup_can_be_brought_back() {
        let (_dir, core, instance) = setup();
        add_world(&core, &instance.id, "Home", b"chunks");
        core.back_up_world(&instance.id, "Home").unwrap();
        let backup = core.world_backups(&instance.id).unwrap().remove(0);

        let item = core.delete_backup(&instance.id, &backup.file).unwrap();
        assert!(core.world_backups(&instance.id).unwrap().is_empty());
        core.restore_trashed(&item.id).unwrap();
        assert_eq!(core.world_backups(&instance.id).unwrap(), [backup]);
    }

    #[test]
    fn worlds_are_backed_up_when_the_mods_have_changed_since_last_time() {
        let (_dir, core, instance) = setup();
        let id = &instance.id;
        add_world(&core, id, "Home", b"with the mod");
        add_mod(&core, id, "blocks.jar");
        core.guard_worlds(&instance).unwrap();
        core.guard_worlds(&instance).unwrap();
        assert!(
            core.world_backups(id).unwrap().is_empty(),
            "nothing changed"
        );

        fs::remove_file(core.paths.game(id).join("mods/blocks.jar")).unwrap();
        core.instance_content(id, crate::content::ContentKind::Mod)
            .unwrap();
        core.guard_worlds(&instance).unwrap();
        let backups = core.world_backups(id).unwrap();
        assert_eq!(backups.len(), 1);
        assert_eq!(backups[0].kind, BackupKind::Automatic);

        core.guard_worlds(&instance).unwrap();
        assert_eq!(core.world_backups(id).unwrap().len(), 1);
    }

    #[test]
    fn a_world_nobody_opened_since_its_backup_is_not_backed_up_again() {
        let (_dir, core, instance) = setup();
        let id = &instance.id;
        let world = add_world(&core, id, "Home", b"chunks");
        let level = fs::OpenOptions::new()
            .write(true)
            .open(world.join(LEVEL_FILE))
            .unwrap();
        level
            .set_modified(SystemTime::now() - Duration::from_secs(60))
            .unwrap();
        drop(level);
        core.guard_worlds(&instance).unwrap();
        add_mod(&core, id, "one.jar");
        core.guard_worlds(&instance).unwrap();
        add_mod(&core, id, "two.jar");
        core.guard_worlds(&instance).unwrap();
        assert_eq!(core.world_backups(id).unwrap().len(), 1);
    }

    #[test]
    fn the_setting_turns_automatic_backups_off() {
        let (_dir, core, instance) = setup();
        core.save_settings(&crate::Settings {
            back_up_worlds: false,
            ..crate::Settings::default()
        })
        .unwrap();
        add_world(&core, &instance.id, "Home", b"chunks");
        core.guard_worlds(&instance).unwrap();
        add_mod(&core, &instance.id, "one.jar");
        core.guard_worlds(&instance).unwrap();
        assert!(core.world_backups(&instance.id).unwrap().is_empty());
    }

    #[test]
    fn a_crash_search_backs_up_each_world_once() {
        let (_dir, core, instance) = setup();
        let id = &instance.id;
        let world = add_world(&core, id, "Home", b"before the search");
        core.guard_worlds(&instance).unwrap();
        // The marker is from a while ago, as it is for anyone who played before.
        let marker = core.paths.instance(id).join(PLAYED_WITH);
        fs::OpenOptions::new()
            .write(true)
            .open(&marker)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(600))
            .unwrap();
        fs::write(core.paths.instance(id).join(BISECT_FILE), b"{}").unwrap();

        for round in 0..5 {
            add_mod(&core, id, &format!("{round}.jar"));
            core.guard_worlds(&instance).unwrap();
            // Opened during the round, without the mods it needs.
            fs::write(world.join("region/r.0.0.mca"), b"ruined").unwrap();
            fs::write(world.join(LEVEL_FILE), gzip_level("Home")).unwrap();
        }
        let backups = core.world_backups(id).unwrap();
        assert_eq!(backups.len(), 1);
        core.restore_backup(id, &backups[0].file).unwrap();
        assert_eq!(chunks(&core, id, "Home"), b"before the search");
    }

    #[test]
    fn only_old_automatic_backups_are_cleared_out() {
        let (_dir, core, instance) = setup();
        let id = &instance.id;
        let level = gzip_level("Home");
        let world: &[(&str, &[u8])] = &[("Home/level.dat", &level)];
        for second in 0..5 {
            write_backup(
                &core,
                id,
                &format!("Home-170000000{second}.auto.zip"),
                world,
            );
        }
        write_backup(&core, id, "Home-1600000000.zip", world);
        write_backup(&core, id, "2020-01-01_00-00-00_Home.zip", world);
        write_backup(
            &core,
            id,
            "Other-1600000000.auto.zip",
            &[("Other/level.dat", &level)],
        );

        core.prune_backups(id, "Home").unwrap();
        let mut left: Vec<String> = core
            .world_backups(id)
            .unwrap()
            .into_iter()
            .map(|backup| backup.file)
            .collect();
        left.sort();
        assert_eq!(
            left,
            [
                "2020-01-01_00-00-00_Home.zip",
                "Home-1600000000.zip",
                "Home-1700000002.auto.zip",
                "Home-1700000003.auto.zip",
                "Home-1700000004.auto.zip",
                "Other-1600000000.auto.zip",
            ]
        );
    }

    #[test]
    fn a_backup_that_fails_is_reported_and_play_goes_on() {
        let dir = tempfile::tempdir().unwrap();
        let heard: Arc<Mutex<Vec<String>>> = Arc::default();
        let listener = heard.clone();
        let core = Core::new(
            dir.path(),
            Arc::new(move |event| {
                if let Event::BackupFailed { world, .. } = event {
                    listener.lock().unwrap().push(world);
                }
            }),
        )
        .unwrap();
        let instance = core
            .register_instance("Test", "1.21.4", Loader::default(), "x".into(), None)
            .unwrap();
        add_world(&core, &instance.id, "Home", b"chunks");
        core.guard_worlds(&instance).unwrap();
        add_mod(&core, &instance.id, "one.jar");
        // A file where the folder should be, so nothing can be written there.
        fs::write(core.backups_dir(&instance.id), b"in the way").unwrap();

        let _ = core.guard_worlds(&instance);
        assert_eq!(*heard.lock().unwrap(), ["Home"]);
    }
}
