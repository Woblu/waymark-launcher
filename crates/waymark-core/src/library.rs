//! What the UI needs to draw, gathered in one call so opening the launcher
//! doesn't take a separate request for every instance.

use std::collections::HashSet;
use std::fs;

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::Core;
use crate::error::{Error, Result};
use crate::instance::{Instance, LaunchOptions};
use crate::lock::LoaderKind;

const OLD_SEARCH: &str = ".waymarks/bisect.json";

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryEntry {
    #[serde(flatten)]
    pub instance: Instance,
    pub mods: usize,
    pub waymarks: usize,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_waymark: Option<OffsetDateTime>,
    pub running: bool,
    /// The store project this instance's modpack came from, as `source:id`.
    pub pack_project: Option<String>,
    /// The shared instance it belongs to, and whether the player is its owner.
    pub sharing: Option<crate::packs::hosted::SharedLink>,
    /// Whether LegacyFix is on, only for the releases that run with or without it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub legacy_fixes: Option<bool>,
}

/// A field that's there, even as `null`, is a change. Plain serde reads `null` as
/// missing, which made clearing a value impossible.
fn present<'de, D, T>(deserializer: D) -> std::result::Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstancePatch {
    pub name: Option<String>,
    /// `null` goes back to the default memory.
    #[serde(default, deserialize_with = "present")]
    pub memory_mb: Option<Option<u32>>,
    /// `null` goes back to the recommended Java.
    #[serde(default, deserialize_with = "present")]
    pub java_path: Option<Option<String>>,
    pub jvm_args: Option<Vec<String>>,
    pub options: Option<LaunchOptions>,
    pub keeps_own_settings: Option<bool>,
    /// `null` unlinks the instance from its server.
    #[serde(default, deserialize_with = "present")]
    pub server: Option<Option<crate::instance::ServerLink>>,
}

impl Core {
    pub fn library(&self) -> Result<Vec<LibraryEntry>> {
        let mut entries = Vec::new();
        for instance in self.instances()? {
            // One damaged instance must not hide all the others.
            let mods = self.lockfile(&instance.id).map_or_else(
                |error| {
                    tracing::warn!(%error, instance = instance.id, "couldn't read its lockfile");
                    0
                },
                |lock| lock.mods.len(),
            );
            let trail = self.trail(&instance.id).list().unwrap_or_else(|error| {
                tracing::warn!(%error, instance = instance.id, "couldn't read its waymarks");
                Vec::new()
            });
            entries.push(LibraryEntry {
                mods,
                waymarks: trail.len(),
                last_waymark: trail.last().map(|w| w.at),
                running: self.game_running(&instance.id),
                pack_project: self.pack_project(&instance.id),
                sharing: self.shared_link(&instance.id),
                legacy_fixes: (instance.loader.kind == LoaderKind::Vanilla
                    && crate::old_versions::mojang_release(&instance.minecraft).is_some())
                .then(|| instance.version_id != instance.minecraft),
                instance,
            });
        }
        Ok(entries)
    }

    pub fn update_instance(&self, id: &str, patch: InstancePatch) -> Result<Instance> {
        let mut instance = self.instance(id)?;
        if let Some(name) = patch.name {
            instance.name = name;
        }
        if let Some(memory) = patch.memory_mb {
            instance.memory_mb = memory;
        }
        if let Some(java) = patch.java_path {
            instance.java_path = java;
        }
        if let Some(args) = patch.jvm_args {
            instance.jvm_args = args;
        }
        if let Some(options) = patch.options {
            instance.options = options;
        }
        if let Some(own) = patch.keeps_own_settings {
            instance.keeps_own_settings = own;
        }
        if let Some(server) = patch.server {
            instance.server = server;
        }
        self.save_instance(&instance)?;
        Ok(instance)
    }

    /// Crash searches used to switch the instance's own mods on and off between
    /// launches. One that was never finished is ended here, with every mod back as it was.
    pub(crate) fn end_old_searches(&self) {
        #[derive(Deserialize)]
        struct Saved {
            original: HashSet<String>,
        }
        for instance in self.instances().unwrap_or_default() {
            let path = self.paths.instance(&instance.id).join(OLD_SEARCH);
            let Ok(bytes) = fs::read(&path) else { continue };
            let ended = serde_json::from_slice::<Saved>(&bytes)
                .map_err(Error::from)
                .and_then(|saved| {
                    self.switch_mods(&instance.id, |entry| saved.original.contains(&entry.hash))
                });
            match ended {
                Ok(_) => {
                    let _ = fs::remove_file(path);
                }
                Err(error) => {
                    tracing::warn!(%error, instance = instance.id, "could not end an old crash search");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lock::{Loader, LoaderKind, LockedMod, Origin, Side, Source};
    use crate::waymarks::WaymarkKind;

    /// Settings saved as `null` go back to their defaults, and missing ones stay put.
    #[test]
    fn a_patch_can_clear_memory_java_and_the_server() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::new(dir.path(), crate::event::silent()).unwrap();
        let instance = core
            .register_instance("A", "1.21.4", Loader::default(), "x".into(), None)
            .unwrap();
        let set: InstancePatch = serde_json::from_str(
            r#"{"memoryMb": 8192, "javaPath": "C:/java/bin/javaw.exe", "server": {"project": "abc", "name": "S", "address": "s.example"}}"#,
        )
        .unwrap();
        let changed = core.update_instance(&instance.id, set).unwrap();
        assert_eq!(changed.memory_mb, Some(8192));
        assert!(changed.server.is_some());

        let untouched = core
            .update_instance(
                &instance.id,
                serde_json::from_str(r#"{"name": "B"}"#).unwrap(),
            )
            .unwrap();
        assert_eq!(untouched.memory_mb, Some(8192));
        assert!(untouched.java_path.is_some() && untouched.server.is_some());

        let cleared: InstancePatch =
            serde_json::from_str(r#"{"memoryMb": null, "javaPath": null, "server": null}"#)
                .unwrap();
        let back = core.update_instance(&instance.id, cleared).unwrap();
        assert_eq!(back.memory_mb, None);
        assert_eq!(back.java_path, None);
        assert_eq!(back.server, None);
    }

    #[test]
    fn a_damaged_instance_does_not_hide_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::new(dir.path(), crate::event::silent()).unwrap();
        for name in ["Good", "Bad"] {
            core.register_instance(name, "1.21.4", Loader::default(), "x".into(), None)
                .unwrap();
        }
        let bad = core.paths.instance("bad");
        assert!(bad.is_dir());
        let _ = std::fs::remove_file(bad.join("waymark.lock"));
        std::fs::create_dir_all(bad.join(".waymarks")).unwrap();
        std::fs::write(bad.join(".waymarks/trail.json"), b"{").unwrap();
        assert_eq!(core.library().unwrap().len(), 2);
    }

    fn locked(name: &str) -> LockedMod {
        LockedMod {
            name: name.into(),
            file: format!("{name}.jar"),
            hash: name.into(),
            size: 1,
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

    fn setup(names: &[&str]) -> (tempfile::TempDir, Core, String) {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::new(dir.path(), crate::event::silent()).unwrap();
        let instance = core
            .register_instance(
                "Test",
                "1.21.4",
                Loader {
                    kind: LoaderKind::Fabric,
                    version: None,
                },
                "x".into(),
                None,
            )
            .unwrap();
        let mods_dir = core.paths.game(&instance.id).join("mods");
        let mut lock = core.lockfile(&instance.id).unwrap();
        for name in names {
            fs::write(mods_dir.join(format!("{name}.jar")), name.as_bytes()).unwrap();
            lock.mods.push(locked(name));
        }
        lock.save(&core.paths.instance(&instance.id)).unwrap();
        (dir, core, instance.id)
    }

    fn enabled(core: &Core, id: &str) -> Vec<String> {
        core.lockfile(id)
            .unwrap()
            .mods
            .into_iter()
            .filter(|m| m.enabled)
            .map(|m| m.name)
            .collect()
    }

    #[test]
    fn an_unfinished_search_from_an_older_version_is_ended() {
        let (_dir, core, id) = setup(&["a", "b", "off"]);
        core.set_mod_enabled(&id, "off", false).unwrap();
        // Halfway through, with half of them off.
        core.set_mod_enabled(&id, "b", false).unwrap();
        let file = core.paths.instance(&id).join(OLD_SEARCH);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, br#"{"search":{"round":3},"original":["a","b"]}"#).unwrap();
        core.end_old_searches();
        assert_eq!(enabled(&core, &id), ["a", "b"]);
        assert!(!file.exists());
    }

    #[test]
    fn the_library_summarises_each_instance() {
        let (_dir, core, id) = setup(&["a", "b"]);
        core.trail(&id).mark("first", WaymarkKind::Manual).unwrap();
        let entries = core.library().unwrap();
        assert_eq!(entries[0].mods, 2);
        assert_eq!(entries[0].waymarks, 1);
        assert!(entries[0].last_waymark.is_some());
    }
}
