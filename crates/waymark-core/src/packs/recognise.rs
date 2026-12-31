//! Tells which of the files a pack brings along are on Modrinth anyway, and what's in a
//! pack file before anything from it is installed.
//!
//! A pack can carry mods itself instead of naming them on a store. That's how a pack
//! with everything inside works, and how mods no store has get shared. It's also how
//! malware has been spread, so whatever can't be matched is named to the player first.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::Path;

use serde::Serialize;

use super::{
    CurseManifest, LOOKUP_BATCH, MAX_UNPACKED, MrpackIndex, TreeFile, blocking, curse_loader,
    is_code, modrinth_source, mrpack_loader, read_entry,
};
use crate::Core;
use crate::error::{Error, Result};
use crate::identify::{hash_all, sha512_from};
use crate::install::safe_relative;
use crate::lock::{Loader, Source};
use crate::modrinth;
use crate::store::Placement;

/// What a pack file holds, read before anything is installed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackPreview {
    pub name: String,
    pub minecraft: String,
    pub loader: Loader,
    /// Mods and other files it names on a store.
    pub linked: usize,
    /// Program files it brings along that aren't on any store Waymark can ask.
    pub unverified: Vec<String>,
}

/// A pack is a list of where to get things, plus folders of files it carries itself.
struct Contents {
    preview: PackPreview,
    /// Program files by path, with their hash.
    code: Vec<(String, String)>,
}

/// Whether a file could be on a store at all, which settings and scripts can't.
fn could_be_listed(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let folder = lower.split('/').next().unwrap_or_default();
    matches!(folder, "mods" | "resourcepacks" | "shaderpacks")
        && [".jar", ".zip", ".jar.disabled", ".zip.disabled"]
            .iter()
            .any(|ending| lower.ends_with(ending))
}

/// The code a pack carries under these folders of its zip, hashed.
fn carried_code(pack: &Path, folders: &[&str]) -> Result<Vec<(String, String)>> {
    let mut archive = zip::ZipArchive::new(fs::File::open(pack)?)?;
    let mut left = MAX_UNPACKED;
    // Later folders win over earlier ones, as they do when installing.
    let mut found = BTreeMap::new();
    for folder in folders {
        for at in 0..archive.len() {
            let mut entry = archive.by_index(at)?;
            let name = entry.name()?.to_string();
            let Some(path) = name
                .strip_prefix(folder)
                .and_then(|rest| rest.strip_prefix('/'))
            else {
                continue;
            };
            if entry.is_dir() || !is_code(path) {
                continue;
            }
            safe_relative(path)?;
            let (hash, read) = sha512_from(entry.by_ref().take(left.saturating_add(1)))?;
            left = left
                .checked_sub(read)
                .ok_or_else(|| Error::Other("refused a pack that unpacks to too much".into()))?;
            found.insert(path.replace('\\', "/"), hash);
        }
    }
    Ok(found.into_iter().collect())
}

fn read_contents(pack: &Path) -> Result<Contents> {
    let name = pack
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if name.ends_with(".mrpack") {
        let index: MrpackIndex = read_entry(pack, "modrinth.index.json")?;
        let (minecraft, loader) = mrpack_loader(&index.dependencies)?;
        let mut code = carried_code(pack, &["overrides", "client-overrides"])?;
        // GitHub and GitLab are allowed too, and nobody looks at what's put there.
        code.extend(
            index
                .files
                .iter()
                .filter(|file| is_code(&file.path))
                .filter(|file| {
                    file.downloads
                        .first()
                        .is_none_or(|url| modrinth_source(url) == Source::Manual)
                })
                .map(|file| (file.path.clone(), file.hashes.sha512.clone())),
        );
        return Ok(Contents {
            preview: PackPreview {
                name: index.name,
                minecraft,
                loader,
                linked: index.files.len(),
                unverified: Vec::new(),
            },
            code,
        });
    }
    let manifest: CurseManifest = read_entry(pack, "manifest.json")?;
    let code = carried_code(pack, &[&manifest.overrides])?;
    Ok(Contents {
        preview: PackPreview {
            name: manifest.name,
            minecraft: manifest.minecraft.version,
            loader: manifest
                .minecraft
                .mod_loaders
                .first()
                .map_or_else(Loader::default, |loader| curse_loader(&loader.id)),
            linked: manifest.files.len(),
            unverified: Vec::new(),
        },
        code,
    })
}

impl Core {
    /// Reads a pack file without installing it, so the player can be told what it
    /// carries first.
    pub async fn inspect_pack(&self, path: &Path) -> Result<PackPreview> {
        let pack = path.to_path_buf();
        let Contents { mut preview, code } = blocking(move || read_contents(&pack)).await?;
        let hashes: Vec<String> = code.iter().map(|(_, hash)| hash.clone()).collect();
        let known = self.on_modrinth(&hashes).await;
        preview.unverified = code
            .into_iter()
            .filter(|(_, hash)| !known.contains_key(hash))
            .map(|(path, _)| path)
            .collect();
        Ok(preview)
    }

    /// Looks files up by hash. Not reaching Modrinth leaves them unknown, which is the
    /// careful answer.
    pub(crate) async fn on_modrinth(
        &self,
        hashes: &[String],
    ) -> BTreeMap<String, modrinth::Version> {
        let mut known = BTreeMap::new();
        for chunk in hashes.chunks(LOOKUP_BATCH) {
            match modrinth::versions_for_files(&self.net, chunk).await {
                Ok(found) => known.extend(found),
                Err(error) => {
                    tracing::warn!(%error, "could not look up the files a pack carries");
                    break;
                }
            }
        }
        known
    }

    /// Gives files that came inside a pack the store details they'd have had if it had
    /// linked them, so they can be updated, and aren't reported as unknown.
    pub(super) async fn recognise(&self, files: &mut BTreeMap<String, TreeFile>) -> Result<()> {
        let unknown: Vec<(String, Option<String>, std::path::PathBuf)> = files
            .values()
            .filter(|file| file.source == Source::Manual && could_be_listed(&file.path))
            .map(|file| {
                (
                    file.path.clone(),
                    file.remote_hash.clone(),
                    self.store.path_of(&file.hash),
                )
            })
            .collect();
        if unknown.is_empty() {
            return Ok(());
        }
        let hashed = blocking(move || {
            let paths: Vec<_> = unknown.iter().map(|(_, _, path)| path.clone()).collect();
            let hashes = hash_all(&paths);
            Ok(unknown
                .into_iter()
                .zip(hashes)
                .filter_map(|((path, known, _), hash)| Some((path, known.or(hash)?)))
                .collect::<Vec<(String, String)>>())
        })
        .await?;
        let hashes: Vec<String> = hashed.iter().map(|(_, hash)| hash.clone()).collect();
        let known = self.on_modrinth(&hashes).await;
        for (path, hash) in hashed {
            if let (Some(version), Some(file)) = (known.get(&hash), files.get_mut(&path)) {
                file.source = Source::Modrinth {
                    project: version.project_id.clone(),
                    version: version.id.clone(),
                };
                file.version = Some(version.version_number.clone());
                file.remote_hash = Some(hash);
            }
        }
        Ok(())
    }

    /// Puts files another instance already has where a download would go. The
    /// downloader checks what's there, so a wrong one is only fetched after all.
    pub(super) fn reuse<'a>(&self, wanted: impl Iterator<Item = (Kept, &'a Path)>) -> Result<()> {
        let mut kept = BTreeMap::new();
        for instance in self.instances()? {
            // One unreadable instance only means its files are downloaded again.
            let Ok(lock) = self.lockfile(&instance.id) else {
                continue;
            };
            for (_, entry) in lock.everything() {
                if let Some(hash) = &entry.remote_hash {
                    kept.insert(Kept::Sha512(hash.clone()), entry.hash.clone());
                }
                if let Source::CurseForge { file, .. } = entry.source {
                    kept.insert(Kept::CurseForge(file), entry.hash.clone());
                }
            }
        }
        for (key, dest) in wanted {
            if let Some(hash) = kept.get(&key)
                && self.store.contains(hash)
            {
                self.store.place(hash, dest, Placement::Link)?;
            }
        }
        Ok(())
    }
}

/// How a file some instance already has can be told to be the one wanted.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Kept {
    Sha512(String),
    CurseForge(u64),
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn pack(dir: &Path, name: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
        let path = dir.join(name);
        let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        for (name, text) in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        path
    }

    #[test]
    fn a_pack_s_own_code_is_found_before_it_is_installed() {
        let dir = tempfile::tempdir().unwrap();
        let sha = "ab".repeat(64);
        let index = format!(
            r#"{{"name":"Mine","dependencies":{{"minecraft":"1.21.4","fabric-loader":"0.16.9"}},"files":[
                {{"path":"mods/store.jar","hashes":{{"sha512":"{sha}"}},"downloads":["https://cdn.modrinth.com/data/a/versions/b/store.jar"],"fileSize":1}},
                {{"path":"mods/github.jar","hashes":{{"sha512":"{sha}"}},"downloads":["https://github.com/a/b/releases/download/1/github.jar"],"fileSize":1}}
            ]}}"#
        );
        let path = pack(
            dir.path(),
            "Mine.mrpack",
            &[
                ("modrinth.index.json", &index),
                ("overrides/mods/custom.jar", "jar"),
                ("overrides/config/custom.toml", "a = 1"),
                ("client-overrides/run.bat", "echo"),
                ("server-overrides/mods/server.jar", "jar"),
            ],
        );
        let Contents { preview, code } = read_contents(&path).unwrap();
        assert_eq!((preview.name.as_str(), preview.linked), ("Mine", 2));
        assert_eq!(preview.minecraft, "1.21.4");
        let paths: Vec<&str> = code.iter().map(|(path, _)| path.as_str()).collect();
        assert_eq!(paths, ["mods/custom.jar", "run.bat", "mods/github.jar"]);
        assert_eq!(code[0].1, sha512_from(&b"jar"[..]).unwrap().0);
    }

    #[test]
    fn a_curseforge_zip_is_read_the_same_way() {
        let dir = tempfile::tempdir().unwrap();
        let manifest = r#"{"name":"Old","minecraft":{"version":"1.20.1","modLoaders":[{"id":"forge-47.2.0"}]},"files":[{"projectID":1,"fileID":2}],"overrides":"stuff"}"#;
        let path = pack(
            dir.path(),
            "old.zip",
            &[("manifest.json", manifest), ("stuff/mods/own.jar", "jar")],
        );
        let Contents { preview, code } = read_contents(&path).unwrap();
        assert_eq!(preview.loader.version.as_deref(), Some("47.2.0"));
        assert_eq!(code[0].0, "mods/own.jar");
        let escaping = pack(
            dir.path(),
            "bad.zip",
            &[("manifest.json", manifest), ("stuff/../../own.jar", "jar")],
        );
        assert!(read_contents(&escaping).is_err());
    }

    #[test]
    fn only_mods_and_packs_are_looked_up() {
        assert!(could_be_listed("mods/a.jar"));
        assert!(could_be_listed("resourcepacks/A.ZIP"));
        assert!(!could_be_listed("config/a.jar"));
        assert!(!could_be_listed("mods/readme.txt"));
    }

    #[test]
    fn files_another_instance_has_are_not_downloaded_again() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::new(dir.path().join("data"), crate::event::silent()).unwrap();
        let instance = core
            .register_instance("Pack", "1.21.4", Loader::default(), "x".into(), None)
            .unwrap();
        let folder = core.paths.game(&instance.id);
        fs::write(folder.join("mods/a.jar"), "the jar").unwrap();
        let mut lock = core.lockfile(&instance.id).unwrap();
        lock.reconcile(&folder, &core.store).unwrap();
        lock.mods[0].remote_hash = Some("known".into());
        lock.save(&core.paths.instance(&instance.id)).unwrap();

        let (have, need) = (dir.path().join("have"), dir.path().join("need"));
        core.reuse(
            [
                (Kept::Sha512("known".into()), have.as_path()),
                (Kept::CurseForge(7), need.as_path()),
            ]
            .into_iter(),
        )
        .unwrap();
        assert_eq!(fs::read_to_string(have).unwrap(), "the jar");
        assert!(!need.exists());
    }

    #[tokio::test]
    #[ignore = "talks to Modrinth"]
    async fn live_a_mod_carried_inside_a_pack_is_recognised() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::new(dir.path().join("data"), crate::event::silent()).unwrap();
        let versions = modrinth::versions_by_id(&core.net, &["GDELFL7Y".into()])
            .await
            .unwrap();
        let file = versions[0].primary_file().unwrap();
        let found = core
            .on_modrinth(&[file.hashes.sha512.clone(), "ab".repeat(64)])
            .await;
        assert_eq!(found.len(), 1);
        assert_eq!(found[&file.hashes.sha512].id, "GDELFL7Y");
    }
}
