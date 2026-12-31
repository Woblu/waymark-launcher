//! Works out which of several updates can stay when the game won't start with all of
//! them. It says which ones to try next, and each answer narrows it down, so one bad
//! update out of fifty takes a handful of starts and the other forty-nine stay.
//!
//! What it ends with has always been started, never guessed: updates join the ones
//! already known to work, so two that only break the game together are caught as well.

use std::collections::{BTreeSet, HashSet};

use crate::content::{ContentKind, project_key};
use crate::lock::{LockedMod, Lockfile, Origin};
use crate::versions::Change;

pub(crate) type Group = BTreeSet<usize>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Next {
    /// Start the game with these updates in and the rest at their old versions.
    Try(Group),
    /// These work, and every other one has to go back.
    Keep(Group),
    /// The game doesn't start without any of them either, so they aren't the cause.
    NotThese,
}

pub(crate) struct Keep {
    good: Group,
    /// Still to be decided, the next one last.
    waiting: Vec<Group>,
    failed: HashSet<Group>,
    /// Whether the game starts with none of the updates, once that's known.
    without: Option<bool>,
    /// Find that out before going on.
    ask_without: bool,
}

impl Keep {
    pub fn new(count: usize) -> Self {
        Keep {
            good: Group::new(),
            waiting: vec![(0..count).collect()],
            failed: HashSet::new(),
            without: None,
            ask_without: false,
        }
    }

    pub fn next(&mut self) -> Next {
        loop {
            if self.without == Some(false) {
                return Next::NotThese;
            }
            if self.ask_without && self.without.is_none() {
                return Next::Try(Group::new());
            }
            let Some(group) = self.waiting.last() else {
                // Everything went back, so what's left was never started here.
                if self.good.is_empty() && self.without.is_none() {
                    return Next::Try(Group::new());
                }
                return Next::Keep(self.good.clone());
            };
            let trial: Group = self.good.union(group).copied().collect();
            if !self.failed.contains(&trial) {
                return Next::Try(trial);
            }
            self.narrow(&Group::new());
        }
    }

    /// Takes the answer to the last `Try`, with whichever updates the game's own log
    /// blamed if it didn't start.
    pub fn report(&mut self, tried: &Group, started: bool, blamed: &Group) {
        if tried.is_empty() {
            self.without = Some(started);
            return;
        }
        if started {
            self.good.clone_from(tried);
            self.waiting.pop();
        } else {
            self.failed.insert(tried.clone());
            self.narrow(blamed);
        }
    }

    /// The best that's known to work so far, for when there's no time to go on.
    pub fn so_far(&self) -> &Group {
        &self.good
    }

    /// The ones there's no answer about yet.
    pub fn undecided(&self) -> Group {
        self.waiting.iter().flatten().copied().collect()
    }

    fn narrow(&mut self, blamed: &Group) {
        let Some(group) = self.waiting.pop() else {
            return;
        };
        if group.len() <= 1 {
            return;
        }
        let named: Group = group.intersection(blamed).copied().collect();
        if !named.is_empty() && named.len() < group.len() {
            let rest = group.difference(&named).copied().collect();
            self.waiting.push(named);
            self.waiting.push(rest);
            return;
        }
        // Nothing to go on, so it's worth knowing first that the updates are to blame.
        self.ask_without = true;
        let middle = group.len().div_ceil(2);
        let first: Group = group.iter().take(middle).copied().collect();
        self.waiting
            .push(group.difference(&first).copied().collect());
        self.waiting.push(first);
    }
}

/// What an update changed, in the groups that have to stay or go together: a mod that
/// was only added because a new version needs it goes wherever that version goes.
pub(crate) fn changes(before: &Lockfile, now: &Lockfile) -> Vec<Vec<Change>> {
    let mut groups: Vec<Vec<Change>> = Vec::new();
    let mut added = Vec::new();
    // Data packs live in worlds, which a check never opens.
    for kind in [
        ContentKind::Mod,
        ContentKind::ResourcePack,
        ContentKind::Shader,
    ] {
        let (old, new) = (before.shelf(kind), now.shelf(kind));
        for entry in new {
            if old.iter().any(|other| other.hash == entry.hash) {
                continue;
            }
            let change = Change {
                kind,
                before: old.iter().find(|other| same_thing(other, entry)).cloned(),
                now: Some(entry.clone()),
            };
            match (&change.before, &entry.origin) {
                (None, Origin::Dependency { of }) => added.push((of.clone(), change)),
                _ => groups.push(vec![change]),
            }
        }
        for entry in old {
            let gone = !new
                .iter()
                .any(|other| other.hash == entry.hash || same_thing(entry, other));
            if gone {
                groups.push(vec![Change {
                    kind,
                    before: Some(entry.clone()),
                    now: None,
                }]);
            }
        }
    }
    for (of, change) in added {
        let needs_it = |group: &Vec<Change>| {
            group
                .iter()
                .any(|other| other.now.as_ref().is_some_and(|now| of.contains(&now.name)))
        };
        let mut together: Vec<Change> = groups
            .extract_if(.., |group| needs_it(group))
            .flatten()
            .collect();
        together.push(change);
        groups.push(together);
    }
    groups
}

fn same_thing(one: &LockedMod, other: &LockedMod) -> bool {
    match (project_key(&one.source), project_key(&other.source)) {
        (Some(one), Some(other)) => one == other,
        _ => one.name == other.name || one.file == other.file,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lock::{Loader, Side, Source};

    /// Runs a whole search. `starts` says whether the game does with those updates in.
    fn run(
        count: usize,
        starts: impl Fn(&Group) -> bool,
        blames: impl Fn(&Group) -> Group,
    ) -> (Next, usize) {
        let mut search = Keep::new(count);
        let mut tries = 0;
        loop {
            match search.next() {
                Next::Try(group) => {
                    tries += 1;
                    assert!(tries < 200, "the search never ends");
                    let started = starts(&group);
                    let blamed = if started {
                        Group::new()
                    } else {
                        blames(&group)
                    };
                    search.report(&group, started, &blamed);
                }
                done => return (done, tries),
            }
        }
    }

    fn all_but(count: usize, bad: &[usize]) -> Next {
        Next::Keep((0..count).filter(|n| !bad.contains(n)).collect())
    }

    #[test]
    fn updates_that_work_take_one_start() {
        assert_eq!(run(12, |_| true, |_| Group::new()), (all_but(12, &[]), 1));
    }

    #[test]
    fn a_blamed_update_goes_back_and_the_rest_stay() {
        let (done, tries) = run(50, |group| !group.contains(&7), |_| Group::from([7]));
        assert_eq!(done, all_but(50, &[7]));
        assert_eq!(tries, 2);
    }

    #[test]
    fn any_single_bad_update_is_found_without_help_from_the_log() {
        for bad in 0..50 {
            let (done, tries) = run(50, |group| !group.contains(&bad), |_| Group::new());
            assert_eq!(done, all_but(50, &[bad]));
            assert!(tries <= 14, "{tries} starts for number {bad}");
        }
    }

    #[test]
    fn blaming_the_wrong_one_costs_starts_but_not_the_answer() {
        let (done, _) = run(20, |group| !group.contains(&3), |_| Group::from([11]));
        assert_eq!(done, all_but(20, &[3]));
    }

    #[test]
    fn several_bad_updates_all_go_back() {
        let bad = [2, 9, 10, 31];
        let (done, _) = run(
            40,
            |group| !bad.iter().any(|n| group.contains(n)),
            |group| {
                bad.iter()
                    .find(|n| group.contains(n))
                    .copied()
                    .into_iter()
                    .collect()
            },
        );
        assert_eq!(done, all_but(40, &bad));
    }

    #[test]
    fn of_two_that_only_clash_together_one_stays() {
        let (done, _) = run(
            16,
            |group| !(group.contains(&1) && group.contains(&14)),
            |_| Group::new(),
        );
        assert_eq!(done, all_but(16, &[14]));
    }

    #[test]
    fn updates_are_not_blamed_when_the_game_was_already_broken() {
        let (done, tries) = run(30, |_| false, |_| Group::new());
        assert_eq!((done, tries), (Next::NotThese, 2));
        assert_eq!(run(1, |_| false, |_| Group::from([0])), (Next::NotThese, 2));
    }

    #[test]
    fn one_bad_update_goes_back_once_the_old_version_is_seen_to_start() {
        let (done, tries) = run(1, Group::is_empty, |_| Group::from([0]));
        assert_eq!((done, tries), (Next::Keep(Group::new()), 2));
    }

    fn entry(name: &str, version: &str, origin: Origin) -> LockedMod {
        LockedMod {
            name: name.into(),
            file: format!("{name}-{version}.jar"),
            hash: format!("{name}-{version}"),
            size: 1,
            enabled: true,
            source: Source::Modrinth {
                project: name.into(),
                version: version.into(),
            },
            origin,
            side: Side::Both,
            version: Some(version.into()),
            icon: None,
            group: None,
            tags: Vec::new(),
            requires: Vec::new(),
            remote_hash: None,
        }
    }

    #[test]
    fn a_new_dependency_belongs_to_the_update_that_needs_it() {
        let mut before = Lockfile::new("1.21.4", Loader::default());
        before.mods = vec![
            entry("iris", "1", Origin::Manual),
            entry("jei", "1", Origin::Manual),
            entry("same", "1", Origin::Manual),
        ];
        let mut now = before.clone();
        now.mods[0] = entry("iris", "2", Origin::Manual);
        now.mods[1] = entry("jei", "2", Origin::Manual);
        now.mods.push(entry(
            "library",
            "1",
            Origin::Dependency {
                of: vec!["iris".into()],
            },
        ));

        let groups = changes(&before, &now);
        let names: Vec<Vec<&str>> = groups
            .iter()
            .map(|group| {
                group
                    .iter()
                    .map(|change| change.now.as_ref().unwrap().name.as_str())
                    .collect()
            })
            .collect();
        assert_eq!(names, [vec!["jei"], vec!["iris", "library"]]);
        assert!(groups[1][1].before.is_none());
    }
}
