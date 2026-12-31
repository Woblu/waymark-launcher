//! Tells which installed mod a crash came from. Loaders name mods by id, and a crash
//! report lists the code that was running, so both are matched against what each jar
//! holds. It only names a mod the evidence points at. When nothing does, it says so.

use std::collections::{BTreeMap, BTreeSet};

use crate::lock::Lockfile;
use crate::modinfo::{self, Contents};
use crate::store::Store;

struct Jar {
    hash: String,
    file: String,
    contents: Contents,
}

pub(crate) struct Jars(Vec<Jar>);

const REPORT: &str = "---- Minecraft Crash Report ----";
/// Where a crash report's own stack trace ends and its long appendix starts.
const APPENDIX: &str = "A detailed walkthrough of the error";
/// Lines a loader writes just before the trace of what stopped it.
const LAST_WORDS: [&str; 3] = [
    "Minecraft has crashed!",
    "Exception in thread \"main\"",
    "Could not execute entrypoint",
];
/// Words on a mixin line that mean it stopped something, not just warned.
const MIXIN_TROUBLE: [&str; 5] = [
    "failed",
    "Critical injection failure",
    "InvalidInjectionException",
    "MixinApplyError",
    "InvalidMixinException",
];

/// These mods and everything that can't start without them.
pub(crate) fn with_dependents(
    needs: &BTreeMap<String, Vec<String>>,
    mods: &[String],
) -> BTreeSet<String> {
    let mut off: BTreeSet<String> = mods.iter().cloned().collect();
    loop {
        let more: Vec<String> = needs
            .iter()
            .filter(|(hash, needs)| {
                !off.contains(*hash) && needs.iter().any(|needed| off.contains(needed))
            })
            .map(|(hash, _)| hash.clone())
            .collect();
        if more.is_empty() {
            return off;
        }
        off.extend(more);
    }
}

impl Jars {
    /// Reads every mod that's switched on, across all cores.
    pub fn read(lock: &Lockfile, store: &Store) -> Jars {
        let mods: Vec<_> = lock.mods.iter().filter(|entry| entry.enabled).collect();
        if mods.is_empty() {
            return Jars(Vec::new());
        }
        let threads = std::thread::available_parallelism().map_or(4, usize::from);
        let jars = std::thread::scope(|scope| {
            let readers: Vec<_> = mods
                .chunks(mods.len().div_ceil(threads))
                .map(|batch| {
                    scope.spawn(move || {
                        batch
                            .iter()
                            .map(|entry| Jar {
                                hash: entry.hash.clone(),
                                file: entry.file.to_ascii_lowercase(),
                                contents: modinfo::contents(&store.path_of(&entry.hash)),
                            })
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            readers
                .into_iter()
                .flat_map(|reader| reader.join().unwrap_or_default())
                .collect()
        });
        Jars(jars)
    }

    /// Whose id this is. A mod that only carries a copy counts when no one else does.
    fn owner(&self, id: &str) -> Option<usize> {
        let id = id.to_ascii_lowercase();
        self.0
            .iter()
            .position(|jar| jar.contents.ids.contains(&id))
            .or_else(|| {
                let mut carrying =
                    (0..self.0.len()).filter(|at| self.0[*at].contents.bundled.contains(&id));
                let first = carrying.next()?;
                carrying.next().is_none().then_some(first)
            })
    }

    /// Whose code this package is. One in several jars says nothing about which.
    fn coded_in(&self, package: &str) -> Option<usize> {
        let mut holding =
            (0..self.0.len()).filter(|at| self.0[*at].contents.packages.contains(package));
        let first = holding.next()?;
        holding.next().is_none().then_some(first)
    }

    /// What each mod can't start without, going by the jars themselves. Lockfiles only
    /// know this for mods installed one at a time from a store.
    pub fn needs(&self) -> BTreeMap<String, Vec<String>> {
        self.0
            .iter()
            .enumerate()
            .map(|(at, jar)| {
                let needs: BTreeSet<usize> = jar
                    .contents
                    .needs
                    .iter()
                    .filter_map(|id| self.owner(id))
                    .filter(|owner| *owner != at)
                    .collect();
                let hashes = needs.iter().map(|at| self.0[*at].hash.clone()).collect();
                (jar.hash.clone(), hashes)
            })
            .collect()
    }

    /// The same, along with what the lockfile knows from the stores.
    pub fn every_need(&self, lock: &Lockfile) -> BTreeMap<String, Vec<String>> {
        let mut needs = self.needs();
        for entry in lock.mods.iter().filter(|entry| entry.enabled) {
            let known = needs.entry(entry.hash.clone()).or_default();
            for needed in &entry.requires {
                if !known.contains(needed) {
                    known.push(needed.clone());
                }
            }
        }
        needs
    }

    /// The mods a crash points at, by hash, the likeliest first.
    pub fn blame(&self, text: &str) -> Vec<String> {
        let mut found: Vec<usize> = Vec::new();
        for id in named(text) {
            found.extend(self.owner(&id));
        }
        for file in named_files(text) {
            found.extend(self.0.iter().position(|jar| jar.file == file));
        }
        if found.is_empty() {
            found = self.running(text);
        }
        let mut seen = BTreeSet::new();
        found
            .into_iter()
            .filter(|at| seen.insert(*at))
            .map(|at| self.0[at].hash.clone())
            .collect()
    }

    /// The mod whose code was running when it broke, from the innermost cause outwards,
    /// then any mod whose code the error itself names, since two mods that can't work
    /// together often fail in one over something from the other. A library is at the
    /// bottom of many traces it did nothing wrong in, so one is only named when no other
    /// mod is there.
    fn running(&self, text: &str) -> Vec<usize> {
        let Some(trace) = final_trace(text) else {
            return Vec::new();
        };
        let needed: BTreeSet<String> = self.needs().into_values().flatten().collect();
        let mut library = None;
        for cause in causes(trace).iter().rev() {
            let mut found = Vec::new();
            for frame in &cause.frames {
                let Some(at) = self.in_frame(frame) else {
                    continue;
                };
                if !needed.contains(&self.0[at].hash) {
                    found.push(at);
                    break;
                }
                library.get_or_insert(at);
            }
            found.extend(
                cause
                    .message
                    .iter()
                    .flat_map(|line| self.in_message(line))
                    .filter(|at| !needed.contains(&self.0[*at].hash)),
            );
            if !found.is_empty() {
                return found;
            }
        }
        library.into_iter().collect()
    }

    /// The mods whose classes an error message mentions, written with dots or slashes.
    fn in_message(&self, line: &str) -> Vec<usize> {
        line.split(|c: char| !(c.is_alphanumeric() || matches!(c, '.' | '/' | '_' | '$')))
            .filter_map(|word| {
                let word = word.replace('/', ".");
                // The end is a class, or a class and something in it.
                let (class, _) = word.trim_matches('.').rsplit_once('.')?;
                self.coded_in(class)
                    .or_else(|| self.coded_in(class.rsplit_once('.')?.0))
            })
            .collect()
    }

    fn in_frame(&self, frame: &str) -> Option<usize> {
        // `TRANSFORMER/create@6.0.1/com.simibubi.create.Create.init`
        let mut parts = frame.rsplit('/');
        let method = parts.next()?;
        let module = parts.next().and_then(|name| name.split('@').next());
        let (class, method) = method.rsplit_once('.')?;
        // Code a mixin added belongs to the mod that added it, not to the class it's in.
        added_by(method)
            .and_then(|id| self.owner(id))
            .or_else(|| module.and_then(|id| self.owner(id)))
            .or_else(|| self.coded_in(class.rsplit_once('.')?.0))
    }
}

/// The mod id in a method a mixin added: `handler$zza000$sodium$onRender`. The part
/// before the id is made up by the mixin library, which tells these from ordinary names
/// with a dollar sign in them.
fn added_by(method: &str) -> Option<&str> {
    let mut pieces = method.split('$');
    pieces.find(|piece| {
        let hex = |text: &str| {
            text.len() >= 3
                && text
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        };
        let letters = piece.bytes().take_while(u8::is_ascii_lowercase).count();
        (letters >= 3 && hex(&piece[letters..])) || piece.strip_prefix("md").is_some_and(hex)
    })?;
    pieces.next()
}

/// Whether a line is a loader's advice about mods that load fine without it.
pub(crate) fn only_advice(line: &str) -> bool {
    line.contains("- Mod '") && (line.contains(" recommends ") || line.contains(" conflicts with "))
}

/// The part of the text with the trace of what finally stopped the game.
fn final_trace(text: &str) -> Option<&str> {
    if let Some((_, report)) = text.split_once(REPORT) {
        return Some(report.split(APPENDIX).next().unwrap_or(report));
    }
    let at = LAST_WORDS
        .iter()
        .filter_map(|words| text.rfind(words))
        .max()?;
    Some(&text[at..])
}

#[derive(Default)]
struct Cause<'a> {
    message: Vec<&'a str>,
    frames: Vec<&'a str>,
}

/// The first trace, split where each cause begins.
fn causes(trace: &str) -> Vec<Cause<'_>> {
    let mut out = Vec::new();
    let mut cause = Cause::default();
    for line in trace.lines().map(str::trim) {
        if let Some(frame) = line.strip_prefix("at ") {
            cause
                .frames
                .extend(frame.split_once('(').map(|(method, _)| method));
        } else if line.starts_with("Caused by:") {
            out.push(std::mem::take(&mut cause));
            cause.message.push(line);
        } else if cause.frames.is_empty() {
            cause.message.push(line);
        } else if line.is_empty() {
            break;
        }
    }
    out.push(cause);
    out
}

/// Ids are plain, which is also where one ends in a sentence.
fn leading_id(text: &str) -> Option<String> {
    let end = text
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        .unwrap_or(text.len());
    (end > 0).then(|| text[..end].to_string())
}

fn after<'a>(line: &'a str, mark: &str) -> Option<&'a str> {
    line.find(mark).map(|at| &line[at + mark.len()..])
}

/// The mod ids loaders and mixins name in lines about what went wrong.
fn named(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut take = |found: Option<&str>| out.extend(found.and_then(leading_id));
        if line.contains("entrypoint") {
            take(after(line, "provided by '"));
        }
        if line.contains("Mixin apply for mod ") && line.contains(" failed") {
            take(after(line, "Mixin apply for mod "));
        }
        if line.to_ascii_lowercase().contains("mixin")
            && MIXIN_TROUBLE.iter().any(|word| line.contains(word))
        {
            take(after(line, "from mod "));
        }
        if line.contains("Failed to create mod instance") {
            take(after(line, "ModID: "));
        }
        if line.contains("Requested by: '") {
            take(after(line, "Requested by: '"));
            take(after(line, "Mod ID: '"));
        }
        // Forge heads the part of its report about a broken mod with its id.
        if let Some(id) = line.trim().strip_prefix("-- MOD ") {
            take(Some(id));
        }
        if only_advice(line) {
            continue;
        }
        let incompatible = ["- Mod '", "- Replace mod '", "- Remove mod '"]
            .iter()
            .any(|start| line.contains(start));
        if incompatible || line.contains("Suspected Mod") {
            out.extend(in_brackets(line));
        }
    }
    out
}

/// Every `(id)` in a line like "Mod 'Iris' (iris) 1.8 requires version 2 of 'Sodium' (sodium)".
fn in_brackets(line: &str) -> Vec<String> {
    line.split('(')
        .skip(1)
        .filter_map(|rest| rest.split_once(')'))
        .map(|(inside, _)| inside)
        .filter(|inside| leading_id(inside).as_deref() == Some(*inside))
        .map(String::from)
        .collect()
}

/// Jars Forge names by file, which is all it has when a mod's own details are broken.
fn named_files(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| after(line, "Mod File: ").or_else(|| after(line, "Mod file: ")))
        .filter_map(|path| path.trim().rsplit(['/', '\\']).next())
        .map(str::to_ascii_lowercase)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jar(id: &str, needs: &[&str], packages: &[&str], bundled: &[&str]) -> Jar {
        let set = |names: &[&str]| names.iter().map(ToString::to_string).collect();
        Jar {
            hash: id.to_string(),
            file: format!("{id}-1.0.jar"),
            contents: Contents {
                ids: set(&[id]),
                bundled: set(bundled),
                needs: set(needs),
                packages: set(packages),
            },
        }
    }

    fn jars() -> Jars {
        Jars(vec![
            jar(
                "fabric-api",
                &[],
                &["net.fabricmc.fabric.impl.event"],
                &["fabric-events-v1"],
            ),
            jar(
                "sodium",
                &["fabric-api"],
                &["net.caffeinemc.sodium.render", "org.shaded.json"],
                &["shaded"],
            ),
            jar(
                "iris",
                &["sodium"],
                &["net.irisshaders.iris", "org.shaded.json"],
                &["shaded"],
            ),
            jar("create", &["fabric-api"], &["com.simibubi.create"], &[]),
        ])
    }

    #[test]
    fn the_mod_running_in_the_innermost_cause_is_named() {
        let report = "\
---- Minecraft Crash Report ----
Description: Rendering overlay

java.lang.RuntimeException: wrapped
\tat net.irisshaders.iris.Iris.run(Iris.java:9)
\tat net.minecraft.class_310.method_1(class_310.java:1)
Caused by: java.lang.NullPointerException: x
\tat java.base/java.util.Objects.requireNonNull(Objects.java:1)
\tat org.shaded.json.Parser.read(Parser.java:4)
\tat net.fabricmc.fabric.impl.event.ArrayBackedEvent.invoke(ArrayBackedEvent.java:2)
\tat com.simibubi.create.Create.tick(Create.java:7)
\t... 9 more


A detailed walkthrough of the error, its code path and all known details is as follows:
\tat net.caffeinemc.sodium.render.Chunk.draw(Chunk.java:1)
";
        assert_eq!(jars().blame(report), ["create"]);
    }

    #[test]
    fn a_library_is_only_named_when_nothing_else_is_there() {
        let report = "---- Minecraft Crash Report ----\nx: y\n\tat net.fabricmc.fabric.impl.event.Event.go(E.java:1)\n\tat net.minecraft.Main.main(Main.java:1)\n\n";
        assert_eq!(jars().blame(report), ["fabric-api"]);
    }

    #[test]
    fn code_a_mixin_added_to_the_game_leads_to_its_mod() {
        let report = "---- Minecraft Crash Report ----\nx: y\n\tat net.minecraft.class_1.handler$zza000$iris$onRender(class_1.java:1)\n\n";
        assert_eq!(jars().blame(report), ["iris"]);
    }

    #[test]
    fn two_mods_that_clash_are_both_named() {
        // Shortened from a real crash: Iris adds code to Sodium, and gets something from
        // Create it can't use.
        let report = "---- Minecraft Crash Report ----
// Surprise! Haha. Well, this is awkward.

Description: Render Frame

java.lang.ClassCastException: class com.simibubi.create.Pass cannot be cast to class com.mojang.Pass (com.simibubi.create.Pass and com.mojang.Pass are in unnamed module of loader 'knot' @3d121db3)
\tat knot//net.caffeinemc.sodium.render.Renderer.handler$emg000$iris$renderLayer(Renderer.java:1165)
\tat knot//net.caffeinemc.sodium.render.Renderer.renderLayer(Renderer.java)
\tat knot//net.minecraft.LevelRenderer.wrapOperation$cfk000$fabric-events-v1$wrap(LevelRenderer.java:5965)

";
        assert_eq!(jars().blame(report), ["iris", "create"]);
    }

    #[test]
    fn only_mixin_names_are_read_as_mod_ids() {
        assert_eq!(added_by("handler$zza000$iris$onRender"), Some("iris"));
        assert_eq!(
            added_by("mixinextras$bridge$wrapOperation$flm00f$iris$go$215"),
            Some("iris")
        );
        assert_eq!(added_by("md5f1a2b$iris$lambda$go$0"), Some("iris"));
        assert_eq!(added_by("lambda$create$0"), None);
        assert_eq!(added_by("access$iris$tick"), None);
        assert_eq!(added_by("tick"), None);
    }

    #[test]
    fn a_recommendation_blames_no_one() {
        let log = "[main/WARN]: Warnings were found!
 - Mod 'Iris' (iris) 1.8 recommends version 2 or later of create, which is missing!
\t - You should install version 2 or later of create for the optimal experience.
 - Mod 'Iris' (iris) 1.8 conflicts with version 3 of mod 'Create' (create), but it's there: 3!";
        assert!(jars().blame(log).is_empty());
    }

    #[test]
    fn neoforge_frames_carry_the_mod_s_id() {
        let report = "---- Minecraft Crash Report ----\nx: y\n\tat MC-BOOTSTRAP/cpw.mods.modlauncher/cpw.mods.Launcher.run(L.java:1)\n\tat TRANSFORMER/create@6.0.1/com.other.place.Thing.go(Thing.java:3)\n\n";
        assert_eq!(jars().blame(report), ["create"]);
    }

    #[test]
    fn loaders_name_mods_in_their_own_words() {
        for (line, expected) in [
            (
                "[main/ERROR]: \t - Mod 'Iris' (iris) 1.8.8+mc1.21.4 requires version 0.6.5 of mod 'Sodium' (sodium), but only the wrong version is present: 0.7!",
                vec!["iris", "sodium"],
            ),
            (
                "java.lang.RuntimeException: Could not execute entrypoint stage 'main' due to errors, provided by 'create' at 'com.simibubi.create.Create'!",
                vec!["create"],
            ),
            (
                "Mixin apply for mod sodium failed sodium.mixins.json:core.FooMixin",
                vec!["sodium"],
            ),
            (
                "InvalidInjectionException: Critical injection failure: @Inject on x in iris.mixins.json:MixinFoo from mod iris failed injection check",
                vec!["iris"],
            ),
            (
                "Mod ID: 'sodium', Requested by: 'iris', Expected range: '[0.6,)', Actual version: '0.5'",
                vec!["iris", "sodium"],
            ),
            ("-- MOD create --", vec!["create"]),
            ("Mod File: /C:/Games/mods/create-1.0.jar", vec!["create"]),
            (
                "Suspected Mods: Create (create), Version: 6",
                vec!["create"],
            ),
        ] {
            assert_eq!(jars().blame(line), expected, "{line}");
        }
    }

    #[test]
    fn an_ordinary_log_names_no_one() {
        let log = "\
[main/INFO]: Loading 4 mods: create, iris
[main/WARN]: @Mixin target net.x.Y was not found iris.mixins.json:Compat from mod iris
[Render thread/ERROR]: Could not reach the update server
java.net.ConnectException: refused
\tat com.simibubi.create.Updates.check(Updates.java:3)
[main/INFO]: Stopping!";
        assert!(jars().blame(log).is_empty());
    }

    #[test]
    fn a_copy_several_mods_carry_says_nothing_about_which() {
        let jars = jars();
        assert_eq!(jars.owner("shaded"), None);
        assert_eq!(jars.owner("fabric-events-v1"), Some(0));
        assert_eq!(jars.coded_in("org.shaded.json"), None);
    }

    #[test]
    fn needs_come_from_the_jars() {
        let needs = jars().needs();
        assert_eq!(needs["iris"], ["sodium"]);
        assert!(needs["fabric-api"].is_empty());
    }
}
