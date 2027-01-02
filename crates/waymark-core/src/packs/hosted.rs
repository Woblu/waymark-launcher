//! Shared instances: one player's instance, kept up to date for the players they let
//! in. Each version is a file on the friends server. It names what's on a store by id,
//! so those files still come from the store, and only holds the rest: mods no store
//! has, and the config files the owner chose.
//!
//! For the players it's shared with, a shared instance is a pack. Installing and
//! updating go through the same merge, so their own mods, edits and removals stay.
//! The file comes from another player, so nothing in it is trusted.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;

use super::listed::Listed;
use super::{
    InstalledFile, LOOKUP_BATCH, PackOrigin, PackResult, PackTree, blocking, conclude, file_name,
    is_code, project_key, read_entry,
};
use crate::Core;
use crate::content::{ContentKind, ContentSource};
use crate::error::{Error, Result};
use crate::event::Task;
use crate::install::safe_relative;
use crate::instance::{CUSTOM_ICON, ICON_FILE, MAX_ICON_BYTES};
use crate::lock::{Loader, Lockfile, Source, content_folder};
use crate::pack_export::{config_overrides, pack_entries, remote_hashes};
use crate::share::plain;
use crate::social::SharedFile;
use crate::store::hash_file;
use crate::waymarks::TRACKED_FILES;

/// What the owner's side remembers about an instance it shares.
const SHARING: &str = ".waymarks/sharing.json";
const INDEX: &str = "waymark.json";
const ICON: &str = "icon";
const FORMAT: u32 = 1;
/// The most the server takes for one version.
const MAX_FILE: u64 = 50 * 1024 * 1024;
const MAX_NAME: usize = 80;
/// Far more than any real instance has, so a made-up list can't go on forever.
const MOST_FILES: usize = 5000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct IndexFile {
    kind: ContentKind,
    /// Where it is, which is also how a file the pack carries is found.
    path: String,
    name: String,
    #[serde(default)]
    version: Option<String>,
    /// The file's own hash, only used to tell what changed.
    hash: String,
    source: Source,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Index {
    format: u32,
    name: String,
    minecraft: String,
    loader: Loader,
    files: Vec<IndexFile>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Sharing {
    id: String,
    /// The Waymark account it's shared from.
    account: String,
    revision: u32,
    /// Config files the player keeps to themselves.
    left_out: BTreeSet<String>,
    files: Vec<IndexFile>,
    /// Config files as they were sent, by path.
    configs: BTreeMap<String, String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SharedRole {
    Owner,
    Member,
}

/// How an instance is part of a shared one.
#[derive(Clone, Debug, Serialize)]
pub struct SharedLink {
    pub id: String,
    pub role: SharedRole,
    /// The Waymark account an owner shares it from.
    pub account: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ChangeKind {
    Added,
    Updated,
    Removed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SharedChange {
    pub change: ChangeKind,
    pub name: String,
    pub from: Option<String>,
    pub to: Option<String>,
    /// A program file that isn't on a store, so no store has looked at it.
    pub unknown: bool,
}

/// A version of a shared instance, before it's installed or updated to.
#[derive(Clone, Debug, Serialize)]
pub struct SharedPreview {
    pub id: String,
    pub name: String,
    pub owner: String,
    pub minecraft: String,
    pub loader: Loader,
    pub revision: u32,
    pub changes: Vec<SharedChange>,
    /// How many config files are new or different.
    pub configs: usize,
    /// Program files that aren't on a store, new in this version.
    pub unknown: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SharedConfig {
    pub path: String,
    pub size: u64,
    pub shared: bool,
    /// Different from what was sent last time.
    pub changed: bool,
}

/// What sending an instance would send.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SendPreview {
    /// Nothing was sent before.
    pub first: bool,
    pub changes: Vec<SharedChange>,
    pub configs: Vec<SharedConfig>,
    /// Mods that aren't on a store, which travel inside.
    pub custom: Vec<String>,
}

fn wrong() -> Error {
    Error::Other("That shared instance can't be read. Ask its owner to send it again.".into())
}

fn printable(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME)
        .collect()
}

/// Checks an index another player wrote.
fn checked(mut index: Index) -> Result<Index> {
    if index.format > FORMAT {
        return Err(Error::Other(
            "Update Waymark Launcher to open this shared instance.".into(),
        ));
    }
    let store = |file: &IndexFile| match &file.source {
        Source::Modrinth { project, version } => plain(project) && plain(version),
        Source::CurseForge { .. } | Source::Manual => true,
    };
    let fits = |file: &IndexFile| {
        file.kind != ContentKind::DataPack
            && file.kind != ContentKind::Modpack
            && store(file)
            && safe_relative(&file.path).is_ok()
    };
    let versions = [
        Some(index.minecraft.as_str()),
        index.loader.version.as_deref(),
    ];
    if index.files.len() > MOST_FILES
        || !index.files.iter().all(fits)
        || !versions.into_iter().flatten().all(plain)
    {
        return Err(wrong());
    }
    index.name = printable(&index.name);
    for file in &mut index.files {
        file.name = printable(&file.name);
        file.version = file.version.as_deref().map(printable);
    }
    Ok(index)
}

/// What's different between two lists. A file keeps its place in the comparison by its
/// hash first, then by its store project, then by where it is.
fn compare(before: &[IndexFile], after: &[IndexFile]) -> Vec<SharedChange> {
    let mut left: Vec<&IndexFile> = before.iter().collect();
    let mut take = |same: &dyn Fn(&IndexFile) -> bool| {
        let at = left.iter().position(|old| same(old))?;
        Some(left.remove(at))
    };
    let fresh: Vec<&IndexFile> = after
        .iter()
        .filter(|new| take(&|old| old.hash == new.hash).is_none())
        .collect();
    let unknown = |file: &IndexFile| matches!(file.source, Source::Manual) && is_code(&file.path);
    let mut changes: Vec<SharedChange> = fresh
        .into_iter()
        .map(|new| {
            let key = project_key(&new.source);
            let old = take(&|old| key.is_some() && project_key(&old.source) == key)
                .or_else(|| take(&|old| old.path == new.path));
            SharedChange {
                change: if old.is_some() {
                    ChangeKind::Updated
                } else {
                    ChangeKind::Added
                },
                name: new.name.clone(),
                from: old.and_then(|old| old.version.clone()),
                to: new.version.clone(),
                unknown: unknown(new),
            }
        })
        .collect();
    changes.extend(left.into_iter().map(|old| SharedChange {
        change: ChangeKind::Removed,
        name: old.name.clone(),
        from: old.version.clone(),
        to: None,
        unknown: false,
    }));
    changes.sort_by_key(|change| (change.change as u8, change.name.to_lowercase()));
    changes
}

fn write_file(
    target: &Path,
    index: &Index,
    inside: &[(String, PathBuf)],
    icon: Option<&Path>,
) -> Result<()> {
    let problem = |error: zip::result::ZipError| Error::Other(error.to_string());
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut zip = zip::ZipWriter::new(fs::File::create(target)?);
    let options = SimpleFileOptions::default().large_file(false);
    zip.start_file(INDEX, options).map_err(problem)?;
    zip.write_all(&serde_json::to_vec(index)?)?;
    if let Some(icon) = icon {
        zip.start_file(ICON, options).map_err(problem)?;
        std::io::copy(&mut fs::File::open(icon)?, &mut zip)?;
    }
    for (relative, source) in inside {
        zip.start_file(format!("overrides/{relative}"), options)
            .map_err(problem)?;
        std::io::copy(&mut fs::File::open(source)?, &mut zip)?;
    }
    zip.finish().map_err(problem)?;
    Ok(())
}

/// The files a version carries, by path, with their hashes.
fn carried(file: &Path) -> Result<BTreeMap<String, String>> {
    let mut archive = zip::ZipArchive::new(fs::File::open(file)?)?;
    let mut found = BTreeMap::new();
    let mut left = super::MAX_UNPACKED;
    for at in 0..archive.len() {
        let mut entry = archive.by_index(at)?;
        let Some(path) = entry
            .name()?
            .strip_prefix("overrides/")
            .filter(|_| !entry.is_dir())
            .map(str::to_string)
        else {
            continue;
        };
        safe_relative(&path)?;
        let mut hasher = blake3::Hasher::new();
        let read = std::io::copy(&mut entry.by_ref().take(left), &mut hasher)?;
        left -= read;
        if left == 0 {
            return Err(wrong());
        }
        found.insert(path, hasher.finalize().to_hex().to_string());
    }
    Ok(found)
}

/// What a version has in it. Files it carries go by what's really there, whatever the
/// index says about them.
fn contents(file: &Path) -> Result<(Index, Vec<IndexFile>, BTreeMap<String, String>)> {
    let index = checked(read_entry(file, INDEX)?)?;
    let mut carried = carried(file)?;
    let mut files = Vec::new();
    for known in &index.files {
        if !matches!(known.source, Source::Manual) {
            files.push(known.clone());
        } else if let Some(hash) = carried.remove(&known.path) {
            files.push(IndexFile {
                hash,
                ..known.clone()
            });
        }
    }
    // Anything the index keeps quiet about still shows up, as itself.
    let (loose, configs): (BTreeMap<_, _>, BTreeMap<_, _>) = carried
        .into_iter()
        .partition(|(path, _)| is_code(path) || path.starts_with("mods/"));
    files.extend(loose.into_iter().map(|(path, hash)| IndexFile {
        kind: ContentKind::Mod,
        name: file_name(&path),
        path,
        version: None,
        hash,
        source: Source::Manual,
    }));
    Ok((index, files, configs))
}

/// The same list, for what a version put here before.
fn installed(files: &BTreeMap<String, InstalledFile>, lock: &Lockfile) -> Vec<IndexFile> {
    files
        .iter()
        .map(|(key, file)| {
            let known = lock
                .everything()
                .map(|(_, entry)| entry)
                .find(|entry| entry.hash == file.hash);
            // The key says which project it is, even once the player changed the file.
            let source = match key.split_once(':') {
                Some(("modrinth", project)) => Source::Modrinth {
                    project: project.into(),
                    version: String::new(),
                },
                Some(("curseforge", project)) => {
                    project
                        .parse()
                        .map_or(Source::Manual, |id| Source::CurseForge {
                            project: id,
                            file: 0,
                        })
                }
                _ => Source::Manual,
            };
            IndexFile {
                kind: ContentKind::Mod,
                path: file.path.clone(),
                name: known.map_or_else(|| file_name(&file.path), |entry| entry.name.clone()),
                version: known.and_then(|entry| entry.version.clone()),
                hash: file.hash.clone(),
                source,
            }
        })
        .collect()
}

fn is_content(path: &str) -> bool {
    ["mods/", "resourcepacks/", "shaderpacks/"]
        .iter()
        .any(|folder| path.starts_with(folder))
        || is_code(path)
}

impl Core {
    fn sharing(&self, id: &str) -> Option<Sharing> {
        serde_json::from_slice(&fs::read(self.paths.instance(id).join(SHARING)).ok()?).ok()
    }

    fn save_sharing(&self, id: &str, sharing: &Sharing) -> Result<()> {
        let path = self.paths.instance(id).join(SHARING);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        crate::atomic::write(&path, &serde_json::to_vec(sharing)?)?;
        Ok(())
    }

    /// The shared instance this one belongs to, if there is one.
    pub fn shared_link(&self, id: &str) -> Option<SharedLink> {
        if let Some(sharing) = self.sharing(id) {
            return Some(SharedLink {
                id: sharing.id,
                role: SharedRole::Owner,
                account: Some(sharing.account),
            });
        }
        let origin = self.pack_state(id)?.origin;
        (origin.source == ContentSource::Shared).then_some(SharedLink {
            id: origin.project,
            role: SharedRole::Member,
            account: None,
        })
    }

    /// Everything that would be sent: the list, and the files that travel inside.
    async fn gather(&self, id: &str) -> Result<(Index, Vec<(String, PathBuf)>)> {
        let instance = self.instance(id)?;
        let lock = self.lockfile_as_it_is(id)?;
        let game = self.paths.game(id);
        let entries = pack_entries(&lock);
        // A file dropped in by hand is often on Modrinth too, and then it needn't travel.
        let asked = entries
            .iter()
            .filter(|(_, _, entry)| !matches!(entry.source, Source::CurseForge { .. }))
            .map(|(_, _, entry)| (entry.remote_hash.clone(), self.store.path_of(&entry.hash)))
            .collect();
        let mut hashes = remote_hashes(asked).await?.into_iter();
        let hashes: Vec<Option<String>> = entries
            .iter()
            .map(|(_, _, entry)| match entry.source {
                Source::CurseForge { .. } => None,
                _ => hashes.next().flatten(),
            })
            .collect();
        let wanted: Vec<String> = hashes.iter().flatten().cloned().collect();
        let mut known = std::collections::HashMap::new();
        for chunk in wanted.chunks(LOOKUP_BATCH) {
            known.extend(crate::modrinth::versions_for_files(&self.net, chunk).await?);
        }

        let mut inside = Vec::new();
        let mut files = Vec::new();
        for ((kind, path, entry), hash) in entries.iter().zip(&hashes) {
            let on_modrinth = hash.as_ref().and_then(|hash| {
                let version = known.get(hash)?;
                // Only the main file of a version can be asked for by its id.
                (version.primary_file()?.hashes.sha512 == *hash).then(|| Source::Modrinth {
                    project: version.project_id.clone(),
                    version: version.id.clone(),
                })
            });
            let source = match (&entry.source, on_modrinth) {
                (source @ Source::CurseForge { .. }, _) => source.clone(),
                (_, Some(source)) => source,
                (_, None) => {
                    inside.push((
                        path.clone(),
                        game.join(content_folder(*kind, entry))
                            .join(entry.disk_name()),
                    ));
                    Source::Manual
                }
            };
            files.push(IndexFile {
                kind: *kind,
                path: path.clone(),
                name: entry.name.clone(),
                version: entry.version.clone(),
                hash: entry.hash.clone(),
                source,
            });
        }
        let index = Index {
            format: FORMAT,
            name: instance.name,
            minecraft: lock.minecraft,
            loader: lock.loader,
            files,
        };
        Ok((index, inside))
    }

    /// The config files there are, with a hash of each.
    async fn shareable_configs(&self, id: &str) -> Result<Vec<(String, PathBuf, u64, String)>> {
        let game = self.paths.game(id);
        blocking(move || {
            config_overrides(&game)?
                .into_iter()
                .filter(|(path, _)| !is_code(path))
                .map(|(path, file)| {
                    let stored = hash_file(&file)?;
                    Ok((path, file, stored.size, stored.hash))
                })
                .collect()
        })
        .await
    }

    /// What sending this instance would send, so the player can look first.
    pub async fn send_preview(&self, id: &str) -> Result<SendPreview> {
        let before = self.sharing(id);
        let (index, _) = self.gather(id).await?;
        let first = before.is_none();
        let before = before.unwrap_or_else(first_choices);
        let configs = self
            .shareable_configs(id)
            .await?
            .into_iter()
            .map(|(path, _, size, hash)| SharedConfig {
                shared: !before.left_out.contains(&path),
                changed: before.configs.get(&path) != Some(&hash),
                path,
                size,
            })
            .collect();
        Ok(SendPreview {
            first,
            changes: compare(&before.files, &index.files),
            custom: index
                .files
                .iter()
                .filter(|file| matches!(file.source, Source::Manual))
                .map(|file| file.name.clone())
                .collect(),
            configs,
        })
    }

    /// Sends an instance as it is now. The first time starts sharing it.
    pub async fn send_shared(&self, id: &str, left_out: Vec<String>) -> Result<u32> {
        if self
            .shared_link(id)
            .is_some_and(|link| link.role == SharedRole::Member)
        {
            return Err(Error::Other(
                "This instance is shared by someone else. Copy it first to share your own.".into(),
            ));
        }
        let _claim = self.claim(id)?;
        let name = self.instance(id)?.name;
        let task = Task::start(&self.events, format!("Sharing {name}"));
        let sent = self.send_version(id, left_out, &task).await;
        match &sent {
            Ok(_) => task.finish(),
            Err(error) => task.fail(error.to_string()),
        }
        sent
    }

    async fn send_version(&self, id: &str, left_out: Vec<String>, task: &Task) -> Result<u32> {
        let account = self
            .friend_account()
            .await?
            .ok_or_else(|| Error::Auth("Sign in to your Waymark Launcher account first".into()))?;
        let before = self.sharing(id);
        if let Some(before) = &before
            && before.account != account
        {
            return Err(Error::Other(format!(
                "{} shares this instance. Sign in as them to update it.",
                before.account
            )));
        }
        task.progress(0, 1, "Getting it ready");
        let (index, mut inside) = self.gather(id).await?;
        let left_out: BTreeSet<String> = left_out.into_iter().collect();
        let mut configs = BTreeMap::new();
        for (path, file, _, hash) in self.shareable_configs(id).await? {
            if !left_out.contains(&path) {
                inside.push((path.clone(), file));
                configs.insert(path, hash);
            }
        }

        let staged = self.staging_dir();
        let target = staged.join("version");
        let icon = Some(self.paths.instance(id).join(ICON_FILE)).filter(|path| path.is_file());
        let (file, list) = (target.clone(), index.clone());
        let sha256 = blocking(move || {
            write_file(&file, &list, &inside, icon.as_deref())?;
            if fs::metadata(&file)?.len() > MAX_FILE {
                return Err(Error::Other(
                    "The mods that aren't on a store and the settings files come to more than 50 MB, which is too much to share.".into(),
                ));
            }
            sha256_of(&file)
        })
        .await?;

        let mut started = false;
        let shared = match &before {
            Some(before) => before.id.clone(),
            None => {
                started = true;
                self.share_start(&index.name).await?
            }
        };
        task.progress(0, 1, "Sending it");
        let sent = self
            .upload_shared(
                &shared,
                &sha256,
                &target,
                (&index.name, &index.minecraft, index.loader.kind.slug()),
            )
            .await;
        if sent.is_err() && started {
            let _ = self.share_stop(&shared).await;
        }
        let revision = sent?;
        self.save_sharing(
            id,
            &Sharing {
                id: shared,
                account,
                revision,
                left_out,
                files: index.files,
                configs,
            },
        )?;
        self.clear_shared_leftovers().await;
        Ok(revision)
    }

    /// Stops sharing. Everyone keeps the copy they have.
    pub async fn stop_sharing(&self, shared: &str) -> Result<()> {
        self.share_stop(shared).await?;
        self.clear_shared_leftovers().await;
        for entry in self.library()? {
            let id = &entry.instance.id;
            if self.sharing(id).is_some_and(|sharing| sharing.id == shared) {
                fs::remove_file(self.paths.instance(id).join(SHARING))?;
            }
        }
        Ok(())
    }

    /// Downloads the current version, unless it's here from looking at it before.
    async fn shared_version(&self, shared: &str) -> Result<(SharedFile, PathBuf)> {
        let about = self.shared_file(shared).await?;
        if about.sha256.len() != 64 || !about.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(wrong());
        }
        let target = self
            .paths
            .cache()
            .join("shared")
            .join(format!("{}.zip", about.sha256));
        let here = target.clone();
        let wanted = about.sha256.clone();
        let good = move || Ok(here.is_file() && sha256_of(&here)? == wanted);
        if !blocking(good.clone()).await? {
            if let Some(folder) = target.parent() {
                // One version at a time is enough to keep.
                let _ = fs::remove_dir_all(folder);
                fs::create_dir_all(folder)?;
            }
            self.download_shared(&about.file, &target, MAX_FILE).await?;
            if !blocking(good).await? {
                let _ = fs::remove_file(&target);
                return Err(Error::Other(
                    "That shared instance arrived damaged. Try again.".into(),
                ));
            }
        }
        Ok((about, target))
    }

    /// What a shared instance has in it, or what an update would change in `instance`.
    pub async fn shared_preview(
        &self,
        shared: &str,
        instance: Option<&str>,
    ) -> Result<SharedPreview> {
        let (about, file) = self.shared_version(shared).await?;
        let (index, files, configs) = blocking(move || contents(&file)).await?;
        let mut before = Vec::new();
        let mut before_configs = BTreeMap::new();
        if let Some(id) = instance
            && let Some(state) = self.pack_state(id)
        {
            let lock = self.lockfile(id)?;
            let (content, other): (BTreeMap<_, _>, BTreeMap<_, _>) = state
                .files
                .into_iter()
                .partition(|(_, file)| is_content(&file.path));
            before = installed(&content, &lock);
            before_configs = other
                .into_values()
                .map(|file| (file.path, file.hash))
                .collect();
        }
        let changes = compare(&before, &files);
        Ok(SharedPreview {
            id: shared.to_string(),
            name: index.name,
            owner: about.owner,
            minecraft: index.minecraft,
            loader: index.loader,
            revision: about.revision,
            configs: configs
                .iter()
                .filter(|(path, hash)| before_configs.get(*path) != Some(hash))
                .count(),
            unknown: changes
                .iter()
                .filter(|change| change.unknown)
                .map(|change| change.name.clone())
                .collect(),
            changes,
        })
    }

    /// Reads a version into a tree, with the store files fetched from the stores.
    pub(super) async fn hosted_tree(
        &self,
        shared: &str,
        task: &Task,
    ) -> Result<(PackTree, PackOrigin, Option<PathBuf>)> {
        let (about, file) = self.shared_version(shared).await?;
        let (tree, icon) = self.read_hosted(&file, task).await?;
        let origin = PackOrigin {
            source: ContentSource::Shared,
            project: shared.to_string(),
            version_id: about.revision.to_string(),
            version: format!("version {}", about.revision),
        };
        Ok((tree, origin, icon.then_some(file)))
    }

    async fn read_hosted(&self, file: &Path, task: &Task) -> Result<(PackTree, bool)> {
        let path = file.to_path_buf();
        let (index, icon) = blocking(move || {
            let index = checked(read_entry(&path, INDEX)?)?;
            let archive = zip::ZipArchive::new(fs::File::open(&path)?)?;
            Ok((index, archive.index_for_name(ICON).is_some()))
        })
        .await?;
        let items: Vec<Listed> = index
            .files
            .iter()
            .filter(|file| !matches!(file.source, Source::Manual))
            .map(|file| Listed {
                kind: file.kind,
                source: file.source.clone(),
            })
            .collect();
        let mut files = BTreeMap::new();
        let mut gone = self.fetch_modrinth_list(&items, &mut files, task).await?;
        let manual = self
            .fetch_curseforge_list(&items, &mut files, &mut gone, task)
            .await?;
        // Leaving one out quietly would look like the owner removed it.
        if !gone.is_empty() {
            return Err(Error::Other(format!(
                "These aren't on their store any more, so the owner has to replace them first: {}",
                gone.join(", ")
            )));
        }
        self.add_overrides(file, vec!["overrides".into()], &mut files)
            .await?;
        let tree = PackTree {
            name: index.name,
            minecraft: index.minecraft,
            loader: index.loader,
            files: files.into_values().collect(),
            manual,
        };
        Ok((tree, icon))
    }

    /// Makes an instance from a shared one, and joins it.
    pub async fn install_shared(&self, shared: &str) -> Result<PackResult> {
        let task = Task::start(&self.events, "Installing the shared instance");
        let outcome = async {
            let (tree, origin, icon) = self.hosted_tree(shared, &task).await?;
            let mut made = self.install_tree(tree, Some(origin), None, &task).await?;
            if let Some(file) = icon {
                // The picture only makes it nicer, so nothing depends on it.
                match self.take_icon(&made.instance.id, &file) {
                    Ok(instance) => made.instance = instance,
                    Err(error) => tracing::warn!(%error, "could not use a shared icon"),
                }
            }
            if let Err(error) = self.share_accept(shared).await {
                self.discard_new_instance(&made.instance.id);
                return Err(error);
            }
            Ok(made)
        }
        .await;
        conclude(task, outcome)
    }

    fn take_icon(&self, id: &str, file: &Path) -> Result<crate::instance::Instance> {
        let mut archive = zip::ZipArchive::new(fs::File::open(file)?)?;
        let mut picture = Vec::new();
        archive
            .by_name(ICON)?
            .take(MAX_ICON_BYTES + 1)
            .read_to_end(&mut picture)?;
        let mut instance = self.instance(id)?;
        if picture.len() as u64 <= MAX_ICON_BYTES {
            fs::write(self.paths.instance(id).join(ICON_FILE), picture)?;
            instance.icon = Some(CUSTOM_ICON.to_string());
            self.save_instance(&instance)?;
        }
        Ok(instance)
    }

    /// Leaves a shared instance. The copy here stays, as an ordinary instance.
    pub async fn leave_shared(&self, shared: &str) -> Result<()> {
        self.share_leave(shared).await?;
        for entry in self.library()? {
            let id = &entry.instance.id;
            if self
                .shared_link(id)
                .is_some_and(|link| link.id == shared && link.role == SharedRole::Member)
            {
                fs::remove_file(self.paths.instance(id).join(super::PACK_STATE))?;
            }
        }
        Ok(())
    }
}

/// The game's own options are personal, so they stay home unless the player says so.
fn first_choices() -> Sharing {
    Sharing {
        left_out: TRACKED_FILES.iter().map(ToString::to_string).collect(),
        ..Sharing::default()
    }
}

fn sha256_of(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 1 << 16];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            return Ok(hex::encode(hasher.finalize()));
        }
        hasher.update(&buffer[..read]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, hash: &str, version: &str, source: Source) -> IndexFile {
        IndexFile {
            kind: ContentKind::Mod,
            path: path.into(),
            name: file_name(path),
            version: Some(version.into()),
            hash: hash.into(),
            source,
        }
    }

    fn modrinth(project: &str) -> Source {
        Source::Modrinth {
            project: project.into(),
            version: "v".into(),
        }
    }

    fn index(files: Vec<IndexFile>) -> Index {
        Index {
            format: FORMAT,
            name: "Castle".into(),
            minecraft: "1.21.4".into(),
            loader: Loader::default(),
            files,
        }
    }

    #[test]
    fn a_new_file_name_for_the_same_project_is_an_update() {
        let before = [
            file("mods/sodium-1.jar", "a", "1", modrinth("sodium")),
            file("mods/lithium.jar", "b", "1", modrinth("lithium")),
            file("mods/old.jar", "c", "1", Source::Manual),
            file("mods/own.jar", "d", "1", Source::Manual),
        ];
        let after = [
            file("mods/sodium-2.jar", "e", "2", modrinth("sodium")),
            file("mods/lithium.jar", "b", "1", modrinth("lithium")),
            file("mods/own.jar", "f", "2", Source::Manual),
            file("mods/new.jar", "g", "1", Source::Manual),
        ];
        let changes: Vec<_> = compare(&before, &after)
            .into_iter()
            .map(|change| (change.change, change.name, change.unknown))
            .collect();
        assert_eq!(
            changes,
            [
                (ChangeKind::Added, "new.jar".into(), true),
                (ChangeKind::Updated, "own.jar".into(), true),
                (ChangeKind::Updated, "sodium-2.jar".into(), false),
                (ChangeKind::Removed, "old.jar".into(), false),
            ]
        );
        assert!(compare(&after, &after).is_empty());
    }

    #[test]
    fn a_made_up_index_is_refused() {
        let good = file("mods/a.jar", "a", "1", modrinth("a"));
        assert!(checked(index(vec![good.clone()])).is_ok());
        let bad = [
            file("../a.jar", "a", "1", Source::Manual),
            file("/a.jar", "a", "1", Source::Manual),
            // Only Windows has drives. Elsewhere this is a folder inside the instance.
            #[cfg(windows)]
            file("C:/a.jar", "a", "1", Source::Manual),
            file("mods/a.jar", "a", "1", modrinth("../../user")),
        ];
        for one in bad {
            assert!(checked(index(vec![good.clone(), one])).is_err());
        }
        assert!(checked(index(vec![good.clone(); MOST_FILES + 1])).is_err());
        let mut version = index(Vec::new());
        version.minecraft = "../1.21".into();
        assert!(checked(version).is_err());
        let mut newer = index(Vec::new());
        newer.format = FORMAT + 1;
        assert!(checked(newer).is_err());
        let mut named = index(Vec::new());
        named.name = format!("a\n{}", "b".repeat(200));
        let name = checked(named).unwrap().name;
        assert!(!name.contains('\n') && name.len() == MAX_NAME);
    }

    #[test]
    fn files_the_index_keeps_quiet_about_are_still_shown() {
        let dir = tempfile::tempdir().unwrap();
        let put = |name: &str, text: &str| {
            let path = dir.path().join(name);
            fs::write(&path, text).unwrap();
            path
        };
        let list = index(vec![
            file("mods/sodium.jar", "s", "1", modrinth("sodium")),
            file("mods/own.jar", "a lie", "1", Source::Manual),
            file("mods/missing.jar", "m", "1", Source::Manual),
        ]);
        let inside = [
            ("mods/own.jar".to_string(), put("own", "own")),
            ("mods/sodium.jar".to_string(), put("fake", "fake")),
            ("config/run.bat".to_string(), put("bat", "bat")),
            ("config/a.toml".to_string(), put("toml", "toml")),
        ];
        let target = dir.path().join("out/version.zip");
        write_file(&target, &list, &inside, None).unwrap();

        let (read, files, configs) = contents(&target).unwrap();
        assert_eq!(read.files, list.files);
        let unknown: BTreeSet<_> = compare(&[], &files)
            .into_iter()
            .filter(|change| change.unknown)
            .map(|change| change.name)
            .collect();
        assert_eq!(
            unknown.into_iter().collect::<Vec<_>>(),
            ["own.jar", "run.bat", "sodium.jar"]
        );
        let own = files.iter().find(|file| file.path == "mods/own.jar");
        assert_eq!(own.unwrap().hash, blake3::hash(b"own").to_hex().to_string());
        assert_eq!(configs.keys().collect::<Vec<_>>(), ["config/a.toml"]);
    }

    #[test]
    fn personal_options_stay_home_at_first() {
        assert!(first_choices().left_out.contains("options.txt"));
    }
}
