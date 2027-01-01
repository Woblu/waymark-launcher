//! What a player has done in an instance's worlds, as far as its landscape shows it.
//! Worlds are only read here, never written.

use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::Core;

/// Where the game keeps each player's advancements in a world, and before 1.12 their
/// achievements. The first of each pair is where newer versions moved them.
const RECORDS: [&str; 4] = [
    "players/advancements",
    "advancements",
    "players/stats",
    "stats",
];
const ADVANCEMENT: &str = "minecraft:end/kill_dragon";
const ACHIEVEMENT: &str = "achievement.theEnd2";
/// Far more than any real one, so a strange file can't hold anything up.
const MOST_BYTES: u64 = 32 << 20;

impl Core {
    /// Remembers the dragon being beaten, so it stays true when that world is deleted.
    pub(crate) fn notice_dragon(&self, id: &str) {
        let Ok(instance) = self.instance(id) else {
            return;
        };
        if instance.beat_dragon || !beaten_in(&self.paths.game(id).join("saves")) {
            return;
        }
        // Read again, since looking through the worlds can take a moment.
        if let Ok(mut latest) = self.instance(id) {
            latest.beat_dragon = true;
            if let Err(error) = self.save_instance(&latest) {
                tracing::warn!(%error, "could not remember that the dragon was beaten");
            }
        }
    }

    pub(crate) fn notice_dragons(&self) {
        for instance in self.instances().unwrap_or_default() {
            if !instance.beat_dragon {
                self.notice_dragon(&instance.id);
            }
        }
    }
}

fn beaten_in(saves: &Path) -> bool {
    files(saves).any(|world| {
        RECORDS
            .iter()
            .any(|folder| files(&world.join(folder)).any(|file| beaten_by(&file)))
    })
}

fn files(folder: &Path) -> impl Iterator<Item = std::path::PathBuf> {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
}

fn beaten_by(file: &Path) -> bool {
    if fs::metadata(file).map_or(true, |meta| !meta.is_file() || meta.len() > MOST_BYTES) {
        return false;
    }
    let Ok(text) = fs::read_to_string(file) else {
        return false;
    };
    // Reading one takes far longer than looking for a word in it.
    if !text.contains(ADVANCEMENT) && !text.contains(ACHIEVEMENT) {
        return false;
    }
    let Ok(record) = serde_json::from_str::<Value>(&text) else {
        return false;
    };
    let done = record[ADVANCEMENT]["done"].as_bool().unwrap_or(false);
    // 1.7 wrote a number, and later versions an object when there was more to say.
    let old = &record[ACHIEVEMENT];
    done || old.as_u64().or(old["value"].as_u64()).unwrap_or(0) > 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lock::Loader;

    #[test]
    fn the_dragon_is_noticed_in_every_age_of_the_game_and_remembered() {
        for (folder, text) in [
            (
                "advancements",
                r#"{"minecraft:end/kill_dragon": {"done": true}}"#,
            ),
            (
                "players/advancements",
                r#"{"minecraft:end/kill_dragon": {"done": true}}"#,
            ),
            ("stats", r#"{"achievement.theEnd2": 1}"#),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let core = Core::new(dir.path(), crate::event::silent()).unwrap();
            let id = core
                .register_instance("Test", "1.21.4", Loader::default(), "1.21.4".into(), None)
                .unwrap()
                .id;
            let world = core.paths.game(&id).join("saves/Home");
            let record = world.join(folder).join("player.json");
            fs::create_dir_all(record.parent().unwrap()).unwrap();

            for unfinished in [
                "{torn",
                r#"{"minecraft:end/kill_dragon": {"done": false}, "achievement.theEnd2": 0}"#,
            ] {
                fs::write(&record, unfinished).unwrap();
                core.notice_dragon(&id);
                assert!(!core.instance(&id).unwrap().beat_dragon);
            }
            fs::write(&record, text).unwrap();
            core.notice_dragons();
            assert!(core.instance(&id).unwrap().beat_dragon, "{folder}");
            fs::remove_dir_all(&world).unwrap();
            core.notice_dragon(&id);
            assert!(core.instance(&id).unwrap().beat_dragon);
        }
    }
}
