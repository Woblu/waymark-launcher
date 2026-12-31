//! Builds an instance from a plain list of store files, which is all a share code
//! holds. It all downloads at once and lands in one go, like a modpack does.

use std::collections::BTreeMap;
use std::fs;

use super::recognise::Kept;
use super::{CurseFileRef, LOOKUP_BATCH, ManualFile, PackTree, TreeFile, pack_folder};
use crate::Core;
use crate::content::ContentKind;
use crate::curseforge;
use crate::error::{Error, Result};
use crate::event::Task;
use crate::install::safe_relative;
use crate::instance::Instance;
use crate::lock::{Loader, Source};
use crate::modrinth;
use crate::net::{Expected, Fetch};
use crate::store::Placement;

/// One file on a store.
pub(crate) struct Listed {
    pub kind: ContentKind,
    pub source: Source,
}

impl Core {
    /// Makes an instance from a list, and names what the stores don't have any more.
    pub(crate) async fn install_listed(
        &self,
        name: &str,
        minecraft: &str,
        loader: &Loader,
        items: &[Listed],
    ) -> Result<(Instance, Vec<String>)> {
        let task = Task::start(&self.events, format!("Installing {name}"));
        let made = async {
            task.progress(0, 1, "Reading the list");
            let mut files = BTreeMap::new();
            let mut gone = self.fetch_modrinth_list(items, &mut files, &task).await?;
            let manual = self
                .fetch_curseforge_list(items, &mut files, &mut gone, &task)
                .await?;
            let tree = PackTree {
                name: name.to_string(),
                minecraft: minecraft.to_string(),
                loader: loader.clone(),
                files: files.into_values().collect(),
                manual,
            };
            let made = self.install_tree(tree, None, None, &task).await?;
            Ok((made.instance, gone))
        }
        .await;
        match made {
            Ok(made) => {
                task.finish();
                Ok(made)
            }
            Err(error) => {
                let error: Error = error;
                task.fail(error.to_string());
                Err(error)
            }
        }
    }

    async fn fetch_modrinth_list(
        &self,
        items: &[Listed],
        files: &mut BTreeMap<String, TreeFile>,
        task: &Task,
    ) -> Result<Vec<String>> {
        let wanted: Vec<(ContentKind, &String, &String)> = items
            .iter()
            .filter_map(|item| match &item.source {
                Source::Modrinth { project, version } => Some((item.kind, project, version)),
                _ => None,
            })
            .collect();
        let ids: Vec<String> = wanted.iter().map(|(_, _, id)| (*id).clone()).collect();
        let mut versions = BTreeMap::new();
        for chunk in ids.chunks(LOOKUP_BATCH) {
            let found = modrinth::versions_by_id(&self.net, chunk).await?;
            versions.extend(
                found
                    .into_iter()
                    .map(|version| (version.id.clone(), version)),
            );
        }

        let staged = self.staging_dir();
        let mut fetches = Vec::new();
        let mut ready = Vec::new();
        let mut gone = Vec::new();
        for (kind, project, id) in wanted {
            let found = versions
                .get(id)
                .filter(|version| version.project_id == *project)
                .and_then(|version| Some((version, version.primary_file()?)));
            let Some((version, file)) = found else {
                gone.push(project.clone());
                continue;
            };
            safe_relative(&file.filename)?;
            let dest = staged.join(&version.id);
            fetches.push(Fetch {
                url: file.url.clone(),
                dest: dest.clone(),
                hash: Expected::Sha512(file.hashes.sha512.clone()),
                size: Some(file.size),
            });
            ready.push((kind, version, file, dest));
        }
        self.reuse(
            ready.iter().map(|(_, _, file, dest)| {
                (Kept::Sha512(file.hashes.sha512.clone()), dest.as_path())
            }),
        )?;
        self.net
            .fetch_all(fetches, |done, total| {
                task.progress(done, total, "Downloading pack files")
            })
            .await?;
        for (kind, version, file, dest) in ready {
            let stored = self.store.add(&dest, Placement::Link)?;
            let path = format!("{}/{}", pack_folder(kind), file.filename);
            files.insert(
                path.clone(),
                TreeFile {
                    path,
                    size: stored.size,
                    hash: stored.hash,
                    source: Source::Modrinth {
                        project: version.project_id.clone(),
                        version: version.id.clone(),
                    },
                    remote_hash: Some(file.hashes.sha512.clone()),
                    name: None,
                    version: Some(version.version_number.clone()),
                    icon: None,
                },
            );
        }
        let _ = fs::remove_dir_all(&staged);
        // The project is often still there, and its name says more than its id.
        if !gone.is_empty()
            && let Ok(projects) = modrinth::projects(&self.net, &gone).await
        {
            for id in &mut gone {
                if let Some(project) = projects.iter().find(|project| project.id == *id) {
                    id.clone_from(&project.title);
                }
            }
        }
        Ok(gone)
    }

    async fn fetch_curseforge_list(
        &self,
        items: &[Listed],
        files: &mut BTreeMap<String, TreeFile>,
        gone: &mut Vec<String>,
        task: &Task,
    ) -> Result<Vec<ManualFile>> {
        let wanted: Vec<CurseFileRef> = items
            .iter()
            .filter_map(|item| match item.source {
                Source::CurseForge { project, file } => Some(CurseFileRef {
                    project_id: project,
                    file_id: file,
                    required: true,
                }),
                _ => None,
            })
            .collect();
        if wanted.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<u64> = wanted.iter().map(|file| file.file_id).collect();
        let remote = curseforge::files_by_id(&self.net, &ids).await?;
        gone.extend(
            wanted
                .iter()
                .filter(|file| !remote.iter().any(|found| found.id == file.file_id))
                .map(|file| file.project_id.to_string()),
        );
        let (found, manual) = self.fetch_curse_files(remote, task).await?;
        files.extend(found);
        Ok(manual)
    }
}
