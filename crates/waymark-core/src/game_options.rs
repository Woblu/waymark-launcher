//! Editing options.txt from the launcher. The game rewrites the file when it
//! closes, so nothing changes while it's running. An option that's shared
//! between instances changes in the shared set too, or the next launch would put
//! the old value back.
//!
//! The names come from the game's own language files and the mods', so every
//! option reads the way it does in the game, in the player's language.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::Core;
use crate::error::{Error, Result};
use crate::instance::Instance;
use crate::sync::{Family, NEVER, OPTIONS, apply, family, parse, shared};

/// Lists the game keeps for itself. They have their own pages, or mean nothing here.
const HIDDEN: [&str; 4] = [
    "resourcePacks",
    "incompatibleResourcePacks",
    "lastServer",
    "tutorialStep",
];
/// A language file bigger than this isn't one.
const MOST: u64 = 16 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameOption {
    pub key: String,
    pub value: String,
    /// Whether a change reaches every instance that shares its settings.
    pub shared: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameOptions {
    pub options: Vec<GameOption>,
    /// Whether keys are stored as numbers, as they were before 1.13.
    pub legacy: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OptionNames {
    /// Translation keys and what they say, like `options.fov` and `FOV`.
    pub words: BTreeMap<String, String>,
    /// Every language the game has, as its code and its own name.
    pub languages: Vec<(String, String)>,
}

/// Checks that a change is one option on one line.
fn check(changes: &BTreeMap<String, String>) -> Result<()> {
    let fine = |(key, value): (&String, &String)| {
        !key.is_empty()
            && !NEVER.contains(&key.as_str())
            && !key.contains([':', '\n', '\r'])
            && !value.contains(['\n', '\r'])
    };
    if changes.iter().all(fine) {
        Ok(())
    } else {
        Err(Error::Other("That setting can't be changed here.".into()))
    }
}

/// `key=value` lines or a JSON object, whichever the game used at the time.
fn read_language(bytes: &[u8], json: bool) -> Vec<(String, String)> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    if json {
        return serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(bytes)
            .map(|map| {
                map.into_iter()
                    .filter_map(|(key, value)| Some((key, value.as_str()?.to_string())))
                    .collect()
            })
            .unwrap_or_default();
    }
    String::from_utf8_lossy(bytes)
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim().to_string(), value.to_string()))
        .collect()
}

/// Whether a path is the file for a language, and if so whether it's JSON.
/// Old releases wrote the country in capitals, like `en_US.lang`.
fn language_file(path: &str, code: &str) -> Option<bool> {
    let path = path.to_ascii_lowercase();
    let name = path
        .rsplit_once("lang/")
        .filter(|(before, _)| before.is_empty() || before.ends_with('/'))?
        .1;
    match name.strip_prefix(code)? {
        ".json" => Some(true),
        ".lang" => Some(false),
        _ => None,
    }
}

type Lines = Vec<(String, String)>;

/// Every line of each language's files inside a jar, in the order asked for.
fn languages_in_jar(jar: &Path, codes: &[&str]) -> Vec<Lines> {
    let mut lines = vec![Lines::new(); codes.len()];
    let Some(mut archive) = fs::File::open(jar)
        .ok()
        .and_then(|file| zip::ZipArchive::new(std::io::BufReader::new(file)).ok())
    else {
        return lines;
    };
    let found: Vec<(String, usize, bool)> = archive
        .file_names()
        .flatten()
        .filter(|name| name.contains("lang/"))
        .filter_map(|name| {
            let (at, json) = codes
                .iter()
                .enumerate()
                .find_map(|(at, code)| Some((at, language_file(&name, code)?)))?;
            Some((name.to_string(), at, json))
        })
        .collect();
    for (name, at, json) in found {
        let mut bytes = Vec::new();
        if let Ok(file) = archive.by_name(&name)
            && file.take(MOST).read_to_end(&mut bytes).is_ok()
        {
            lines[at].extend(read_language(&bytes, json));
        }
    }
    lines
}

/// The same for many jars, a few at a time: a big pack has hundreds.
fn languages_in_jars(jars: &[PathBuf], codes: &[&str]) -> Vec<Lines> {
    let mut lines = vec![Lines::new(); codes.len()];
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
    let each = jars.len().div_ceil(workers).max(1);
    std::thread::scope(|scope| {
        let jobs: Vec<_> = jars
            .chunks(each)
            .map(|some| {
                scope.spawn(move || {
                    some.iter()
                        .map(|jar| languages_in_jar(jar, codes))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        for found in jobs.into_iter().filter_map(|job| job.join().ok()).flatten() {
            for (all, some) in lines.iter_mut().zip(found) {
                all.extend(some);
            }
        }
    });
    lines
}

impl Core {
    /// What an instance's settings are now. A shared one shows its shared value,
    /// which is what the game gets when it next starts.
    pub fn game_options(&self, id: &str) -> Result<GameOptions> {
        let instance = self.instance(id)?;
        let family = family(&instance.minecraft);
        let text = match fs::read(self.paths.game(id).join(OPTIONS)) {
            Ok(bytes) => String::from_utf8(bytes).map_err(|_| {
                Error::Other("This version's settings file can't be read here.".into())
            })?,
            Err(_) => String::new(),
        };
        let settings = self.settings()?;
        let mut from_all = BTreeMap::new();
        let takes_part = self.takes_part(&instance, &settings);
        if takes_part && let Some(family) = family {
            from_all = self.shared_options(family, &settings)?.values;
            from_all.retain(|key, _| shared(key, &settings));
        }
        let mut options: Vec<GameOption> = Vec::new();
        for (key, value) in parse(&text) {
            if NEVER.contains(&key.as_str()) || HIDDEN.contains(&key.as_str()) {
                continue;
            }
            options.push(GameOption {
                value: from_all.remove(&key).unwrap_or(value),
                shared: takes_part && shared(&key, &settings),
                key,
            });
        }
        // Before the first launch there's no file, so the shared values stand in for it.
        if text.trim().is_empty() {
            options.extend(
                from_all
                    .into_iter()
                    .filter(|(key, _)| !HIDDEN.contains(&key.as_str()))
                    .map(|(key, value)| GameOption {
                        key,
                        value,
                        shared: true,
                    }),
            );
        }
        Ok(GameOptions {
            options,
            legacy: family != Some(Family::Modern),
        })
    }

    /// Changes some of an instance's settings, leaving the rest as they were.
    pub fn set_game_options(&self, id: &str, changes: &BTreeMap<String, String>) -> Result<()> {
        check(changes)?;
        let _claim = self.claim(id)?;
        let instance = self.instance(id)?;
        let settings = self.settings()?;
        let mut version = None;
        if self.takes_part(&instance, &settings)
            && let Some(family) = family(&instance.minecraft)
        {
            let mut set = self.shared_options(family, &settings)?;
            let ours: Vec<_> = changes
                .iter()
                .filter(|(key, _)| shared(key, &settings))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            version = set.version.clone();
            if !ours.is_empty() {
                set.values.extend(ours);
                self.write_shared(family, &set)?;
            }
        }
        let path = self.paths.game(id).join(OPTIONS);
        let before = match fs::read(&path) {
            Ok(bytes) => Some(String::from_utf8(bytes).map_err(|_| {
                Error::Other("This version's settings file can't be read here.".into())
            })?),
            Err(_) => None,
        };
        // A new file has to say which version its values are from, or the game
        // tries to upgrade them from the oldest format there is.
        if before.is_none() && version.is_none() {
            return Err(Error::Other(
                "Play this instance once first, so it has settings to change.".into(),
            ));
        }
        let after = apply(before.as_deref(), changes, version.as_deref());
        crate::atomic::write(&path, after.as_bytes())?;
        Ok(())
    }

    /// Changes shared settings without going through an instance. Each one that
    /// shares its settings gets them when it next starts.
    pub fn set_shared_options(
        &self,
        family: Family,
        changes: &BTreeMap<String, String>,
    ) -> Result<()> {
        check(changes)?;
        let settings = self.settings()?;
        let mut set = self.shared_options(family, &settings)?;
        set.values.extend(changes.clone());
        self.write_shared(family, &set)
    }

    /// The game's own names for its settings and keys, and its mods' names for
    /// theirs. English comes first, so whatever a language leaves out still has one.
    /// Without an instance, the last one played of that family is used.
    pub fn option_names(
        &self,
        id: Option<&str>,
        wanted: Option<Family>,
        language: &str,
    ) -> Result<OptionNames> {
        let instance = match id {
            Some(id) => Some(self.instance(id)?),
            None => self.instances()?.into_iter().find(|instance| {
                family(&instance.minecraft) == wanted
                    && self.paths.version_jar(&instance.minecraft).is_file()
            }),
        };
        let Some(instance) = instance else {
            return Ok(OptionNames::default());
        };
        let language = language.to_ascii_lowercase();
        let mut codes = vec!["en_us"];
        if language != "en_us" {
            codes.push(&language);
        }
        let keys: Vec<String> = match id {
            Some(id) => self.game_options(id)?.options,
            None => Vec::new(),
        }
        .into_iter()
        .filter_map(|option| Some(option.key.strip_prefix("key_")?.to_string()))
        .collect();
        let mut names = OptionNames::default();
        let mut jars = vec![self.paths.version_jar(&instance.minecraft)];
        jars.extend(self.mod_jars(&instance.id));
        let found = languages_in_jars(&jars, &codes);
        for (code, mut lines) in codes.into_iter().zip(found) {
            lines.extend(self.language_assets(&instance, code, &mut names.languages));
            let kept = lines.into_iter().filter(|(key, _)| {
                key.starts_with("options.")
                    || key.starts_with("soundCategory.")
                    || key.starts_with("key.")
                    || keys.contains(key)
            });
            names.words.extend(kept);
        }
        Ok(names)
    }

    fn mod_jars(&self, id: &str) -> Vec<PathBuf> {
        let Ok(entries) = fs::read_dir(self.paths.game(id).join("mods")) else {
            return Vec::new();
        };
        entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|kind| kind == "jar"))
            .collect()
    }

    /// Languages other than English come with the game's sounds, not in its jar.
    fn language_assets(
        &self,
        instance: &Instance,
        code: &str,
        languages: &mut Vec<(String, String)>,
    ) -> Vec<(String, String)> {
        let read = || -> Option<serde_json::Value> {
            let meta = fs::read(self.paths.version_json(&instance.minecraft)).ok()?;
            let meta: serde_json::Value = serde_json::from_slice(&meta).ok()?;
            let index = meta.get("assetIndex")?.get("id")?.as_str()?;
            crate::install::safe_relative(index).ok()?;
            let index = self
                .paths
                .assets()
                .join("indexes")
                .join(format!("{index}.json"));
            serde_json::from_slice(&fs::read(index).ok()?).ok()
        };
        let index = read();
        let Some(objects) = index
            .as_ref()
            .and_then(|index| index.get("objects")?.as_object())
        else {
            return Vec::new();
        };
        let object = |entry: &serde_json::Value| -> Option<Vec<u8>> {
            let hash = entry.get("hash")?.as_str()?;
            if hash.len() != 40 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            fs::read(
                self.paths
                    .assets()
                    .join("objects")
                    .join(&hash[..2])
                    .join(hash),
            )
            .ok()
        };
        if languages.is_empty() {
            *languages = objects
                .get("pack.mcmeta")
                .and_then(object)
                .and_then(|bytes| language_list(&bytes))
                .unwrap_or_default();
        }
        objects
            .iter()
            .filter_map(|(name, entry)| Some((language_file(name, code)?, entry)))
            .filter_map(|(json, entry)| Some(read_language(&object(entry)?, json)))
            .flatten()
            .collect()
    }
}

/// The languages the game lists in its own menu, by name.
fn language_list(bytes: &[u8]) -> Option<Vec<(String, String)>> {
    let pack: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let mut list: Vec<(String, String)> = pack
        .get("language")?
        .as_object()?
        .iter()
        .filter_map(|(code, about)| {
            let name = about.get("name")?.as_str()?;
            let region = about.get("region")?.as_str()?;
            Some((code.clone(), format!("{name} ({region})")))
        })
        .collect();
    list.sort_by(|a, b| a.1.cmp(&b.1));
    Some(list)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lock::Loader;
    use std::io::Write;

    fn core() -> (tempfile::TempDir, Core) {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::new(dir.path().join("data"), crate::event::silent()).unwrap();
        (dir, core)
    }

    fn instance(core: &Core, name: &str, minecraft: &str, options: Option<&str>) -> Instance {
        let instance = core
            .register_instance(name, minecraft, Loader::default(), minecraft.into(), None)
            .unwrap();
        if let Some(options) = options {
            fs::write(core.paths.game(&instance.id).join(OPTIONS), options).unwrap();
        }
        instance
    }

    fn change(key: &str, value: &str) -> BTreeMap<String, String> {
        BTreeMap::from([(key.to_string(), value.to_string())])
    }

    #[test]
    fn one_setting_changes_and_the_rest_stay() {
        let (_dir, core) = core();
        let a = instance(
            &core,
            "A",
            "1.21.4",
            Some("version:4189\nfov:0.0\nresourcePacks:[\"vanilla\"]\nmainHand:\"right\"\n"),
        );
        let shown = core.game_options(&a.id).unwrap();
        let keys: Vec<&str> = shown.options.iter().map(|o| o.key.as_str()).collect();
        assert_eq!(keys, ["fov", "mainHand"], "the lists stay out of it");
        assert!(!shown.legacy && !shown.options[0].shared);

        core.set_game_options(&a.id, &change("fov", "0.5")).unwrap();
        assert_eq!(
            fs::read_to_string(core.paths.game(&a.id).join(OPTIONS)).unwrap(),
            "version:4189\nfov:0.5\nresourcePacks:[\"vanilla\"]\nmainHand:\"right\"\n"
        );
    }

    #[test]
    fn a_change_can_only_be_one_line_and_never_the_version() {
        let (_dir, core) = core();
        let a = instance(&core, "A", "1.21.4", Some("version:4189\nfov:0.0\n"));
        for (key, value) in [
            ("version", "1"),
            ("fov", "0.5\nversion:1"),
            ("fov:1", "x"),
            ("", "x"),
        ] {
            assert!(
                core.set_game_options(&a.id, &change(key, value)).is_err(),
                "{key}"
            );
        }
        assert!(
            core.set_shared_options(Family::Modern, &change("version", "1"))
                .is_err()
        );
    }

    #[test]
    fn a_new_instance_needs_one_launch_unless_settings_are_shared() {
        let (_dir, core) = core();
        let a = instance(&core, "A", "1.21.4", None);
        assert!(core.game_options(&a.id).unwrap().options.is_empty());
        assert!(core.set_game_options(&a.id, &change("fov", "0.5")).is_err());

        let mut settings = core.settings().unwrap();
        settings.share_settings = true;
        core.save_settings(&settings).unwrap();
        instance(&core, "B", "1.21.4", Some("version:4189\nfov:0.0\n"));
        assert_eq!(core.game_options(&a.id).unwrap().options.len(), 1);
        core.set_game_options(&a.id, &change("fov", "0.5")).unwrap();
        let written = fs::read_to_string(core.paths.game(&a.id).join(OPTIONS)).unwrap();
        assert_eq!(written, "version:4189\nfov:0.5\n");
    }

    #[test]
    fn a_shared_setting_changes_for_everyone_and_survives_the_next_launch() {
        let (_dir, core) = core();
        let mut settings = core.settings().unwrap();
        settings.share_settings = true;
        settings.shared_choices.insert("gamma".into(), false);
        core.save_settings(&settings).unwrap();
        let text = "version:4189\nfov:0.0\ngamma:0.5\n";
        let a = instance(&core, "A", "1.21.4", Some(text));
        let b = instance(&core, "B", "1.20.1", Some(text));
        core.game_options(&a.id).unwrap();

        core.set_game_options(
            &a.id,
            &BTreeMap::from([("fov".into(), "1.0".into()), ("gamma".into(), "0.9".into())]),
        )
        .unwrap();
        core.share_settings_in(&a).unwrap();
        core.share_settings_in(&b).unwrap();
        let read = |i: &Instance| fs::read_to_string(core.paths.game(&i.id).join(OPTIONS)).unwrap();
        assert_eq!(read(&a), "version:4189\nfov:1.0\ngamma:0.9\n");
        assert_eq!(read(&b), "version:4189\nfov:1.0\ngamma:0.5\n");

        core.set_shared_options(Family::Modern, &change("fov", "0.25"))
            .unwrap();
        let shown = core.game_options(&b.id).unwrap();
        assert_eq!(shown.options[0].value, "0.25");
        assert!(shown.options[0].shared && !shown.options[1].shared);
    }

    #[test]
    fn a_running_or_busy_instance_is_left_alone() {
        let (_dir, core) = core();
        let a = instance(&core, "A", "1.21.4", Some("version:4189\nfov:0.0\n"));
        let _busy = core.claim(&a.id).unwrap();
        assert!(core.set_game_options(&a.id, &change("fov", "0.5")).is_err());
    }

    #[test]
    fn names_come_from_the_game_and_its_mods() {
        let (_dir, core) = core();
        let a = instance(
            &core,
            "A",
            "1.21.4",
            Some("version:4189\nkey_zoomer.zoom:key.keyboard.c\n"),
        );
        let jar = |path: &Path, files: &[(&str, &str)]| {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
            for (name, text) in files {
                zip.start_file(*name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                zip.write_all(text.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
        };
        jar(
            &core.paths.version_jar("1.21.4"),
            &[(
                "assets/minecraft/lang/en_us.json",
                r#"{"options.fov":"FOV","options.ao":"Smooth Lighting","block.minecraft.dirt":"Dirt"}"#,
            )],
        );
        jar(
            &core.paths.game(&a.id).join("mods/zoomer.jar"),
            &[
                (
                    "assets/zoomer/lang/en_us.json",
                    r#"{"zoomer.zoom":"Zoom","zoomer.other":"Other","n":[1]}"#,
                ),
                (
                    "assets/zoomer/lang/de_de.json",
                    r#"{"zoomer.zoom":"Zoomen"}"#,
                ),
            ],
        );
        let hash = "ab".repeat(20);
        let assets = core.paths.assets();
        fs::create_dir_all(assets.join("indexes")).unwrap();
        fs::create_dir_all(assets.join("objects/ab")).unwrap();
        fs::write(
            assets.join("indexes/19.json"),
            format!(r#"{{"objects":{{"minecraft/lang/de_de.json":{{"hash":"{hash}"}}}}}}"#),
        )
        .unwrap();
        fs::write(
            assets.join("objects/ab").join(&hash),
            r#"{"options.fov":"Sichtfeld"}"#,
        )
        .unwrap();
        fs::write(
            core.paths.version_json("1.21.4"),
            r#"{"assetIndex":{"id":"19"}}"#,
        )
        .unwrap();

        let names = core.option_names(Some(&a.id), None, "de_de").unwrap().words;
        assert_eq!(names["options.fov"], "Sichtfeld");
        assert_eq!(names["options.ao"], "Smooth Lighting", "English fills gaps");
        assert_eq!(names["zoomer.zoom"], "Zoomen");
        assert_eq!(names.len(), 3, "{names:?}");
    }

    #[test]
    fn language_files_are_told_apart_by_name() {
        assert_eq!(
            language_file("assets/minecraft/lang/en_US.lang", "en_us"),
            Some(false)
        );
        assert_eq!(
            language_file("minecraft/lang/de_de.json", "de_de"),
            Some(true)
        );
        assert_eq!(language_file("lang/en_US.lang", "en_us"), Some(false));
        for other in [
            "assets/x/lang/en_us.json.bak",
            "assets/x/slang/en_us.json",
            "en_us.json",
        ] {
            assert_eq!(language_file(other, "en_us"), None, "{other}");
        }
        assert_eq!(
            read_language(b"# note\nkey.attack=Attack/Destroy\n", false),
            [("key.attack".to_string(), "Attack/Destroy".to_string())]
        );
    }

    /// Against the real library, read only. Run with WAYMARK_NAMES set to a data folder.
    #[test]
    #[ignore]
    fn real_names() {
        let core = Core::new(
            std::env::var("WAYMARK_NAMES").unwrap(),
            crate::event::silent(),
        )
        .unwrap();
        for instance in core.instances().unwrap() {
            let start = std::time::Instant::now();
            let names = core
                .option_names(Some(&instance.id), None, "de_de")
                .unwrap();
            let options = core.game_options(&instance.id).unwrap().options;
            let unnamed: Vec<_> = options
                .iter()
                .filter_map(|o| o.key.strip_prefix("key_"))
                .filter(|key| !names.words.contains_key(*key))
                .collect();
            println!(
                "{}: {} words, {} languages, {:?}, unnamed {unnamed:?}",
                instance.name,
                names.words.len(),
                names.languages.len(),
                start.elapsed()
            );
        }
    }
}
