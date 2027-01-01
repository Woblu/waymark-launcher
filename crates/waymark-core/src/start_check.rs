//! After an update, starts the game out of sight to see whether it still loads. If it
//! doesn't, this works out which of the new versions are to blame, puts those back and
//! keeps the rest. The player can keep doing whatever they're doing, because it all
//! happens in a scratch copy, on a desktop nobody is looking at.
//!
//! It proves the game gets through loading. It can't prove a world plays well, and
//! a check that runs out of time keeps the update, because a slow pack isn't a broken one.

use std::time::Duration;

use serde::Serialize;

use crate::Core;
use crate::error::Result;

const CANCEL_TICK: Duration = Duration::from_millis(50);

/// A mod an update left on its old version, or didn't add.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PutBack {
    pub name: String,
    /// The version that didn't work.
    pub version: Option<String>,
    /// The one it's on again.
    pub back: Option<String>,
}

/// What the player gets told.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "result", rename_all = "camelCase")]
pub enum StartCheck {
    Passed,
    /// Some of the updates stopped the game loading. They went back and the rest stayed.
    Kept {
        reason: String,
        undone: Vec<PutBack>,
        kept: usize,
    },
    /// The update stopped the game loading, so all of it has been undone.
    Undone {
        reason: String,
    },
    /// The game doesn't load without the update either, so the update stayed.
    AlreadyBroken {
        reason: String,
    },
    /// Still loading when time ran out, or the game closed without saying
    /// why, so the update stayed.
    Unclear,
    /// The update stopped the game loading, but the instance changed while
    /// the check ran, so nothing was undone automatically.
    Failed {
        reason: String,
    },
    /// Not checked: turned off, cancelled, not signed in, or not possible on this system.
    Skipped,
}

#[cfg(any(windows, test))]
mod check {
    use std::time::{Duration, Instant};

    use super::PutBack;
    use crate::blame::Jars;
    use crate::error::Result;
    use crate::keep::{Group, Keep, Next};
    use crate::lock::Lockfile;
    use crate::store::Store;
    use crate::trial::{Outcome, Starts};
    use crate::versions::{Change, without};

    /// After this long, whatever isn't settled goes back and the rest stays.
    const LONG_ENOUGH: Duration = Duration::from_secs(25 * 60);

    #[derive(Debug, PartialEq, Eq)]
    pub(super) enum Verdict {
        Passed,
        Unclear,
        Skipped,
        AlreadyBroken {
            reason: String,
        },
        PutBack {
            reason: String,
            undone: Group,
            /// The ones seen not to work, rather than never reached.
            broken: Group,
        },
    }

    /// Starts the game with fewer and fewer of the updates until it's clear which of
    /// them can stay.
    pub(super) async fn sort_out(
        now: &Lockfile,
        groups: &[Vec<Change>],
        store: &Store,
        game: &mut impl Starts,
    ) -> Result<Verdict> {
        let all: Group = (0..groups.len()).collect();
        let began = Instant::now();
        let mut search = Keep::new(groups.len());
        let mut reason: Option<String> = None;
        loop {
            let group = match search.next() {
                Next::Try(group) => group,
                Next::NotThese => {
                    return Ok(Verdict::AlreadyBroken {
                        reason: reason.unwrap_or_default(),
                    });
                }
                Next::Keep(kept) => {
                    let undone: Group = all.difference(&kept).copied().collect();
                    return Ok(match reason {
                        Some(reason) => Verdict::PutBack {
                            reason,
                            broken: undone.clone(),
                            undone,
                        },
                        None => Verdict::Passed,
                    });
                }
            };
            let undone: Vec<Change> = all
                .difference(&group)
                .flat_map(|at| groups[*at].iter().cloned())
                .collect();
            let lock = without(now, &undone);
            let out_of_time = reason.is_some() && began.elapsed() >= LONG_ENOUGH;
            let outcome = if out_of_time {
                Outcome::Cancelled
            } else {
                game.start(&lock).await?
            };
            match (outcome, &reason) {
                (Outcome::Loaded, _) => search.report(&group, true, &Group::new()),
                (Outcome::Failed { reason: why, text }, _) => {
                    let blamed = blamed(groups, &Jars::read(&lock, store), &text);
                    reason.get_or_insert(why);
                    search.report(&group, false, &blamed);
                }
                (Outcome::Cancelled, None) => return Ok(Verdict::Skipped),
                (_, None) => return Ok(Verdict::Unclear),
                // It's known not to work as it is, so what was seen to work stays.
                (Outcome::Cancelled, Some(reason)) => {
                    let undone: Group = all.difference(search.so_far()).copied().collect();
                    let broken = undone.difference(&search.undecided()).copied().collect();
                    return Ok(Verdict::PutBack {
                        reason: reason.clone(),
                        undone,
                        broken,
                    });
                }
                // No answer isn't proof the game was broken before the update, but with
                // some of the update in, it isn't worth the risk.
                (Outcome::Unexplained | Outcome::OutOfTime, Some(_)) => {
                    search.report(&group, group.is_empty(), &Group::new());
                }
            }
        }
    }

    /// Which updates a crash points at. When it names a mod that wasn't updated, what
    /// changed underneath it is the better guess.
    fn blamed(groups: &[Vec<Change>], jars: &Jars, text: &str) -> Group {
        let mods = jars.blame(text);
        let holding = |hashes: &[String]| -> Group {
            groups
                .iter()
                .enumerate()
                .filter(|(_, group)| {
                    group.iter().any(|change| {
                        change
                            .now
                            .as_ref()
                            .is_some_and(|now| hashes.contains(&now.hash))
                    })
                })
                .map(|(at, _)| at)
                .collect()
        };
        let named = holding(&mods);
        if !named.is_empty() {
            return named;
        }
        let needs = jars.needs();
        let underneath: Vec<String> = mods
            .iter()
            .filter_map(|hash| needs.get(hash))
            .flatten()
            .cloned()
            .collect();
        holding(&underneath)
    }

    /// The changes in words, one for each update rather than each file.
    pub(super) fn put_back(groups: &[Vec<Change>], undone: &Group) -> Vec<PutBack> {
        undone
            .iter()
            .filter_map(|at| {
                let group = &groups[*at];
                let change = group
                    .iter()
                    .find(|change| change.before.is_some())
                    .or_else(|| group.first())?;
                let entry = change.now.as_ref().or(change.before.as_ref())?;
                Some(PutBack {
                    name: entry.name.clone(),
                    version: change.now.as_ref().and_then(|now| now.version.clone()),
                    back: change.before.as_ref().and_then(|old| old.version.clone()),
                })
            })
            .collect()
    }
}

#[cfg(windows)]
mod hidden {
    use std::sync::Arc;

    use tokio::sync::Notify;

    use super::check::{Verdict, put_back, sort_out};
    use super::{PutBack, StartCheck};
    use crate::Core;
    use crate::auth::Session;
    use crate::error::Result;
    use crate::event::Task;
    use crate::instance::Instance;
    use crate::keep::{Group, changes};
    use crate::lock::Lockfile;
    use crate::trial::{Outcome, Starts, Trial};
    use crate::versions::{Change, without};
    use crate::waymarks::WaymarkKind;

    /// How many mods a waymark's label names before it only counts them.
    const NAMED: usize = 2;

    impl Core {
        /// Checks the newest waymark, which is the update, against the one before it.
        pub async fn check_start_with(&self, id: &str, session: Session) -> Result<StartCheck> {
            let instance = self.instance(id)?;
            // The check would start these mods outside it.
            if self.sandbox_for(&instance)?.is_some() {
                return Ok(StartCheck::Skipped);
            }
            let trail = self.trail(id);
            let marks = trail.list()?;
            let [.., before, update] = marks.as_slice() else {
                return Ok(StartCheck::Skipped);
            };
            let task = Task::start(
                &self.events,
                format!("Checking that {} still starts", instance.name),
            );
            let _listed = self.list_check(id);
            let result = self
                .check_update(
                    &instance,
                    session,
                    &before.id,
                    &update.id,
                    &task,
                    &_listed.stop,
                )
                .await;
            match &result {
                Ok(_) => task.finish(),
                Err(error) => task.fail(error.to_string()),
            }
            result
        }

        async fn check_update(
            &self,
            instance: &Instance,
            session: Session,
            before: &str,
            update: &str,
            task: &Task,
            stop: &Arc<Notify>,
        ) -> Result<StartCheck> {
            let id = &instance.id;
            let trail = self.trail(id);
            let (now, groups, mut game) = {
                let _claim = self.claim(id)?;
                let now = self.lockfile(id)?;
                let groups = if trail.same_ground(before, update)? {
                    changes(&trail.lock_at(before)?, &now)
                } else {
                    Vec::new()
                };
                let game = Trial::new(self, instance, session, stop.clone(), task).await?;
                (now, groups, game)
            };
            // A new Minecraft, loader or pack version only makes sense as a whole.
            if groups.is_empty() {
                return Ok(match game.start(&now).await? {
                    Outcome::Loaded => StartCheck::Passed,
                    Outcome::OutOfTime | Outcome::Unexplained => StartCheck::Unclear,
                    Outcome::Cancelled => StartCheck::Skipped,
                    Outcome::Failed { reason, .. } => {
                        self.undo_everything(id, before, update, reason)?
                    }
                });
            }
            Ok(
                match sort_out(&now, &groups, &self.store, &mut game).await? {
                    Verdict::Passed => StartCheck::Passed,
                    Verdict::Unclear => StartCheck::Unclear,
                    Verdict::Skipped => StartCheck::Skipped,
                    Verdict::AlreadyBroken { reason } => StartCheck::AlreadyBroken { reason },
                    Verdict::PutBack {
                        reason,
                        undone,
                        broken,
                    } => match self.undo_some(id, update, &groups, &undone, &broken) {
                        Ok(true) if undone.len() == groups.len() => StartCheck::Undone { reason },
                        Ok(true) => StartCheck::Kept {
                            reason,
                            undone: put_back(&groups, &undone),
                            kept: groups.len() - undone.len(),
                        },
                        Ok(false) => StartCheck::Failed { reason },
                        // That the update broke the game is the news, even if undoing it
                        // didn't work.
                        Err(error) => {
                            tracing::warn!(%error, "could not undo an update that failed its check");
                            StartCheck::Failed { reason }
                        }
                    },
                },
            )
        }

        /// Whether the update is still the last thing that happened. Anything the player
        /// did since is newer, and undoing it behind their back would be worse.
        fn is_newest(&self, id: &str, mark: &str) -> Result<bool> {
            Ok(self
                .trail(id)
                .list()?
                .last()
                .is_some_and(|last| last.id == mark))
        }

        fn undo_everything(
            &self,
            id: &str,
            before: &str,
            update: &str,
            reason: String,
        ) -> Result<StartCheck> {
            let Ok(_claim) = self.claim(id) else {
                return Ok(StartCheck::Failed { reason });
            };
            if !self.is_newest(id, update)? {
                return Ok(StartCheck::Failed { reason });
            }
            Ok(match self.trail(id).restore(before) {
                Ok(_) => StartCheck::Undone { reason },
                Err(error) => {
                    tracing::warn!(%error, "could not undo an update that failed its check");
                    StartCheck::Failed { reason }
                }
            })
        }

        /// Puts these updates back in the real instance, unless it has changed meanwhile.
        fn undo_some(
            &self,
            id: &str,
            update: &str,
            groups: &[Vec<Change>],
            undone: &Group,
            broken: &Group,
        ) -> Result<bool> {
            let _claim = self.claim(id)?;
            if !self.is_newest(id, update)? {
                return Ok(false);
            }
            let of = |chosen: &Group| -> Vec<Change> {
                chosen
                    .iter()
                    .flat_map(|at| groups[*at].iter().cloned())
                    .collect()
            };
            let lock: Lockfile = self.lockfile(id)?;
            self.move_to(id, &without(&lock, &of(undone)))?;
            let sources: Vec<_> = of(broken)
                .into_iter()
                .filter(|change| change.before.is_some())
                .filter_map(|change| Some(change.now?.source))
                .collect();
            self.remember_failed(id, &sources);
            let label = label(&put_back(groups, undone));
            self.trail(id).mark(&label, WaymarkKind::Update)?;
            Ok(true)
        }
    }

    fn label(undone: &[PutBack]) -> String {
        if undone.len() > NAMED {
            return format!("Put back {} updates that didn't start", undone.len());
        }
        let names: Vec<&str> = undone.iter().map(|one| one.name.as_str()).collect();
        format!("Put back {}, which didn't start", names.join(" and "))
    }
}

/// Keeps a check listed until it's completely done, so pressing Play in the meantime
/// waits for it instead of starting mid-swap.
#[cfg(any(windows, test))]
pub(crate) struct Listed {
    core: Core,
    id: String,
    pub stop: std::sync::Arc<tokio::sync::Notify>,
}

#[cfg(any(windows, test))]
impl Drop for Listed {
    fn drop(&mut self) {
        if let Ok(mut checks) = self.core.checks.lock() {
            checks.remove(&self.id);
        }
    }
}

impl Core {
    #[cfg(any(windows, test))]
    pub(crate) fn list_check(&self, id: &str) -> Listed {
        let stop = std::sync::Arc::new(tokio::sync::Notify::new());
        self.checks
            .lock()
            .expect("check list poisoned")
            .insert(id.to_string(), stop.clone());
        Listed {
            core: self.clone(),
            id: id.to_string(),
            stop,
        }
    }

    /// Whether a check or a crash search is running for an instance.
    pub(crate) fn being_checked(&self, id: &str) -> bool {
        self.checks
            .lock()
            .expect("check list poisoned")
            .contains_key(id)
    }

    /// Checks the update just made to an instance, if this computer and the player's
    /// settings allow it. Signing in is needed like any launch, so there's no way
    /// around owning the game here.
    pub async fn check_start(&self, id: &str) -> Result<StartCheck> {
        if self.in_use(id) || self.being_checked(id) || !self.settings()?.check_updates {
            return Ok(StartCheck::Skipped);
        }
        #[cfg(windows)]
        {
            let Ok(session) = self.session().await else {
                return Ok(StartCheck::Skipped);
            };
            self.check_start_with(id, session).await
        }
        #[cfg(not(windows))]
        Ok(StartCheck::Skipped)
    }

    /// Ends a check or a crash search and waits until it's gone. Playing comes first,
    /// so pressing Play does this rather than waiting for one to finish.
    pub async fn cancel_check(&self, id: &str) {
        let stop = self
            .checks
            .lock()
            .expect("check list poisoned")
            .get(id)
            .cloned();
        let Some(stop) = stop else {
            return;
        };
        stop.notify_one();
        while self.being_checked(id) {
            tokio::time::sleep(CANCEL_TICK).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::check::{Verdict, put_back, sort_out};
    use super::*;
    use crate::keep::{Group, changes};
    use crate::lock::{Loader, LockedMod, Lockfile, Origin, Side, Source};
    use crate::store::Store;
    use crate::trial::{Outcome, Starts};

    #[tokio::test]
    async fn play_ends_a_check_and_waits_for_it_to_finish() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::new(dir.path(), crate::event::silent()).unwrap();
        let listed = core.list_check("pack");
        assert!(core.being_checked("pack"));
        tokio::spawn(async move {
            listed.stop.notified().await;
            drop(listed);
        });
        core.cancel_check("pack").await;
        assert!(!core.being_checked("pack"));
        core.cancel_check("no such check").await;
    }

    fn entry(name: &str, version: u32) -> LockedMod {
        LockedMod {
            name: name.into(),
            file: format!("{name}-{version}.jar"),
            hash: format!("{name}-{version}"),
            size: 1,
            enabled: true,
            source: Source::Modrinth {
                project: name.into(),
                version: version.to_string(),
            },
            origin: Origin::Manual,
            side: Side::Both,
            version: Some(version.to_string()),
            icon: None,
            group: None,
            tags: Vec::new(),
            requires: Vec::new(),
            remote_hash: None,
        }
    }

    fn lock(names: &[&str], version: u32) -> Lockfile {
        let mut lock = Lockfile::new("1.21.4", Loader::default());
        lock.mods = names.iter().map(|name| entry(name, version)).collect();
        lock
    }

    /// A game that answers from what's in its mods folder.
    struct Game<F> {
        answer: F,
        starts: usize,
    }

    impl<F: FnMut(&[&str], usize) -> Outcome + Send> Starts for Game<F> {
        async fn start(&mut self, lock: &Lockfile) -> Result<Outcome> {
            self.starts += 1;
            let mods: Vec<&str> = lock.mods.iter().map(|entry| entry.hash.as_str()).collect();
            Ok((self.answer)(&mods, self.starts))
        }
    }

    fn crash() -> Outcome {
        Outcome::Failed {
            reason: "it broke".into(),
            text: String::new(),
        }
    }

    async fn check(
        names: &[&str],
        answer: impl FnMut(&[&str], usize) -> Outcome + Send,
    ) -> (Verdict, usize) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        let (before, now) = (lock(names, 1), lock(names, 2));
        let groups = changes(&before, &now);
        let mut game = Game { answer, starts: 0 };
        let verdict = sort_out(&now, &groups, &store, &mut game).await.unwrap();
        (verdict, game.starts)
    }

    const NAMES: [&str; 6] = ["a", "b", "c", "d", "e", "f"];

    #[tokio::test]
    async fn one_bad_update_goes_back_and_the_others_stay() {
        let (verdict, _) = check(&NAMES, |mods, _| {
            if mods.contains(&"d-2") {
                crash()
            } else {
                Outcome::Loaded
            }
        })
        .await;
        let only = Group::from([3]);
        assert_eq!(
            verdict,
            Verdict::PutBack {
                reason: "it broke".into(),
                undone: only.clone(),
                broken: only.clone(),
            }
        );
        let groups = changes(&lock(&NAMES, 1), &lock(&NAMES, 2));
        assert_eq!(
            put_back(&groups, &only),
            [PutBack {
                name: "d".into(),
                version: Some("2".into()),
                back: Some("1".into()),
            }]
        );
    }

    #[tokio::test]
    async fn a_game_that_never_started_keeps_its_updates() {
        let (verdict, starts) = check(&NAMES, |_, _| crash()).await;
        assert_eq!(
            verdict,
            Verdict::AlreadyBroken {
                reason: "it broke".into()
            }
        );
        assert_eq!(starts, 2);
    }

    #[tokio::test]
    async fn no_answer_at_first_leaves_everything_alone() {
        assert_eq!(
            check(&NAMES, |_, _| Outcome::Loaded).await.0,
            Verdict::Passed
        );
        assert_eq!(
            check(&NAMES, |_, _| Outcome::OutOfTime).await.0,
            Verdict::Unclear
        );
        assert_eq!(
            check(&NAMES, |_, _| Outcome::Cancelled).await.0,
            Verdict::Skipped
        );
    }

    #[tokio::test]
    async fn stopping_halfway_keeps_only_what_was_seen_to_work() {
        // All of them crash, the old ones work, the first half works, then Play is pressed.
        let (verdict, _) = check(&NAMES, |_, start| match start {
            1 => crash(),
            2 | 3 => Outcome::Loaded,
            _ => Outcome::Cancelled,
        })
        .await;
        assert_eq!(
            verdict,
            Verdict::PutBack {
                reason: "it broke".into(),
                undone: Group::from([3, 4, 5]),
                broken: Group::new(),
            }
        );
    }
}
