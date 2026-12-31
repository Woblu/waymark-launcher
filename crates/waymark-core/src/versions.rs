//! Moving single files between versions they've had before, without touching the rest
//! of the instance. Every version a waymark recorded is still in the store, so going
//! back needs no download.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use crate::Core;
use crate::content::{ContentKind, project_key, remove_if_there};
use crate::error::{Error, Result};
use crate::lock::{LockedMod, Lockfile, SHELVES, UNPACKED, content_folder};
use crate::store::Placement;
use crate::waymarks::{WaymarkKind, WaymarkSummary};

/// How far back to look for the version a mod had before.
const LOOK_BACK: usize = 60;

/// One file an update replaced, added or took away.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Change {
    pub kind: ContentKind,
    pub before: Option<LockedMod>,
    pub now: Option<LockedMod>,
}

/// The instance as it would be with these changes put back. Whether something is
/// switched on, and how the player sorted it, stays as it is now.
pub(crate) fn without(lock: &Lockfile, undone: &[Change]) -> Lockfile {
    let mut out = lock.clone();
    for change in undone {
        let shelf = out.shelf_mut(change.kind);
        let at = change
            .now
            .as_ref()
            .and_then(|now| shelf.iter().position(|entry| entry.hash == now.hash));
        match (at, &change.before) {
            (Some(at), Some(before)) => {
                let entry = &mut shelf[at];
                let new = std::mem::replace(&mut entry.hash, before.hash.clone());
                entry.file.clone_from(&before.file);
                entry.size = before.size;
                entry.version.clone_from(&before.version);
                entry.source = before.source.clone();
                entry.remote_hash.clone_from(&before.remote_hash);
                out.follow(&new, &before.hash);
            }
            (Some(at), None) => {
                shelf.remove(at);
            }
            (None, Some(before)) if change.now.is_none() => shelf.push(before.clone()),
            _ => {}
        }
    }
    out
}

/// Switches on a mod, then those of `needing_it` that aren't waiting on another mod
/// that's still off.
fn switch_on(lock: &mut Lockfile, hash: &str, needing_it: &[String]) {
    for entry in lock.mods.iter_mut().filter(|entry| entry.hash == hash) {
        entry.enabled = true;
    }
    loop {
        let off: Vec<String> = lock
            .mods
            .iter()
            .filter(|entry| !entry.enabled)
            .map(|entry| entry.hash.clone())
            .collect();
        let ready = lock.mods.iter_mut().find(|entry| {
            !entry.enabled
                && needing_it.contains(&entry.hash)
                && !entry.requires.iter().any(|needed| off.contains(needed))
        });
        match ready {
            Some(entry) => entry.enabled = true,
            None => return,
        }
    }
}

/// Where every file of a lockfile goes in the game folder.
fn files(lock: &Lockfile) -> BTreeMap<PathBuf, (String, Placement)> {
    SHELVES
        .into_iter()
        .flat_map(|kind| lock.shelf(kind).iter().map(move |entry| (kind, entry)))
        .filter(|(_, entry)| !entry.hash.starts_with(UNPACKED))
        .map(|(kind, entry)| {
            let name = entry.disk_name();
            let placement = Placement::for_path(&name);
            (
                content_folder(kind, entry).join(name),
                (entry.hash.clone(), placement),
            )
        })
        .collect()
}

impl Core {
    /// Makes an instance's files match `wanted`. Nothing changes unless every file is
    /// at hand.
    pub(crate) fn move_to(&self, id: &str, wanted: &Lockfile) -> Result<()> {
        let game = self.paths.game(id);
        let (have, want) = (files(&self.lockfile(id)?), files(wanted));
        let same =
            |path: &PathBuf, hash: &String| have.get(path).is_some_and(|(known, _)| known == hash);
        for (path, (hash, _)) in &want {
            if !same(path, hash) && !self.store.contains(hash) {
                return Err(Error::Other(format!(
                    "an earlier version of {} isn't kept any more",
                    path.display()
                )));
            }
        }
        for path in have.keys().filter(|path| !want.contains_key(*path)) {
            remove_if_there(&game.join(path))?;
        }
        for (path, (hash, placement)) in &want {
            if !same(path, hash) {
                self.store.place(hash, &game.join(path), *placement)?;
            }
        }
        wanted.save(&self.paths.instance(id))
    }

    /// The version of a mod the instance had before this one, if it ran on the same
    /// Minecraft and loader and is still kept.
    pub(crate) fn version_before(&self, id: &str, hash: &str) -> Result<Option<LockedMod>> {
        let lock = self.lockfile(id)?;
        let Some(entry) = lock.find(hash) else {
            return Ok(None);
        };
        let key = project_key(&entry.source);
        // Going back leaves the newer version on the trail, and that isn't "before".
        let failed = self.failed_updates(id);
        let trail = self.trail(id);
        for mark in trail.list()?.iter().rev().take(LOOK_BACK) {
            // An unreadable waymark only means there's less to go back to.
            let Ok(old) = trail.lock_at(&mark.id) else {
                continue;
            };
            if old.minecraft != lock.minecraft || old.loader.kind != lock.loader.kind {
                break;
            }
            let found = old.mods.iter().find(|other| {
                other.hash != hash
                    && !failed.contains(&other.source)
                    && match (&key, project_key(&other.source)) {
                        (Some(one), Some(two)) => *one == two,
                        _ => other.name == entry.name,
                    }
            });
            if let Some(found) = found
                && self.store.contains(&found.hash)
            {
                return Ok(Some(found.clone()));
            }
        }
        Ok(None)
    }

    /// Puts one mod back to the version it had before, and leaves the others alone. It's
    /// switched on again if a crash search turned it off, along with the mods in
    /// `needing_it` that can run now.
    pub fn go_back_a_version(
        &self,
        id: &str,
        hash: &str,
        needing_it: &[String],
    ) -> Result<Option<WaymarkSummary>> {
        let _claim = self.claim(id)?;
        let lock = self.lockfile(id)?;
        let now = lock
            .find(hash)
            .cloned()
            .ok_or_else(|| Error::NotFound("that mod".into()))?;
        let before = self
            .version_before(id, hash)?
            .ok_or_else(|| Error::NotFound(format!("an earlier version of {}", now.name)))?;
        let label = format!(
            "Put {} back to {}",
            now.name,
            before.version.as_deref().unwrap_or("its earlier version")
        );
        let sources = [now.source.clone()];
        let back_to = before.hash.clone();
        let change = Change {
            kind: ContentKind::Mod,
            before: Some(before),
            now: Some(now),
        };
        let mut wanted = without(&lock, &[change]);
        switch_on(&mut wanted, &back_to, needing_it);
        self.move_to(id, &wanted)?;
        self.remember_failed(id, &sources);
        self.trail(id).mark(&label, WaymarkKind::Update)
    }

    /// Versions that stopped this instance from working, so they aren't offered again.
    pub(crate) fn failed_updates(&self, id: &str) -> Vec<crate::lock::Source> {
        fs::read(self.paths.instance(id).join(FAILED_UPDATES))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub(crate) fn remember_failed(&self, id: &str, sources: &[crate::lock::Source]) {
        let mut known = self.failed_updates(id);
        for source in sources {
            // Only the last failure of a project matters, since newer ones replace it.
            let key = project_key(source);
            if key.is_some() {
                known.retain(|other| project_key(other) != key);
                known.push(source.clone());
            }
        }
        let path = self.paths.instance(id).join(FAILED_UPDATES);
        let saved = serde_json::to_vec(&known)
            .map_err(Error::from)
            .and_then(|bytes| Ok(crate::atomic::write(&path, &bytes)?));
        if let Err(error) = saved {
            tracing::warn!(%error, instance = id, "could not remember a failed update");
        }
    }
}

const FAILED_UPDATES: &str = ".waymarks/failed-updates.json";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lock::{Loader, Origin, Side, Source};

    struct Fixture {
        _dir: tempfile::TempDir,
        core: Core,
        id: String,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let core = Core::new(dir.path(), crate::event::silent()).unwrap();
            let id = core
                .register_instance("Test", "1.21.4", Loader::default(), "1.21.4".into(), None)
                .unwrap()
                .id;
            Fixture {
                _dir: dir,
                core,
                id,
            }
        }

        /// A mod at a version, with its file in the store.
        fn version(&self, name: &str, version: &str) -> LockedMod {
            let path = self.core.paths.cache().join("made.jar");
            fs::create_dir_all(self.core.paths.cache()).unwrap();
            fs::write(&path, format!("{name} {version}")).unwrap();
            let stored = self.core.store.add(&path, Placement::Copy).unwrap();
            LockedMod {
                name: name.into(),
                file: format!("{name}-{version}.jar"),
                hash: stored.hash,
                size: stored.size,
                enabled: true,
                source: Source::Modrinth {
                    project: name.into(),
                    version: version.into(),
                },
                origin: Origin::Manual,
                side: Side::Both,
                version: Some(version.into()),
                icon: None,
                group: None,
                tags: Vec::new(),
                requires: Vec::new(),
                remote_hash: None,
            }
        }

        fn set(&self, mods: Vec<LockedMod>, label: &str) {
            let mut lock = self.core.lockfile(&self.id).unwrap();
            lock.mods = mods;
            self.core.move_to(&self.id, &lock).unwrap();
            self.core
                .trail(&self.id)
                .mark(label, WaymarkKind::Update)
                .unwrap();
        }

        fn on_disk(&self) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(self.core.paths.game(&self.id).join("mods"))
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }
    }

    #[test]
    fn one_mod_goes_back_and_the_others_keep_their_updates() {
        let f = Fixture::new();
        let mut api = f.version("api", "1");
        let mut iris = f.version("iris", "1");
        iris.requires = vec![api.hash.clone()];
        f.set(vec![api.clone(), iris.clone()], "Installed");
        api = f.version("api", "2");
        iris = f.version("iris", "2");
        iris.requires = vec![api.hash.clone()];
        iris.enabled = false;
        iris.tags = vec!["looks".into()];
        f.set(vec![api.clone(), iris.clone()], "Updated 2 files");
        assert_eq!(f.on_disk(), ["api-2.jar", "iris-2.jar.disabled"]);

        assert_eq!(
            f.core
                .version_before(&f.id, &api.hash)
                .unwrap()
                .unwrap()
                .version
                .as_deref(),
            Some("1")
        );
        let mark = f
            .core
            .go_back_a_version(&f.id, &api.hash, &[])
            .unwrap()
            .unwrap();
        assert_eq!(mark.label, "Put api back to 1");
        assert_eq!(f.on_disk(), ["api-1.jar", "iris-2.jar.disabled"]);

        let lock = f.core.lockfile(&f.id).unwrap();
        assert_eq!(lock.mods[0].version.as_deref(), Some("1"));
        assert_eq!(lock.mods[1].requires, [lock.mods[0].hash.clone()]);
        f.core.go_back_a_version(&f.id, &iris.hash, &[]).unwrap();
        let lock = f.core.lockfile(&f.id).unwrap();
        assert!(lock.mods[1].enabled, "switched on again");
        assert_eq!(lock.mods[1].tags, ["looks"]);
        assert_eq!(f.on_disk(), ["api-1.jar", "iris-1.jar"]);

        let first = &lock.mods[0].hash;
        assert!(f.core.version_before(&f.id, first).unwrap().is_none());
        // The versions that were left behind aren't offered straight away again.
        assert_eq!(f.core.failed_updates(&f.id), [api.source, iris.source]);
    }

    #[test]
    fn mods_that_were_off_because_of_it_come_back_on_once_they_can_run() {
        let f = Fixture::new();
        let api = f.version("api", "1");
        f.set(vec![api.clone()], "Installed");
        let (mut api, mut other) = (f.version("api", "2"), f.version("other", "1"));
        let (mut addon, mut both) = (f.version("addon", "1"), f.version("both", "1"));
        addon.requires = vec![api.hash.clone()];
        both.requires = vec![api.hash.clone(), other.hash.clone()];
        for entry in [&mut api, &mut other, &mut addon, &mut both] {
            entry.enabled = false;
        }
        let needing = [addon.hash.clone(), both.hash.clone()];
        f.set(vec![api.clone(), other, addon, both], "Turned off 2 mods");

        f.core
            .go_back_a_version(&f.id, &api.hash, &needing)
            .unwrap();
        assert_eq!(
            f.on_disk(),
            [
                "addon-1.jar",
                "api-1.jar",
                "both-1.jar.disabled",
                "other-1.jar.disabled"
            ]
        );
    }

    #[test]
    fn a_mod_with_only_one_version_has_nothing_to_go_back_to() {
        let f = Fixture::new();
        let only = f.version("only", "1");
        f.set(vec![only.clone()], "Installed");
        assert!(f.core.version_before(&f.id, &only.hash).unwrap().is_none());
        assert!(f.core.go_back_a_version(&f.id, &only.hash, &[]).is_err());
        assert_eq!(f.on_disk(), ["only-1.jar"]);
    }

    #[test]
    fn what_an_update_added_leaves_and_what_it_took_comes_back() {
        let f = Fixture::new();
        let (kept, taken, added) = (
            f.version("kept", "1"),
            f.version("taken", "1"),
            f.version("added", "1"),
        );
        let mut lock = Lockfile::new("1.21.4", Loader::default());
        lock.mods = vec![kept.clone(), added.clone()];
        let undone = [
            Change {
                kind: ContentKind::Mod,
                before: None,
                now: Some(added),
            },
            Change {
                kind: ContentKind::Mod,
                before: Some(taken.clone()),
                now: None,
            },
        ];
        assert_eq!(without(&lock, &undone).mods, [kept, taken]);
    }

    #[test]
    fn nothing_moves_when_a_version_is_missing_from_the_store() {
        let f = Fixture::new();
        let (one, two) = (f.version("one", "1"), f.version("two", "1"));
        f.set(vec![one.clone(), two.clone()], "Installed");
        let mut lost = f.version("one", "0");
        lost.hash = "0".repeat(64);
        let mut lock = f.core.lockfile(&f.id).unwrap();
        lock.mods = vec![lost];
        assert!(f.core.move_to(&f.id, &lock).is_err());
        assert_eq!(f.on_disk(), ["one-1.jar", "two-1.jar"]);
    }
}
