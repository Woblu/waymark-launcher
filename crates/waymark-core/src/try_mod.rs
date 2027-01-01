//! Trying a mod: an instance of its own with the mod, what the mod needs and a fresh
//! creative world, which the game opens straight into. Afterwards the player adds the
//! mod to a real instance, keeps this one, or throws it away.
//!
//! It's an ordinary instance with a note on it, so launching, logs and crash reports
//! work like they do anywhere else, and none of the player's instances are touched.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::Path;

use fastnbt::Value;
use flate2::Compression;
use flate2::write::GzEncoder;
use serde::{Deserialize, Serialize};

use crate::Core;
use crate::content::{ContentKind, ContentSource};
use crate::error::{Error, Result};
use crate::event::Task;
use crate::instance::{Instance, NewInstance};
use crate::lock::LoaderKind;
use crate::projects::{VersionFilter, VersionRow};
use crate::trash::Trashed;
use crate::waymarks::WaymarkSummary;

/// The folder of the world a mod is tried in.
pub const TRY_WORLD: &str = "Try";
const OPTIONS: &str = "options.txt";
/// Without this the game's welcome screen comes first and waits for a click.
const WELCOMED: &str = "onboardAccessibility:false\n";
/// The save format every version since 1.2 reads.
const ANVIL: i32 = 19133;
/// 1.12.2, the last version before worlds were written in a way of their own. Every
/// newer version knows how to bring a world of that age up to date.
const OLD_DATA: i32 = 1343;
const OLD_NAME: &str = "1.12.2";
/// The first with a data version in its worlds that newer ones go by.
const FIRST_UPGRADING: (u32, u32) = (1, 13);
/// 26.1 moved most of a world out of `level.dat`, and the game stops to ask before it
/// upgrades an older one. Worlds for these versions carry the version's own number.
const SPLIT_UP: i32 = 4772;
/// Where those versions keep what the land is made from.
const WORLD_SETTINGS: &str = "data/minecraft/world_gen_settings.dat";
const MORNING: i64 = 1000;
/// Far more than any real `version.json` in a jar.
const MOST_ABOUT: u64 = 1 << 20;

/// What an instance made for trying a mod is trying.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Trying {
    pub source: ContentSource,
    pub project: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// The instance the player was looking at, which the mod can go into afterwards.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance: Option<String>,
}

/// Loaders a mod can be tried on, the quickest to start first.
const LOADERS: [LoaderKind; 4] = [
    LoaderKind::Fabric,
    LoaderKind::NeoForge,
    LoaderKind::Forge,
    LoaderKind::Quilt,
];

impl Core {
    /// Makes the instance to try a mod in. It has the version and loader of the
    /// player's own instance if the mod has a version for that, and otherwise the
    /// newest that the mod does.
    pub async fn try_mod(&self, wanted: Trying) -> Result<Instance> {
        self.clear_tries()?;
        let task = Task::start(&self.events, format!("Getting {} ready", wanted.title));
        match self.make_try(wanted, &task).await {
            Ok(instance) => {
                task.finish();
                Ok(instance)
            }
            Err(error) => {
                task.fail(error.to_string());
                Err(error)
            }
        }
    }

    async fn make_try(&self, wanted: Trying, task: &Task) -> Result<Instance> {
        task.progress(0, 1, "Finding a version that fits");
        let own = wanted
            .instance
            .as_deref()
            .and_then(|id| self.instance(id).ok())
            .filter(|instance| instance.loader.kind != LoaderKind::Vanilla);
        let mut target = None;
        if let Some(own) = &own {
            let fit = self
                .project_fit(&own.id, wanted.source, &wanted.project, ContentKind::Mod)
                .await?;
            if fit.is_some() {
                target = Some(NewInstance {
                    name: wanted.title.clone(),
                    minecraft: own.minecraft.clone(),
                    loader: own.loader.kind,
                    loader_version: own.loader.version.clone(),
                });
            }
        }
        let target = match target {
            Some(target) => target,
            None => self.newest_for(&wanted).await?,
        };

        let mut instance = self.build_instance(&target, task).await?;
        let made = self
            .fill_try(&mut instance, wanted, own.as_ref(), task)
            .await;
        if let Err(error) = made {
            // Nothing in it is the player's yet.
            let _ = fs::remove_dir_all(self.paths.instance(&instance.id));
            return Err(error);
        }
        Ok(instance)
    }

    async fn fill_try(
        &self,
        instance: &mut Instance,
        wanted: Trying,
        own: Option<&Instance>,
        task: &Task,
    ) -> Result<()> {
        let (source, project) = (wanted.source, wanted.project.clone());
        let name = wanted.title.clone();
        instance.trying = Some(wanted);
        // It starts with the player's settings, and what's changed in it stays in it.
        instance.keeps_own_settings = true;
        if let Some(own) = own {
            instance.memory_mb = own.memory_mb;
            instance.options.width = own.options.width;
            instance.options.height = own.options.height;
            instance.options.fullscreen = own.options.fullscreen;
            if own.minecraft == instance.minecraft {
                instance.java_path = own.java_path.clone();
            }
            let options = self.paths.game(&own.id).join(OPTIONS);
            if options.is_file() {
                fs::copy(options, self.paths.game(&instance.id).join(OPTIONS))?;
            }
        }
        self.save_instance(instance)?;
        self.install_content(&instance.id, source, &project, ContentKind::Mod, None, None)
            .await?;
        // The game says in its jar what its worlds should look like.
        self.prepare_version(&instance.version_id, task).await?;
        self.add_fresh_world(instance, &name)
    }

    fn add_fresh_world(&self, instance: &Instance, name: &str) -> Result<()> {
        let options = self.paths.game(&instance.id).join(OPTIONS);
        if !options.exists() {
            fs::write(options, WELCOMED)?;
        }
        let format = data_version(&self.paths.version_jar(&instance.minecraft));
        let world = self.paths.game(&instance.id).join("saves").join(TRY_WORLD);
        fs::create_dir_all(&world)?;
        fs::write(
            world.join("level.dat"),
            fresh_world(name, &instance.minecraft, format)?,
        )?;
        if let Some(format) = format.filter(|format| *format >= SPLIT_UP) {
            let settings = world.join(WORLD_SETTINGS);
            fs::create_dir_all(settings.parent().unwrap_or(&world))?;
            fs::write(settings, world_settings(format)?)?;
        }
        Ok(())
    }

    /// The newest release a mod has a version for, with the loader that starts quickest.
    async fn newest_for(&self, wanted: &Trying) -> Result<NewInstance> {
        let rows = self
            .project_versions(wanted.source, &wanted.project, &VersionFilter::default())
            .await?
            .versions;
        let (_, known) = self.game_versions().await?;
        let releases: HashMap<&str, usize> = known
            .iter()
            .filter(|version| version.kind == "release")
            .enumerate()
            .map(|(at, version)| (version.id.as_str(), at))
            .collect();
        let (minecraft, loader) = newest(&rows, &releases).ok_or_else(|| {
            Error::NotFound(format!(
                "A version of {} that can be tried here",
                wanted.title
            ))
        })?;
        Ok(NewInstance {
            name: wanted.title.clone(),
            minecraft,
            loader,
            loader_version: None,
        })
    }

    /// Ends a try by adding the mod to one of the player's instances.
    pub async fn add_tried(&self, id: &str, to: &str) -> Result<Option<WaymarkSummary>> {
        let trying = self.tried(id)?;
        let mark = self
            .install_content(
                to,
                trying.source,
                &trying.project,
                ContentKind::Mod,
                None,
                None,
            )
            .await?;
        self.toss_try(id)?;
        Ok(mark)
    }

    /// Ends a try by keeping its instance, world and all.
    pub fn keep_try(&self, id: &str) -> Result<Instance> {
        self.tried(id)?;
        let mut instance = self.instance(id)?;
        instance.trying = None;
        self.save_instance(&instance)?;
        Ok(instance)
    }

    /// Ends a try by throwing it away. It waits in the trash like anything deleted does.
    pub fn toss_try(&self, id: &str) -> Result<Trashed> {
        self.tried(id)?;
        self.delete_instance(id)
    }

    fn tried(&self, id: &str) -> Result<Trying> {
        self.instance(id)?
            .trying
            .ok_or_else(|| Error::Other("This instance isn't a mod being tried.".into()))
    }

    /// Only one mod is tried at a time, so the last one goes when another starts.
    fn clear_tries(&self) -> Result<()> {
        for instance in self.instances()? {
            let Some(trying) = &instance.trying else {
                continue;
            };
            if self.in_use(&instance.id) {
                return Err(Error::Other(format!(
                    "Close the game first. You're still trying {}.",
                    trying.title
                )));
            }
            self.toss_try(&instance.id)?;
        }
        Ok(())
    }
}

/// `releases` says how far each release is from the newest one.
fn newest(rows: &[VersionRow], releases: &HashMap<&str, usize>) -> Option<(String, LoaderKind)> {
    let places = |row: &VersionRow| {
        let versions: Vec<(usize, String)> = row
            .game_versions
            .iter()
            .filter_map(|id| Some((*releases.get(id.as_str())?, id.clone())))
            .collect();
        let loaders: Vec<usize> = LOADERS
            .iter()
            .enumerate()
            .filter(|(_, kind)| {
                row.loaders
                    .iter()
                    .any(|loader| loader.eq_ignore_ascii_case(kind.slug()))
            })
            .map(|(at, _)| at)
            .collect();
        let steady = row.channel == "release";
        versions.into_iter().flat_map(move |(age, id)| {
            loaders
                .clone()
                .into_iter()
                .map(move |loader| (Reverse(steady), age, loader, id.clone()))
        })
    };
    rows.iter()
        .filter(|row| row.available)
        .flat_map(places)
        .min()
        .map(|(_, _, loader, id)| (id, LOADERS[loader]))
}

fn text(text: &str) -> Value {
    Value::String(text.to_string())
}

fn compound(fields: Vec<(&str, Value)>) -> Value {
    let fields = fields
        .into_iter()
        .map(|(key, value)| (key.to_string(), value));
    Value::Compound(fields.collect())
}

fn seed() -> Value {
    let mut seed = [0; 8];
    seed.copy_from_slice(&uuid::Uuid::new_v4().as_bytes()[..8]);
    Value::Long(i64::from_le_bytes(seed))
}

fn zipped(root: &Value) -> Result<Vec<u8>> {
    let bytes = fastnbt::to_bytes(root).map_err(|error| Error::Other(error.to_string()))?;
    let mut file = GzEncoder::new(Vec::new(), Compression::default());
    file.write_all(&bytes)?;
    Ok(file.finish()?)
}

/// A `level.dat` for a creative world nobody has been in yet. The game makes the land
/// when it opens it. `data_version` is the game's own, from its jar.
///
/// Up to 1.21.11 versions differ a lot in what they write here, but each can read a
/// world from before. So those get one the way 1.12.2 wrote it, or for older versions
/// one with nothing in it about its age, as they expect.
fn fresh_world(name: &str, minecraft: &str, data_version: Option<i32>) -> Result<Vec<u8>> {
    let dated = |id: i32, version: &str| {
        let version = compound(vec![
            ("Id", Value::Int(id)),
            ("Name", text(version)),
            ("Snapshot", Value::Byte(0)),
        ]);
        [("DataVersion", Value::Int(id)), ("Version", version)]
    };
    let now = time::OffsetDateTime::now_utc().unix_timestamp() * 1000;
    let mut data = vec![
        ("LevelName", text(name)),
        ("version", Value::Int(ANVIL)),
        ("initialized", Value::Byte(0)),
        ("LastPlayed", Value::Long(now)),
        ("GameType", Value::Int(1)),
        ("allowCommands", Value::Byte(1)),
        ("Time", Value::Long(0)),
    ];
    if let Some(own) = data_version.filter(|version| *version >= SPLIT_UP) {
        data.extend(dated(own, minecraft));
        let settings = compound(vec![
            ("difficulty", text("normal")),
            ("hardcore", Value::Byte(0)),
            ("locked", Value::Byte(0)),
        ]);
        data.push(("difficulty_settings", settings));
    } else {
        data.extend([
            ("RandomSeed", seed()),
            ("generatorName", text("default")),
            ("generatorVersion", Value::Int(1)),
            ("generatorOptions", text("")),
            ("MapFeatures", Value::Byte(1)),
            ("hardcore", Value::Byte(0)),
            ("Difficulty", Value::Byte(2)),
            ("DayTime", Value::Long(MORNING)),
        ]);
        if upgrades(minecraft) {
            data.extend(dated(OLD_DATA, OLD_NAME));
        }
    }
    zipped(&compound(vec![("Data", compound(data))]))
}

/// The usual three dimensions with a seed of their own, for versions that keep this
/// apart from `level.dat`. They don't fill it in when it's missing.
fn world_settings(data_version: i32) -> Result<Vec<u8>> {
    let dimension = |kind: &str, settings: &str, biomes: Value| {
        let generator = compound(vec![
            ("type", text("minecraft:noise")),
            ("settings", text(settings)),
            ("biome_source", biomes),
        ]);
        compound(vec![("type", text(kind)), ("generator", generator)])
    };
    let mixed = |preset: &str| {
        compound(vec![
            ("type", text("minecraft:multi_noise")),
            ("preset", text(preset)),
        ])
    };
    let dimensions = compound(vec![
        (
            "minecraft:overworld",
            dimension(
                "minecraft:overworld",
                "minecraft:overworld",
                mixed("minecraft:overworld"),
            ),
        ),
        (
            "minecraft:the_nether",
            dimension(
                "minecraft:the_nether",
                "minecraft:nether",
                mixed("minecraft:nether"),
            ),
        ),
        (
            "minecraft:the_end",
            dimension(
                "minecraft:the_end",
                "minecraft:end",
                compound(vec![("type", text("minecraft:the_end"))]),
            ),
        ),
    ]);
    let data = compound(vec![
        ("seed", seed()),
        ("generate_structures", Value::Byte(1)),
        ("bonus_chest", Value::Byte(0)),
        ("dimensions", dimensions),
    ]);
    zipped(&compound(vec![
        ("DataVersion", Value::Int(data_version)),
        ("data", data),
    ]))
}

/// What a version calls its worlds' format, which its jar says since 1.14.
fn data_version(jar: &Path) -> Option<i32> {
    #[derive(Deserialize)]
    struct About {
        world_version: i32,
    }
    let mut archive = zip::ZipArchive::new(fs::File::open(jar).ok()?).ok()?;
    let about = archive.by_name("version.json").ok()?;
    let about: About = serde_json::from_reader(about.take(MOST_ABOUT)).ok()?;
    Some(about.world_version)
}

fn upgrades(minecraft: &str) -> bool {
    let mut parts = minecraft.split('.').map(|part| part.parse::<u32>().ok());
    match (parts.next().flatten(), parts.next().flatten()) {
        (Some(major), Some(minor)) => (major, minor) >= FIRST_UPGRADING,
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Opens a fresh world in the real game, out of sight, and waits for the player to
    /// be in it. `WAYMARK_TRY` picks the versions and `WAYMARK_TRY_ROOT` a folder that
    /// keeps the downloads between runs. With `WAYMARK_TRY_SHUT_IN` the game runs in the
    /// sandbox, on whichever desktop the test itself is on. Java looks at the drive its
    /// temporary files are on, which takes rights nobody is here to give for C:, so the
    /// folder has to be on a drive of its own then, like one made with `subst`.
    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "downloads and starts Minecraft"]
    async fn live_the_game_opens_a_fresh_world() {
        use crate::auth::Session;
        use crate::hidden_game::HiddenGame;
        use crate::worlds::Join;
        use std::time::{Duration, Instant};

        let dir = tempfile::tempdir().unwrap();
        let root = std::env::var_os("WAYMARK_TRY_ROOT")
            .map_or(dir.path().to_path_buf(), std::path::PathBuf::from);
        let versions = std::env::var("WAYMARK_TRY").unwrap_or("1.21.4".into());
        let core = Core::new(&root, crate::event::silent()).unwrap();
        for minecraft in versions.split(',') {
            let instance = core
                .create_instance(NewInstance {
                    name: format!("Fresh {minecraft}"),
                    minecraft: minecraft.into(),
                    loader: LoaderKind::Vanilla,
                    loader_version: None,
                })
                .await
                .unwrap();
            let game = core.paths.game(&instance.id);
            let task = Task::start(&core.events, "Starting");
            core.prepare_version(&instance.version_id, &task)
                .await
                .unwrap();
            core.add_fresh_world(&instance, "Trying Things").unwrap();
            let join = Join::World {
                folder: TRY_WORLD.into(),
            };
            let launch = core
                .prepare_launch(&instance, &Session::development(), Some(&join), &task)
                .await
                .unwrap();
            let log = core.paths.instance(&instance.id).join("start.log");
            let began = Instant::now();
            let mut joined = false;
            let mut look = || {
                joined = fs::read(&log).is_ok_and(|text| {
                    String::from_utf8_lossy(&text).contains("logged in with entity id")
                });
                joined || began.elapsed() > Duration::from_secs(120)
            };
            if std::env::var_os("WAYMARK_TRY_SHUT_IN").is_some() {
                let temp = game.join("temp");
                fs::create_dir_all(&temp).unwrap();
                let mut launch = launch;
                launch
                    .args
                    .insert(0, format!("-Djava.io.tmpdir={}", temp.display()));
                let mut running = core
                    .start_shut_in(&instance, &launch, &Default::default(), None, Vec::new())
                    .await
                    .unwrap();
                for mut pipe in [running.stdout.take(), running.stderr.take()]
                    .into_iter()
                    .flatten()
                {
                    let mut log = fs::File::options()
                        .create(true)
                        .append(true)
                        .open(&log)
                        .unwrap();
                    std::thread::spawn(move || std::io::copy(&mut pipe, &mut log));
                }
                while !look() && running.try_wait().unwrap().is_none() {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                tokio::time::sleep(Duration::from_secs(3)).await;
                let _ = running.kill().await;
            } else {
                let running =
                    HiddenGame::start(&launch.java, &launch.args, &[], &game, &log).unwrap();
                while !look() && !running.exited() {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                tokio::time::sleep(Duration::from_secs(3)).await;
                running.stop();
            }
            println!("{minecraft}: joined {joined} in {:?}", began.elapsed());
            println!("{}", log.display());
            assert!(joined, "{minecraft} never opened the world");
        }
    }

    fn row(channel: &str, loaders: &[&str], versions: &[&str]) -> VersionRow {
        VersionRow {
            id: "x".into(),
            name: "x".into(),
            number: "1".into(),
            channel: channel.into(),
            published: String::new(),
            downloads: 0,
            loaders: loaders.iter().map(ToString::to_string).collect(),
            game_versions: versions.iter().map(ToString::to_string).collect(),
            file: "x.jar".into(),
            size: 1,
            available: true,
        }
    }

    #[test]
    fn the_newest_release_a_mod_has_is_tried_on_the_quickest_loader() {
        let releases = HashMap::from([("1.21.4", 0), ("1.21.1", 1), ("1.20.1", 2)]);
        let rows = [
            row("beta", &["fabric"], &["1.21.4"]),
            row("release", &["forge", "neoforge"], &["1.20.1", "1.21.1"]),
            row("release", &["fabric"], &["1.20.1", "24w40a"]),
        ];
        assert_eq!(
            newest(&rows, &releases),
            Some(("1.21.1".into(), LoaderKind::NeoForge))
        );
        // Betas are better than nothing.
        assert_eq!(
            newest(&rows[..1], &releases),
            Some(("1.21.4".into(), LoaderKind::Fabric))
        );
        // Nothing for a plugin, or for a file that may not be downloaded.
        let mut blocked = row("release", &["fabric"], &["1.21.4"]);
        blocked.available = false;
        let plugin = row("release", &["paper"], &["1.21.4"]);
        assert_eq!(newest(&[blocked, plugin], &releases), None);
    }

    #[test]
    fn a_fresh_world_is_creative_and_only_dated_for_versions_that_upgrade_it() {
        let read = |minecraft: &str, format: Option<i32>| {
            let bytes = fresh_world("Trying Sodium", minecraft, format).unwrap();
            let mut plain = Vec::new();
            flate2::read::GzDecoder::new(&bytes[..])
                .read_to_end(&mut plain)
                .unwrap();
            let Value::Compound(mut root) = fastnbt::from_bytes(&plain).unwrap() else {
                panic!("not a compound");
            };
            let Some(Value::Compound(data)) = root.remove("Data") else {
                panic!("no data");
            };
            data
        };
        let new = read("1.21.4", Some(4189));
        assert_eq!(new["LevelName"], Value::String("Trying Sodium".into()));
        assert_eq!(new["GameType"], Value::Int(1));
        assert_eq!(new["DataVersion"], Value::Int(OLD_DATA));
        let split = read("26.4.1", Some(5141));
        assert_eq!(split["DataVersion"], Value::Int(5141));
        assert_eq!(split["GameType"], Value::Int(1));
        assert!(split.contains_key("difficulty_settings"));
        assert!(!read("1.12.2", None).contains_key("DataVersion"));
        assert!(!read("1.7.10", None).contains_key("Version"));
    }

    fn trying(core: &Core, own: Option<&str>) -> Instance {
        let loader = crate::lock::Loader::default();
        let mut instance = core
            .register_instance("Sodium", "1.21.4", loader, "1.21.4".into(), None)
            .unwrap();
        instance.trying = Some(Trying {
            source: ContentSource::Modrinth,
            project: "AANobbMI".into(),
            title: "Sodium".into(),
            icon: None,
            instance: own.map(String::from),
        });
        core.save_instance(&instance).unwrap();
        instance
    }

    #[test]
    fn a_try_is_kept_or_tossed_and_nothing_else_can_be() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::new(dir.path(), crate::event::silent()).unwrap();
        let kept = trying(&core, None);
        assert_eq!(core.keep_try(&kept.id).unwrap().trying, None);
        // Now that it's the player's own, neither ending applies to it.
        assert!(core.toss_try(&kept.id).is_err());
        assert!(core.keep_try(&kept.id).is_err());

        let tossed = trying(&core, None);
        core.toss_try(&tossed.id).unwrap();
        assert_eq!(core.instances().unwrap().len(), 1);
        assert_eq!(core.trashed().unwrap().len(), 1);
    }

    #[test]
    fn starting_another_try_clears_the_last_unless_its_game_is_open() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::new(dir.path(), crate::event::silent()).unwrap();
        let first = trying(&core, None);
        let claim = core.claim(&first.id).unwrap();
        assert!(core.clear_tries().is_err());
        drop(claim);
        core.clear_tries().unwrap();
        assert!(core.instances().unwrap().is_empty());
    }
}
