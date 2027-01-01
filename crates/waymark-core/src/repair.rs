//! Checks every file an instance needs against what it should be, and fetches the
//! damaged and missing ones again. Launching only looks at sizes, which is quick but
//! can't see a file that went bad on the disk.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use futures_util::{StreamExt, stream};
use serde::Serialize;

use crate::content::ContentKind;
use crate::error::{Error, Result};
use crate::event::Task;
use crate::instance::Instance;
use crate::lock::{LockedMod, Lockfile, Source, UNPACKED, content_folder};
use crate::net::{Expected, Fetch, matching};
use crate::store::{Placement, hash_file};
use crate::waymarks::WaymarkKind;
use crate::{Core, curseforge, modrinth};

/// Hashing is limited by the disk, so more at once wouldn't be faster.
const AT_ONCE: usize = 8;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepairReport {
    pub checked: usize,
    /// How many of the game's own files were damaged or missing.
    pub game: usize,
    /// Mods and packs that were damaged and are whole again.
    pub content: Vec<String>,
    /// Damaged ones that can't be fetched, because no store has that exact file.
    pub lost: Vec<String>,
}

/// A mod or pack whose file isn't what the lockfile says.
struct Damaged {
    kind: ContentKind,
    entry: LockedMod,
}

impl Core {
    pub async fn repair(&self, id: &str) -> Result<RepairReport> {
        // Game files are shared, and Windows won't replace one a running game has open.
        if self.any_game_running() {
            return Err(Error::Other(
                "Close Minecraft first. Its files can't be repaired while it's running.".into(),
            ));
        }
        let _claim = self.claim(id)?;
        let instance = self.instance(id)?;
        let task = Task::start(&self.events, format!("Repairing {}", instance.name));
        match self.check_and_repair(&instance, &task).await {
            Ok(report) => {
                task.finish();
                Ok(report)
            }
            Err(error) => {
                task.fail(error.to_string());
                Err(error)
            }
        }
    }

    async fn check_and_repair(&self, instance: &Instance, task: &Task) -> Result<RepairReport> {
        let mut report = RepairReport::default();
        self.repair_content(instance, task, &mut report).await?;
        self.repair_game(instance, task, &mut report).await?;
        Ok(report)
    }

    async fn repair_game(
        &self,
        instance: &Instance,
        task: &Task,
        report: &mut RepairReport,
    ) -> Result<()> {
        let version = &instance.version_id;
        task.progress(0, 1, "Reading version");
        if self.drop_unreadable_versions(version).await? {
            report.game += 1;
        }
        if !self.paths.version_json(version).is_file() {
            let loader = &instance.loader;
            let build = loader.version.as_deref().unwrap_or_default();
            self.install_loader(loader.kind, &instance.minecraft, build, task)
                .await?;
        }

        let (meta, base) = self.resolve_version(version).await?;
        // The list of assets has to be right before anything in it can be checked.
        let index: Vec<Fetch> = meta
            .asset_index
            .iter()
            .map(|a| self.index_file(a))
            .collect();
        let mut damaged = self.drop_damaged(&index, task, "Checking files").await?;
        let plan = self.plan_version(&meta, &base).await?;
        damaged += self
            .drop_damaged(&plan.fetches, task, "Checking files")
            .await?;
        report.checked += index.len() + plan.fetches.len();

        // Everything made from those files is made again. It's quick, and there's
        // nothing to check it against.
        if version != &base {
            crate::content::remove_if_there(&self.paths.version_jar(version))?;
        }
        remove_folder(&self.paths.natives(version)).await?;
        if plan.legacy_assets.is_some() {
            remove_folder(&plan.game_assets).await?;
        }

        let java = self.java_files(&meta, task).await?;
        let broken_java = self.drop_damaged(&java, task, "Checking Java").await?;
        report.checked += java.len();
        report.game += damaged + broken_java;
        if broken_java > 0 {
            self.java_needs_work(&meta).await?;
        }

        self.prepare_version(version, task).await?;
        self.redo_installer(instance, task).await?;
        Ok(())
    }

    /// Removes version files that can't be read, so they're fetched or written again.
    async fn drop_unreadable_versions(&self, id: &str) -> Result<bool> {
        let (mut next, mut dropped) = (Some(id.to_string()), false);
        let mut seen = HashSet::new();
        while let Some(id) = next.take().filter(|id| seen.insert(id.clone())) {
            let path = self.paths.version_json(&id);
            let Ok(bytes) = tokio::fs::read(&path).await else {
                break;
            };
            match serde_json::from_slice::<crate::mojang::VersionMeta>(&bytes) {
                Ok(meta) => next = meta.inherits_from,
                Err(_) => {
                    tokio::fs::remove_file(&path).await?;
                    dropped = true;
                }
            }
        }
        Ok(dropped)
    }

    /// Removes files that aren't what they should be and says how many were damaged
    /// or missing. Whatever fetches them afterwards then does it again.
    async fn drop_damaged(&self, files: &[Fetch], task: &Task, detail: &str) -> Result<usize> {
        let mut seen = HashSet::new();
        let files: Vec<&Fetch> = files.iter().filter(|f| seen.insert(&f.dest)).collect();
        let (mut done, mut damaged) = (0, 0);
        let mut checks = stream::iter(0..files.len())
            .map(|at| is_whole(files[at]))
            .buffer_unordered(AT_ONCE);
        while let Some(whole) = checks.next().await {
            done += 1;
            task.progress(done as u64, files.len() as u64, detail);
            task.control().ready().await?;
            damaged += usize::from(!whole?);
        }
        Ok(damaged)
    }

    async fn repair_content(
        &self,
        instance: &Instance,
        task: &Task,
        report: &mut RepairReport,
    ) -> Result<()> {
        let lock = self.lockfile_as_it_is(&instance.id)?;
        let game = self.paths.game(&instance.id);
        let entries: Vec<(ContentKind, LockedMod)> = lock
            .everything()
            .filter(|(_, entry)| !entry.hash.starts_with(UNPACKED))
            .map(|(kind, entry)| (kind, entry.clone()))
            .collect();
        let mut damaged = Vec::new();
        let mut checks = stream::iter(0..entries.len())
            .map(|at| {
                let (kind, entry) = &entries[at];
                let path = game
                    .join(content_folder(*kind, entry))
                    .join(entry.disk_name());
                let wanted = entry.hash.clone();
                async move {
                    let found = blocking(move || hash_file(&path)).await;
                    (at, found.is_ok_and(|found| found.hash == wanted))
                }
            })
            .buffer_unordered(AT_ONCE);
        let mut done = 0;
        while let Some((at, whole)) = checks.next().await {
            done += 1;
            task.progress(done, entries.len() as u64, "Checking mods");
            if !whole {
                let (kind, entry) = entries[at].clone();
                damaged.push(Damaged { kind, entry });
            }
        }
        drop(checks);
        report.checked += entries.len();
        if damaged.is_empty() {
            return Ok(());
        }
        damaged.sort_by(|one, other| one.entry.name.cmp(&other.entry.name));
        self.put_content_back(instance, &lock, damaged, task, report)
            .await
    }

    async fn put_content_back(
        &self,
        instance: &Instance,
        lock: &Lockfile,
        damaged: Vec<Damaged>,
        task: &Task,
        report: &mut RepairReport,
    ) -> Result<()> {
        // A file someone changed on purpose looks the same as a damaged one, so what's
        // there now can be gone back to.
        lock.save(&self.paths.instance(&instance.id))?;
        self.trail(&instance.id)
            .mark("Before repairing", WaymarkKind::Automatic)?;

        // Another instance or waymark may still have a good copy.
        let (stored, gone): (Vec<_>, Vec<_>) = damaged
            .into_iter()
            .partition(|item| self.store.verify(&item.entry.hash));
        let staged = self.staging_dir();
        let fetches = self.original_files(&gone, &staged).await?;
        let wanted: Vec<Fetch> = fetches.values().cloned().collect();
        self.net
            .fetch_all(wanted, task, "Downloading damaged files")
            .await?;

        let game = self.paths.game(&instance.id);
        let mut whole = stored;
        for item in gone {
            let hash = &item.entry.hash;
            let fetched = fetches.get(hash).map(|fetch| fetch.dest.clone());
            if let Some(path) = fetched
                && hash_file(&path)?.hash == *hash
            {
                crate::content::remove_if_there(&self.store.path_of(hash))?;
                self.store.add(&path, Placement::Link)?;
                whole.push(item);
            } else {
                report.lost.push(item.entry.name);
            }
        }
        whole.sort_by(|one, other| one.entry.name.cmp(&other.entry.name));
        for Damaged { kind, entry } in whole {
            let path = game
                .join(content_folder(kind, &entry))
                .join(entry.disk_name());
            self.store.place(&entry.hash, &path, Placement::Link)?;
            report.content.push(entry.name);
        }
        if !report.content.is_empty() {
            let label = match report.content.len() {
                1 => "Repaired 1 file".to_string(),
                count => format!("Repaired {count} files"),
            };
            self.trail(&instance.id)
                .mark(&label, WaymarkKind::Automatic)?;
        }
        Ok(())
    }

    /// Where the stores have each file, by the hash it should have.
    async fn original_files(
        &self,
        items: &[Damaged],
        staged: &Path,
    ) -> Result<HashMap<String, Fetch>> {
        let (mut versions, mut files) = (Vec::new(), Vec::new());
        for item in items {
            match &item.entry.source {
                Source::Modrinth { version, .. } => versions.push(version.clone()),
                Source::CurseForge { file, .. } => files.push(*file),
                Source::Manual => {}
            }
        }
        let versions = match versions.is_empty() {
            true => Vec::new(),
            false => modrinth::versions_by_id(&self.net, &versions).await?,
        };
        let files = match files.is_empty() {
            true => Vec::new(),
            false => curseforge::files_by_id(&self.net, &files).await?,
        };
        let mut found = HashMap::new();
        for (at, Damaged { entry, .. }) in items.iter().enumerate() {
            let dest: PathBuf = staged.join(at.to_string());
            let fetch = match &entry.source {
                Source::Modrinth { version, .. } => versions
                    .iter()
                    .filter(|found| found.id == *version)
                    .flat_map(|found| &found.files)
                    .find(|file| {
                        entry.remote_hash.as_ref() == Some(&file.hashes.sha512)
                            || file.filename == entry.file
                    })
                    .map(|file| Fetch {
                        url: file.url.clone(),
                        dest,
                        hash: Expected::Sha512(file.hashes.sha512.clone()),
                        size: Some(file.size),
                    }),
                Source::CurseForge { file, .. } => files
                    .iter()
                    .find(|found| found.id == *file)
                    .and_then(|found| {
                        Some(Fetch {
                            url: found.download_url.clone()?,
                            dest,
                            hash: found.sha1().map_or(Expected::Nothing, Expected::Sha1),
                            size: Some(found.file_length),
                        })
                    }),
                Source::Manual => None,
            };
            found.extend(fetch.map(|fetch| (entry.hash.clone(), fetch)));
        }
        Ok(found)
    }
}

/// Whether a file is there and is what it should be. One that isn't is removed.
async fn is_whole(file: &Fetch) -> Result<bool> {
    let whole = match &file.hash {
        // Nothing says what these should hold, but a damaged jar usually won't open.
        Expected::Nothing if file.dest.extension().is_some_and(|e| e == "jar") => {
            let path = file.dest.clone();
            blocking(move || Ok(zip::ZipArchive::new(std::fs::File::open(path)?).is_ok()))
                .await
                .unwrap_or(false)
        }
        Expected::Nothing => file.dest.is_file(),
        expected => matching(&file.dest, expected).await,
    };
    if !whole {
        crate::content::remove_if_there(&file.dest)?;
    }
    Ok(whole)
}

async fn remove_folder(path: &Path) -> Result<()> {
    match tokio::fs::remove_dir_all(path).await {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| Error::Other(error.to_string()))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lock::{Loader, Origin, Side};
    use std::fs;

    fn entry(name: &str, hash: &str) -> LockedMod {
        LockedMod {
            name: name.into(),
            file: format!("{name}.jar"),
            hash: hash.into(),
            size: 4,
            enabled: true,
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

    #[tokio::test]
    async fn damaged_mods_come_back_from_the_store_and_the_rest_are_named() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::new(dir.path(), crate::event::silent()).unwrap();
        let instance = core
            .register_instance("Test", "1.21.4", Loader::default(), "1.21.4".into(), None)
            .unwrap();
        let mods = core.paths.game(&instance.id).join("mods");
        fs::create_dir_all(&mods).unwrap();
        let mut lock = core.lockfile(&instance.id).unwrap();
        for name in ["whole", "stored", "lost"] {
            let source = dir.path().join(name);
            fs::write(&source, name).unwrap();
            let stored = core.store.add(&source, Placement::Copy).unwrap();
            lock.mods.push(entry(name, &stored.hash));
            fs::write(mods.join(format!("{name}.jar")), name).unwrap();
        }
        lock.save(&core.paths.instance(&instance.id)).unwrap();
        fs::write(mods.join("stored.jar"), "damaged").unwrap();
        fs::write(mods.join("lost.jar"), "damaged too").unwrap();
        fs::remove_file(core.store.path_of(&lock.mods[2].hash)).unwrap();

        let task = Task::start(&core.events, "test");
        let mut report = RepairReport::default();
        core.repair_content(&instance, &task, &mut report)
            .await
            .unwrap();
        assert_eq!(report.checked, 3);
        assert_eq!(report.content, ["stored"]);
        assert_eq!(report.lost, ["lost"]);
        assert_eq!(fs::read(mods.join("stored.jar")).unwrap(), b"stored");
        assert_eq!(
            fs::read(mods.join("lost.jar")).unwrap(),
            b"damaged too",
            "a file that can't be replaced is left alone"
        );
        let trail = core.trail(&instance.id).list().unwrap();
        assert_eq!(trail.last().unwrap().label, "Repaired 1 file");
    }

    /// Breaks a real install in several places and expects it whole again.
    #[tokio::test]
    #[ignore = "downloads Minecraft"]
    async fn live_a_broken_install_is_repaired() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::new(dir.path(), crate::event::silent()).unwrap();
        let task = Task::start(&core.events, "test");
        let instance = core
            .create_instance(crate::instance::NewInstance {
                name: "Old".into(),
                minecraft: "1.5.2".into(),
                loader: Default::default(),
                loader_version: None,
            })
            .await
            .unwrap();
        core.prepare_version(&instance.version_id, &task)
            .await
            .unwrap();
        let clean = core.repair(&instance.id).await.unwrap();
        assert_eq!(clean.game, 0, "{clean:?}");
        assert!(clean.checked > 100);

        let jar = core.paths.version_jar("1.5.2");
        let good = fs::read(&jar).unwrap();
        let mut bad = good.clone();
        bad[1000] ^= 0xff;
        fs::write(&jar, &bad).unwrap();
        fs::write(core.paths.version_json("1.5.2"), "{torn").unwrap();
        let report = core.repair(&instance.id).await.unwrap();
        assert_eq!(report.game, 2, "{report:?}");
        assert_eq!(fs::read(&jar).unwrap(), good);
    }

    /// Forge's installer makes jars no list has a checksum for.
    #[tokio::test]
    #[ignore = "downloads Minecraft and runs NeoForge's installer"]
    async fn live_what_an_installer_made_is_repaired() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::new(dir.path(), crate::event::silent()).unwrap();
        let instance = core
            .create_instance(crate::instance::NewInstance {
                name: "Neo".into(),
                minecraft: "1.21.1".into(),
                loader: crate::lock::LoaderKind::NeoForge,
                loader_version: None,
            })
            .await
            .unwrap();
        let made = walkdir::WalkDir::new(core.paths.libraries())
            .into_iter()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.into_path())
            .find(|path| {
                let name = path.file_name().unwrap().to_string_lossy();
                name.starts_with("neoforge-") && name.ends_with("-client.jar")
            })
            .expect("the installer makes this");
        let good = hash_file(&made).unwrap();
        fs::write(&made, b"damaged").unwrap();
        core.repair(&instance.id).await.unwrap();
        assert_eq!(hash_file(&made).unwrap(), good);
    }
}
