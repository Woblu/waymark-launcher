//! The content-addressed store. Every file is kept once, named by its BLAKE3
//! hash, no matter how many instances or waymarks refer to it. That one rule
//! is what makes snapshots cheap, and it's why a second copy of a modpack
//! costs almost no disk space.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::error::Result;

#[derive(Clone, Debug)]
pub struct Store {
    root: PathBuf,
    /// Everything stored since the launcher started. An install stores its
    /// files before any lockfile names them, so clearing space never takes
    /// these until the next start.
    fresh: Arc<Mutex<HashSet<String>>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stored {
    pub hash: String,
    pub size: u64,
}

/// How a stored file reaches an instance. Archives are immutable in practice,
/// so hard links are safe and instant. Anything the game might edit in place,
/// like a config file, gets its own copy so the edit can't reach into the store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    Link,
    Copy,
}

impl Placement {
    pub fn for_path(path: &str) -> Placement {
        let lower = path.to_ascii_lowercase();
        let immutable = [".jar", ".zip", ".jar.disabled", ".zip.disabled"];
        if immutable.iter().any(|ending| lower.ends_with(ending)) {
            Placement::Link
        } else {
            Placement::Copy
        }
    }
}

pub fn hash_file(path: &Path) -> Result<Stored> {
    let mut file = fs::File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let size = hasher.update_reader(&mut file)?.count();
    Ok(Stored {
        hash: hasher.finalize().to_hex().to_string(),
        size,
    })
}

impl Store {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Store {
            root: root.into(),
            fresh: Arc::default(),
        }
    }

    /// Hashes also come back from lockfiles and waymarks on disk, so anything
    /// that isn't a BLAKE3 hex digest gets a path that can never exist instead
    /// of a crash or a path outside the store.
    pub fn path_of(&self, hash: &str) -> PathBuf {
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return self.root.join("not-a-hash");
        }
        self.root.join(&hash[..2]).join(hash)
    }

    pub fn contains(&self, hash: &str) -> bool {
        self.path_of(hash).is_file()
    }

    pub fn add(&self, source: &Path, placement: Placement) -> Result<Stored> {
        let stored = hash_file(source)?;
        self.fresh
            .lock()
            .expect("store lock poisoned")
            .insert(stored.hash.clone());
        let target = self.path_of(&stored.hash);
        if !target.is_file() {
            fs::create_dir_all(target.parent().expect("store paths have a parent"))?;
            match placement {
                Placement::Link if fs::hard_link(source, &target).is_ok() => {}
                _ => copy_atomic(source, &target)?,
            }
        }
        seal(&target);
        Ok(stored)
    }

    /// Puts a stored file at `dest`, replacing whatever is there.
    pub fn place(&self, hash: &str, dest: &Path, placement: Placement) -> Result<()> {
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        match fs::remove_file(dest) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
        let source = self.path_of(hash);
        match placement {
            Placement::Link if fs::hard_link(&source, dest).is_ok() => {}
            _ => {
                // A copy carries the store's read-only mark along, but it's the
                // instance's own file, so it can be changed like any other.
                copy_atomic(&source, dest)?;
                unseal(dest);
            }
        }
        Ok(())
    }

    /// Marks every stored file read-only, including ones stored before
    /// stored files were sealed. Cheap, so it runs at every start.
    pub fn seal_all(&self) {
        for entry in WalkDir::new(&self.root)
            .min_depth(2)
            .max_depth(2)
            .into_iter()
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_type().is_file())
        {
            seal(entry.path());
        }
    }

    pub fn verify(&self, hash: &str) -> bool {
        hash_file(&self.path_of(hash)).is_ok_and(|stored| stored.hash == hash)
    }

    /// Deletes everything no waymark or instance refers to any more, and
    /// reports the bytes freed.
    pub fn collect_garbage(&self, live: &HashSet<String>) -> Result<u64> {
        let fresh = self.fresh.lock().expect("store lock poisoned").clone();
        let mut freed = 0;
        for entry in WalkDir::new(&self.root).min_depth(2).max_depth(2) {
            let entry = entry.map_err(io::Error::from)?;
            let Some(name) = entry.file_name().to_str() else {
                continue;
            };
            if entry.file_type().is_file() && !live.contains(name) && !fresh.contains(name) {
                freed += entry.metadata().map_err(io::Error::from)?.len();
                fs::remove_file(entry.path())?;
            }
        }
        Ok(freed)
    }
}

/// Stored files never change. Jars and zips are hard-linked into every
/// instance and waymark that uses them, so an edit made through one instance
/// would reach all of them; marking the file read-only makes the file system
/// refuse it instead. Renaming and deleting a link still work, so turning a mod
/// off or removing it is unaffected.
fn seal(path: &Path) {
    if let Ok(meta) = fs::metadata(path)
        && !meta.permissions().readonly()
    {
        let mut permissions = meta.permissions();
        permissions.set_readonly(true);
        let _ = fs::set_permissions(path, permissions);
    }
}

fn unseal(path: &Path) {
    let Ok(meta) = fs::metadata(path) else { return };
    let mut permissions = meta.permissions();
    // `set_readonly(false)` would make the file writable by everyone on Unix.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        permissions.set_mode(permissions.mode() | 0o200);
    }
    // On Windows this only clears the read-only attribute.
    #[cfg(not(unix))]
    #[allow(clippy::permissions_set_readonly_false)]
    permissions.set_readonly(false);
    let _ = fs::set_permissions(path, permissions);
}

/// Turns a link into a file of its own with the same content and date, which can be
/// changed without changing what it was linked to.
pub(crate) fn unlink(path: &Path) -> Result<()> {
    let modified = fs::metadata(path)?.modified()?;
    let part = crate::atomic::temp_beside(path);
    let swapped = fs::copy(path, &part)
        .and_then(|_| {
            unseal(&part);
            fs::File::options()
                .write(true)
                .open(&part)?
                .set_modified(modified)
        })
        // Windows won't put a file in the place of a read-only one.
        .and_then(|()| fs::remove_file(path))
        .and_then(|()| fs::rename(&part, path));
    if let Err(error) = swapped {
        // Once the link is gone, the copy is all there is.
        if path.exists() {
            let _ = fs::remove_file(&part);
        }
        return Err(error.into());
    }
    Ok(())
}

fn copy_atomic(source: &Path, target: &Path) -> Result<()> {
    let part = crate::atomic::temp_beside(target);
    if let Err(error) = fs::copy(source, &part).and_then(|_| fs::rename(&part, target)) {
        let _ = fs::remove_file(&part);
        return Err(error.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("store"));
        (dir, store)
    }

    #[test]
    fn identical_files_are_stored_once() {
        let (dir, store) = setup();
        let (a, b) = (dir.path().join("a.jar"), dir.path().join("b.jar"));
        fs::write(&a, b"same bytes").unwrap();
        fs::write(&b, b"same bytes").unwrap();
        assert_eq!(
            store.add(&a, Placement::Link).unwrap(),
            store.add(&b, Placement::Link).unwrap()
        );
    }

    #[test]
    fn copied_placement_cannot_alter_the_store() {
        let (dir, store) = setup();
        let source = dir.path().join("mod.toml");
        fs::write(&source, b"original").unwrap();
        let stored = store.add(&source, Placement::Copy).unwrap();
        let placed = dir.path().join("placed.toml");
        store.place(&stored.hash, &placed, Placement::Copy).unwrap();
        fs::write(&placed, b"edited by the game").unwrap();
        assert!(store.verify(&stored.hash));
    }

    #[test]
    fn a_linked_jar_cannot_be_edited_through_one_instance() {
        let (dir, store) = setup();
        let source = dir.path().join("downloaded.jar");
        fs::write(&source, b"jar").unwrap();
        let stored = store.add(&source, Placement::Link).unwrap();
        let (a, b) = (
            dir.path().join("a/mods/m.jar"),
            dir.path().join("b/mods/m.jar"),
        );
        store.place(&stored.hash, &a, Placement::Link).unwrap();
        store.place(&stored.hash, &b, Placement::Link).unwrap();

        assert!(fs::OpenOptions::new().write(true).open(&a).is_err());
        assert!(store.verify(&stored.hash));
        // Turning it off and removing it still work.
        let disabled = a.with_extension("jar.disabled");
        fs::rename(&a, &disabled).unwrap();
        fs::remove_file(&disabled).unwrap();
        assert!(b.is_file() && store.verify(&stored.hash));
    }

    #[test]
    fn files_stored_before_sealing_are_sealed_at_start() {
        let (dir, store) = setup();
        let source = dir.path().join("old.jar");
        fs::write(&source, b"jar").unwrap();
        let stored = store.add(&source, Placement::Copy).unwrap();
        let path = store.path_of(&stored.hash);
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(&path, permissions).unwrap();

        store.seal_all();
        assert!(fs::metadata(&path).unwrap().permissions().readonly());
    }

    #[test]
    fn storing_a_copy_leaves_the_original_writable() {
        let (dir, store) = setup();
        let original = dir.path().join("other-launcher/mods/m.jar");
        fs::create_dir_all(original.parent().unwrap()).unwrap();
        fs::write(&original, b"jar").unwrap();
        store.add(&original, Placement::Copy).unwrap();
        assert!(!fs::metadata(&original).unwrap().permissions().readonly());
    }

    #[test]
    fn linked_placement_replaces_an_existing_file() {
        let (dir, store) = setup();
        let source = dir.path().join("mod.jar");
        fs::write(&source, b"new").unwrap();
        let stored = store.add(&source, Placement::Copy).unwrap();
        let placed = dir.path().join("placed.jar");
        fs::write(&placed, b"old").unwrap();
        store.place(&stored.hash, &placed, Placement::Link).unwrap();
        assert_eq!(fs::read(&placed).unwrap(), b"new");
    }

    #[test]
    fn garbage_collection_keeps_live_files() {
        let (dir, store) = setup();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        fs::write(&a, b"keep").unwrap();
        fs::write(&b, b"drop").unwrap();
        let keep = store.add(&a, Placement::Copy).unwrap();
        let drop = store.add(&b, Placement::Copy).unwrap();
        // The next start, when nothing is mid-install.
        let store = Store::new(dir.path().join("store"));
        let freed = store
            .collect_garbage(&HashSet::from([keep.hash.clone()]))
            .unwrap();
        assert_eq!(freed, 4);
        assert!(store.contains(&keep.hash));
        assert!(!store.contains(&drop.hash));
    }

    #[test]
    fn files_stored_during_this_run_survive_garbage_collection() {
        let (dir, store) = setup();
        let path = dir.path().join("mid-install.jar");
        fs::write(&path, b"no lockfile names me yet").unwrap();
        let stored = store.add(&path, Placement::Link).unwrap();
        assert_eq!(store.clone().collect_garbage(&HashSet::new()).unwrap(), 0);
        assert!(store.contains(&stored.hash));
    }

    #[test]
    fn a_hash_that_is_not_a_hash_never_leaves_the_store() {
        let (dir, store) = setup();
        for bad in [
            "",
            "a",
            "../../../../etc/passwd",
            &"g".repeat(64),
            &"a".repeat(65),
        ] {
            let path = store.path_of(bad);
            assert!(path.starts_with(dir.path().join("store")), "{bad}");
            assert!(!store.contains(bad));
        }
    }

    #[test]
    fn placement_follows_file_type() {
        assert_eq!(Placement::for_path("mods/sodium.jar"), Placement::Link);
        assert_eq!(
            Placement::for_path("mods/sodium.jar.disabled"),
            Placement::Link
        );
        assert_eq!(Placement::for_path("config/sodium.json"), Placement::Copy);
    }
}
