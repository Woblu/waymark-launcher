//! Reads what the game left behind and says what went wrong in plain language.
//! These rules run locally, so diagnosis works offline and shares nothing.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::Serialize;

use crate::Core;
use crate::blame::{Jars, only_advice, with_dependents};
use crate::error::{Error, Result};
use crate::lock::{LockedMod, Lockfile};
use crate::waymarks::WaymarkKind;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Fix {
    UseJava {
        major: u32,
    },
    RaiseMemory,
    UpdateDrivers,
    InstallMod {
        id: String,
    },
    RemoveDuplicate {
        id: String,
    },
    /// Nothing one button can do. What helps is in the report's mods.
    LookAtMods,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub title: String,
    pub detail: String,
    pub suspects: Vec<String>,
    pub fix: Fix,
}

/// A mod the crash points at, with what can be done about it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CrashMod {
    pub hash: String,
    pub name: String,
    pub icon: Option<String>,
    pub version: Option<String>,
    /// The version it was on before, if that's still around to go back to.
    pub previous: Option<String>,
}

impl CrashMod {
    pub(crate) fn new(entry: &LockedMod, previous: Option<String>) -> Self {
        CrashMod {
            hash: entry.hash.clone(),
            name: entry.name.clone(),
            icon: entry.icon.clone(),
            version: entry.version.clone(),
            previous,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CrashReport {
    pub findings: Vec<Finding>,
    /// The likeliest first.
    pub mods: Vec<CrashMod>,
    /// Whether starting the game again with different mods could find the cause, which
    /// only works for a crash that happens on the way in.
    pub can_search: bool,
    pub report_file: Option<String>,
}

/// More than a few is a list of everything that was loaded, not of suspects.
const MOST_MODS: usize = 4;

/// Lines a game only reaches once its mods have loaded.
const LOADED: [&str; 3] = [
    "Sound engine started",
    "OpenAL initialized",
    "Forge Mod Loader has successfully loaded",
];

pub(crate) fn got_through_loading(text: &str) -> bool {
    LOADED.iter().any(|line| text.contains(line))
}

impl Core {
    /// Looks at the newest crash report and the latest log, and matches them with what's
    /// installed.
    pub(crate) fn explain_crash(&self, id: &str, since: SystemTime) -> CrashReport {
        let (text, report) = left_behind(&self.paths.game(id), since);
        let mut findings = recognize(&text);
        let driver = is_driver(&findings);
        let lock = self.lockfile(id).ok();
        let mods = match &lock {
            Some(lock) if !driver => self.crash_mods(id, lock, &text),
            _ => Vec::new(),
        };
        if findings.is_empty() && mods.is_empty() {
            findings.push(unclear());
        }
        let any_on = lock.is_some_and(|lock| lock.mods.iter().any(|entry| entry.enabled));
        CrashReport {
            findings,
            mods,
            can_search: cfg!(windows) && any_on && !driver && !got_through_loading(&text),
            report_file: report.map(|p| p.to_string_lossy().into_owned()),
        }
    }

    fn crash_mods(&self, id: &str, lock: &Lockfile, text: &str) -> Vec<CrashMod> {
        Jars::read(lock, &self.store)
            .blame(text)
            .iter()
            .take(MOST_MODS)
            .filter_map(|hash| self.crash_mod(id, lock, hash))
            .collect()
    }

    /// Switches off a mod a crash points at, and the mods that can't start without it.
    /// Gives those others, so they can come back on with it.
    pub fn turn_off_crashing(&self, id: &str, hash: &str) -> Result<Vec<CrashMod>> {
        let lock = self.lockfile(id)?;
        let entry = lock
            .find(hash)
            .ok_or_else(|| Error::NotFound("that mod".into()))?;
        let needs = Jars::read(&lock, &self.store).every_need(&lock);
        let off = with_dependents(&needs, &[hash.to_string()]);
        let others = lock
            .mods
            .iter()
            .filter(|other| other.enabled && other.hash != hash && off.contains(&other.hash))
            .map(|other| CrashMod::new(other, None))
            .collect();
        self.switch_mods(id, |entry| entry.enabled && !off.contains(&entry.hash))?;
        self.trail(id).mark(
            &format!("Turned off {}, which crashed", entry.name),
            WaymarkKind::Update,
        )?;
        Ok(others)
    }

    pub(crate) fn crash_mod(&self, id: &str, lock: &Lockfile, hash: &str) -> Option<CrashMod> {
        let entry = lock.find(hash)?;
        // Not finding an earlier version only means one button less.
        let previous = self.version_before(id, hash).ok().flatten();
        let previous = previous.map(|old| old.version.unwrap_or(old.file));
        Some(CrashMod::new(entry, previous))
    }
}

/// Everything a hidden start wrote, with `output` standing in for a log it never got to.
#[cfg(windows)]
pub(crate) fn written(game_dir: &Path, since: SystemTime, output: &str) -> String {
    let (text, _) = left_behind(game_dir, since);
    if text.trim().is_empty() {
        return output.to_string();
    }
    text
}

/// What broke the game, in a few words, or nothing if the text doesn't say.
#[cfg(any(windows, test))]
pub(crate) fn headline(text: &str) -> Option<String> {
    if let Some(finding) = recognize(text).into_iter().next() {
        return Some(finding.title);
    }
    let (_, report) = text.split_once("---- Minecraft Crash Report ----")?;
    let line = report
        .lines()
        .skip_while(|line| !line.starts_with("Description:"))
        .skip(1)
        .find(|line| !line.trim().is_empty())?;
    Some(line.trim().to_string())
}

/// Whether it was the graphics driver, which no change to an instance's files brings on.
#[cfg(windows)]
pub(crate) fn blames_driver(text: &str) -> bool {
    is_driver(&recognize(text))
}

fn is_driver(findings: &[Finding]) -> bool {
    findings
        .iter()
        .any(|finding| finding.fix == Fix::UpdateDrivers)
}

/// The crash report and log a session wrote. A game that dies early never starts a
/// log, and then the one there is from an older session and says nothing about this one.
fn left_behind(game_dir: &Path, since: SystemTime) -> (String, Option<PathBuf>) {
    // Mods write whatever they like to the log, so it isn't always valid text.
    let read =
        |path: &Path| fs::read(path).map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
    let report = newest_report(&game_dir.join("crash-reports"), since);
    let mut text = report
        .as_ref()
        .and_then(|path| read(path).ok())
        .unwrap_or_default();
    let log = game_dir.join("logs/latest.log");
    let fresh = fs::metadata(&log)
        .and_then(|meta| meta.modified())
        .is_ok_and(|modified| modified >= since);
    if fresh && let Ok(log) = read(&log) {
        text.push('\n');
        text.push_str(&log);
    }
    (text, report)
}

fn newest_report(dir: &Path, since: SystemTime) -> Option<PathBuf> {
    fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok())
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .filter(|(modified, _)| *modified >= since)
        .max_by_key(|(modified, _)| *modified)
        .map(|(_, path)| path)
}

fn recognize(text: &str) -> Vec<Finding> {
    let mut findings = Vec::new();
    wrong_java(text, &mut findings);
    out_of_memory(text, &mut findings);
    missing_mods(text, &mut findings);
    duplicate_mods(text, &mut findings);
    mixin_failure(text, &mut findings);
    graphics_driver(text, &mut findings);
    suspected_mods(text, &mut findings);
    findings
}

pub fn analyze(text: &str) -> Vec<Finding> {
    let mut findings = recognize(text);
    if findings.is_empty() {
        findings.push(unclear());
    }
    findings
}

fn unclear() -> Finding {
    Finding {
        title: "The cause isn't clear from the logs".into(),
        detail: "Nothing the game wrote down points at one mod.".into(),
        suspects: Vec::new(),
        fix: Fix::LookAtMods,
    }
}

fn wrong_java(text: &str, out: &mut Vec<Finding>) {
    const MARKER: &str = "class file version ";
    if !text.contains("UnsupportedClassVersionError") {
        return;
    }
    let needed = text
        .split(MARKER)
        .skip(1)
        .filter_map(|rest| rest.split('.').next()?.trim().parse::<u32>().ok())
        .max();
    if let Some(class_version) = needed {
        let major = class_version.saturating_sub(44);
        out.push(Finding {
            title: format!("This needs Java {major}"),
            detail: format!(
                "A mod was built for Java {major}, which is newer than the Java this instance uses."
            ),
            suspects: Vec::new(),
            fix: Fix::UseJava { major },
        });
    }
}

fn out_of_memory(text: &str, out: &mut Vec<Finding>) {
    if text.contains("java.lang.OutOfMemoryError") {
        out.push(Finding {
            title: "Minecraft ran out of memory".into(),
            detail: "This instance needs more RAM than it has been given.".into(),
            suspects: Vec::new(),
            fix: Fix::RaiseMemory,
        });
    }
}

fn missing_mods(text: &str, out: &mut Vec<Finding>) {
    let mut missing = Vec::new();
    for line in text.lines() {
        // Fabric names the dependency last, in either of these forms:
        //   "- Mod 'Iris' (iris) 1.8 requires any 0.6.x version of sodium, which is missing!"
        //   "- Mod 'Iris' (iris) 1.8 requires version 2 of 'Sodium' (sodium), which is missing!"
        if let Some(id) = missing_fabric_dependency(line) {
            missing.push(id);
        }
        // NeoForge and Forge: "Mod ID: 'sodium', Requested by: 'iris', Expected range: ..."
        if line.contains("Requested by:")
            && let Some(id) = between(line, "Mod ID: '", "'")
        {
            missing.push(id.to_string());
        }
    }
    missing.sort();
    missing.dedup();
    for id in missing {
        out.push(Finding {
            title: format!("Missing mod: {id}"),
            detail: format!("Another mod needs {id}, but it isn't installed."),
            suspects: vec![id.clone()],
            fix: Fix::InstallMod { id },
        });
    }
}

fn missing_fabric_dependency(line: &str) -> Option<String> {
    if only_advice(line) {
        return None;
    }
    let end = line.find(", which is missing")?;
    let needed = line[..end].rsplit(" of ").next()?.trim();
    let id = match (needed.rfind('('), needed.rfind(')')) {
        (Some(open), Some(close)) if open < close => &needed[open + 1..close],
        _ => needed.trim_matches('\''),
    };
    (!id.is_empty()).then(|| id.to_string())
}

fn between<'a>(text: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let from = text.find(start)? + start.len();
    let to = text[from..].find(end)? + from;
    Some(&text[from..to])
}

fn duplicate_mods(text: &str, out: &mut Vec<Finding>) {
    if !(text.contains("Found duplicate mods")
        || text.contains("Duplicate mods found")
        || text.contains("Multiple versions of"))
    {
        return;
    }
    let id = text
        .lines()
        .find_map(|l| between(l, "Mod ID: '", "'").map(String::from))
        .unwrap_or_default();
    out.push(Finding {
        title: "The same mod is installed twice".into(),
        detail: "Two files provide the same mod, so the game refuses to start.".into(),
        suspects: if id.is_empty() {
            Vec::new()
        } else {
            vec![id.clone()]
        },
        fix: Fix::RemoveDuplicate { id },
    });
}

fn mixin_failure(text: &str, out: &mut Vec<Finding>) {
    let mut suspects: Vec<String> = text
        .lines()
        .filter_map(|l| between(l, "Mixin apply for mod ", " failed").map(String::from))
        .collect();
    suspects.sort();
    suspects.dedup();
    if suspects.is_empty()
        && !text.contains("MixinApplyError")
        && !text.contains("InvalidInjectionException")
    {
        return;
    }
    let who = if suspects.is_empty() {
        "A mod".to_string()
    } else {
        suspects.join(", ")
    };
    out.push(Finding {
        title: format!("{who} failed to load"),
        detail: "It changes game code that another mod or this game version doesn't match, which usually means it needs an update.".into(),
        suspects,
        fix: Fix::LookAtMods,
    });
}

fn graphics_driver(text: &str, out: &mut Vec<Finding>) {
    const DRIVERS: [(&str, &str); 6] = [
        ("ig9icd64", "Intel"),
        ("ig75icd64", "Intel"),
        ("ig7icd64", "Intel"),
        ("nvoglv64", "NVIDIA"),
        ("atio6axx", "AMD"),
        ("amdvlk64", "AMD"),
    ];
    let crashed_natively = text.contains("EXCEPTION_ACCESS_VIOLATION") || text.contains("SIGSEGV");
    let vendor = DRIVERS
        .iter()
        .find(|(file, _)| crashed_natively && text.contains(file))
        .map(|(_, v)| *v);
    if let Some(vendor) = vendor {
        out.push(Finding {
            title: format!("The {vendor} graphics driver crashed"),
            detail: "The crash happened inside the driver, so updating it is the most likely fix."
                .into(),
            suspects: Vec::new(),
            fix: Fix::UpdateDrivers,
        });
    } else if text.contains("Pixel format not accelerated") || text.contains("GLFW error 65542") {
        out.push(Finding {
            title: "Your graphics driver doesn't support OpenGL here".into(),
            detail: "Minecraft couldn't create a window, which usually means a driver is missing or out of date.".into(),
            suspects: Vec::new(),
            fix: Fix::UpdateDrivers,
        });
    }
}

/// Fabric and Forge both name likely mods in the crash report.
fn suspected_mods(text: &str, out: &mut Vec<Finding>) {
    let mut suspects: Vec<String> = text
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            let rest = line
                .strip_prefix("Suspected Mod:")
                .or_else(|| line.strip_prefix("Suspected Mods:"))?
                .trim();
            let name = rest.split([',', '(']).next()?.trim();
            (!name.is_empty() && name != "NONE").then(|| name.to_string())
        })
        .collect();
    suspects.sort();
    suspects.dedup();
    if suspects.is_empty() || !out.is_empty() {
        return;
    }
    out.push(Finding {
        title: format!("{} looks responsible", suspects.join(", ")),
        detail: "The crash report points at this code.".into(),
        suspects,
        fix: Fix::LookAtMods,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_this_session_s_logs_are_read() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("logs/latest.log");
        fs::create_dir_all(log.parent().unwrap()).unwrap();
        fs::write(&log, b"\xff\xfe java.lang.OutOfMemoryError").unwrap();
        let minute = std::time::Duration::from_secs(60);
        let (text, _) = left_behind(dir.path(), SystemTime::now() - minute);
        assert_eq!(headline(&text).unwrap(), "Minecraft ran out of memory");
        let (text, _) = left_behind(dir.path(), SystemTime::now() + minute);
        assert_eq!(text, "", "that log is an old one");
    }

    #[test]
    fn a_headline_is_what_the_report_says_went_wrong() {
        let report = "---- Minecraft Crash Report ----\n// Oops.\n\nTime: now\nDescription: Initializing game\n\njava.lang.IllegalStateException: no such block\n\tat a.B.c(B.java:1)\n";
        assert_eq!(
            headline(report).unwrap(),
            "java.lang.IllegalStateException: no such block"
        );
        assert_eq!(headline("[main/INFO]: Stopping!"), None);
    }

    /// An instance with one mod, which updated from 1.0 to 2.0, and a log saying `log`.
    fn crashed(log: &str) -> (tempfile::TempDir, CrashReport) {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::new(dir.path(), crate::event::silent()).unwrap();
        let mods = core.paths.game("pack").join("mods");
        fs::create_dir_all(&mods).unwrap();
        let mut lock = Lockfile::new("1.21.4", crate::lock::Loader::default());
        lock.save(&core.paths.instance("pack")).unwrap();
        for version in ["1.0", "2.0"] {
            for old in fs::read_dir(&mods).unwrap() {
                fs::remove_file(old.unwrap().path()).unwrap();
            }
            fs::write(mods.join(format!("tidy-{version}.jar")), version).unwrap();
            lock.reconcile(&core.paths.game("pack"), &core.store)
                .unwrap();
            lock.mods[0].name = "Tidy".into();
            lock.mods[0].version = Some(version.into());
            lock.save(&core.paths.instance("pack")).unwrap();
            core.trail("pack")
                .mark(version, crate::waymarks::WaymarkKind::Update)
                .unwrap();
        }
        let since = SystemTime::now() - std::time::Duration::from_secs(60);
        let latest = core.paths.game("pack").join("logs/latest.log");
        fs::create_dir_all(latest.parent().unwrap()).unwrap();
        fs::write(latest, log).unwrap();
        let report = core.explain_crash("pack", since);
        (dir, report)
    }

    #[test]
    fn a_crash_names_the_mod_and_the_version_to_go_back_to() {
        let (_dir, report) = crashed("Mod File: /game/mods/tidy-2.0.jar");
        assert_eq!(report.mods.len(), 1);
        assert_eq!(report.mods[0].name, "Tidy");
        assert_eq!(report.mods[0].previous.as_deref(), Some("1.0"));
        assert_eq!(report.findings, [], "naming the mod says it all");
        assert_eq!(report.can_search, cfg!(windows));
    }

    #[test]
    fn turning_off_a_crashing_mod_takes_what_needs_it_along() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::new(dir.path(), crate::event::silent()).unwrap();
        let mods = core.paths.game("pack").join("mods");
        fs::create_dir_all(&mods).unwrap();
        for name in ["base", "addon", "other"] {
            fs::write(mods.join(format!("{name}.jar")), name).unwrap();
        }
        let mut lock = Lockfile::new("1.21.4", crate::lock::Loader::default());
        lock.save(&core.paths.instance("pack")).unwrap();
        lock.reconcile(&core.paths.game("pack"), &core.store)
            .unwrap();
        let hash = |lock: &Lockfile, file: &str| {
            let found = lock.mods.iter().find(|entry| entry.file == file);
            found.unwrap().hash.clone()
        };
        let base = hash(&lock, "base.jar");
        for entry in &mut lock.mods {
            if entry.file == "addon.jar" {
                entry.requires = vec![base.clone()];
            }
        }
        lock.save(&core.paths.instance("pack")).unwrap();

        let others = core.turn_off_crashing("pack", &base).unwrap();
        assert_eq!(others.len(), 1);
        assert_eq!(others[0].hash, hash(&lock, "addon.jar"));
        let lock = core.lockfile("pack").unwrap();
        let on: Vec<&str> = lock
            .mods
            .iter()
            .filter(|entry| entry.enabled)
            .map(|entry| entry.file.as_str())
            .collect();
        assert_eq!(on, ["other.jar"]);
        assert!(mods.join("base.jar.disabled").exists());
    }

    #[test]
    fn a_crash_while_playing_can_t_be_searched_for() {
        let (_dir, report) = crashed("Sound engine started\nsomething else");
        assert!(report.mods.is_empty() && !report.can_search);
        assert_eq!(report.findings.len(), 1);
        let (_dir, report) = crashed("Pixel format not accelerated\nMod File: tidy-2.0.jar");
        assert!(report.mods.is_empty() && !report.can_search);
    }

    #[test]
    fn explains_a_java_version_mismatch() {
        let log = "java.lang.UnsupportedClassVersionError: x has been compiled by a more recent version of the Java Runtime (class file version 65.0), this version of the Java Runtime only recognizes class file versions up to 61.0";
        let found = analyze(log);
        assert_eq!(found[0].fix, Fix::UseJava { major: 21 });
        assert_eq!(found[0].title, "This needs Java 21");
    }

    #[test]
    fn explains_running_out_of_memory() {
        assert_eq!(
            analyze("java.lang.OutOfMemoryError: Java heap space")[0].fix,
            Fix::RaiseMemory
        );
    }

    #[test]
    fn names_a_missing_fabric_dependency() {
        let log = " - Mod 'Iris' (iris) 1.8.0 requires any version of 'Sodium' (sodium), which is missing!";
        assert_eq!(
            analyze(log)[0].fix,
            Fix::InstallMod {
                id: "sodium".into()
            }
        );
    }

    #[test]
    fn a_mod_that_is_only_recommended_is_not_missing() {
        // Copied from a real Fabric Loader 0.20.1 log.
        let log = " - Mod 'Polytone' (polytone) 26.3-6.9.3 recommends version 26.3-1.14.1 or later of nautilus_studio, which is missing!";
        assert!(
            !analyze(log)
                .iter()
                .any(|finding| matches!(finding.fix, Fix::InstallMod { .. }))
        );
    }

    #[test]
    fn names_the_dependency_not_the_mod_that_needs_it() {
        // Copied from a real Fabric Loader 0.20.1 crash.
        let log = "[main/ERROR] \t - Mod 'Iris' (iris) 1.8.8+mc1.21.4 requires any 0.6.x version of sodium, which is missing!";
        let found = analyze(log);
        assert_eq!(
            found[0].fix,
            Fix::InstallMod {
                id: "sodium".into()
            }
        );
        assert_eq!(found[0].title, "Missing mod: sodium");
    }

    #[test]
    fn names_a_missing_neoforge_dependency() {
        let log = "Mod ID: 'geckolib', Requested by: 'mowziesmobs', Expected range: '[4.0,)', Actual version: '[MISSING]'";
        assert_eq!(
            analyze(log)[0].fix,
            Fix::InstallMod {
                id: "geckolib".into()
            }
        );
    }

    #[test]
    fn identifies_the_mod_behind_a_mixin_failure() {
        let log = "org.spongepowered.asm.mixin.transformer.throwables.MixinTransformerError\nMixin apply for mod create failed create.mixins.json:FooMixin";
        let found = analyze(log);
        assert_eq!(found[0].suspects, ["create"]);
        assert_eq!(found[0].fix, Fix::LookAtMods);
    }

    #[test]
    fn blames_the_graphics_driver_for_a_native_crash_inside_it() {
        let log = "#  EXCEPTION_ACCESS_VIOLATION (0xc0000005)\n# C  [ig9icd64.dll+0x1234]";
        let found = analyze(log);
        assert_eq!(found[0].fix, Fix::UpdateDrivers);
        assert!(found[0].title.contains("Intel"));
    }

    #[test]
    fn a_driver_name_alone_is_not_a_driver_crash() {
        let found = analyze("Loaded driver ig9icd64.dll\nEverything is fine");
        assert_eq!(found[0].fix, Fix::LookAtMods);
    }

    #[test]
    fn uses_the_suspected_mod_named_in_a_crash_report() {
        let log = "Suspected Mod: \n\tSuspected Mods: Create (create), Version: 6.0.1";
        assert_eq!(analyze(log)[0].suspects, ["Create"]);
    }

    #[test]
    fn offers_bisect_when_nothing_matches() {
        let found = analyze("something unrecognised happened");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].fix, Fix::LookAtMods);
    }
}
