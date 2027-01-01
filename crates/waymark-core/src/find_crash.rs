//! Finds the mod that stops a game from starting, without the player doing anything.
//! It starts the game out of sight in a scratch copy, first without the mods the log
//! points at, and if that doesn't settle it, with smaller and smaller groups. Then it
//! switches the culprit off in the real instance.

use serde::Serialize;

use crate::Core;
use crate::crash::CrashMod;
use crate::error::Result;

/// What the player gets told.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(
    tag = "result",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum CrashSearch {
    /// The game starts without these.
    Found {
        mods: Vec<CrashMod>,
        /// Mods that can't start without those.
        needing_them: Vec<CrashMod>,
        /// Whether they've been switched off. They're left alone if the instance
        /// changed during the search.
        switched_off: bool,
    },
    /// It gets through loading with everything on, so it only crashes later.
    StartsFine,
    /// It crashes with every mod off too.
    NotAMod {
        reason: String,
    },
    /// The game closed without saying why, or it took too long.
    Unclear,
    Cancelled,
    /// Not possible on this system.
    Unavailable,
}

#[cfg(any(windows, test))]
mod search {
    use std::collections::{BTreeMap, BTreeSet};
    use std::time::{Duration, Instant};

    use crate::bisect::{Bisect, Step, Verdict};
    use crate::blame::{Jars, with_dependents};
    use crate::error::Result;
    use crate::lock::Lockfile;
    use crate::store::Store;
    use crate::trial::{Outcome, Starts};

    /// Broken mods in one instance before giving up on it.
    const MOST: usize = 5;
    /// How many mods named by a log are tried one by one before testing in groups.
    const SUSPECTS: usize = 3;
    const LONG_ENOUGH: Duration = Duration::from_secs(60 * 60);

    #[derive(Debug, PartialEq, Eq)]
    pub(super) enum Answer {
        Found {
            culprits: Vec<String>,
            needing_them: Vec<String>,
        },
        StartsFine,
        NotAMod {
            reason: String,
        },
        Unclear,
        Cancelled,
    }

    /// Why a search ended early.
    enum Stop {
        Answer(Answer),
        Error(crate::error::Error),
    }

    impl From<crate::error::Error> for Stop {
        fn from(error: crate::error::Error) -> Self {
            Stop::Error(error)
        }
    }

    struct Crash {
        reason: String,
        text: String,
    }

    struct Search<'a, G> {
        lock: &'a Lockfile,
        jars: Jars,
        needs: BTreeMap<String, Vec<String>>,
        game: &'a mut G,
        began: Instant,
    }

    pub(super) async fn find(
        lock: &Lockfile,
        store: &Store,
        game: &mut impl Starts,
    ) -> Result<Answer> {
        let jars = Jars::read(lock, store);
        let needs = jars.every_need(lock);
        let mut search = Search {
            lock,
            jars,
            needs,
            game,
            began: Instant::now(),
        };
        match search.run().await {
            Ok(answer) | Err(Stop::Answer(answer)) => Ok(answer),
            Err(Stop::Error(error)) => Err(error),
        }
    }

    impl<G: Starts> Search<'_, G> {
        async fn run(&mut self) -> std::result::Result<Answer, Stop> {
            let mut culprits: Vec<String> = Vec::new();
            let mut crash = self.start(&BTreeSet::new(), true).await?;
            while let Some(now) = crash {
                if culprits.len() == MOST {
                    return Ok(Answer::Unclear);
                }
                crash = match self.try_suspects(&mut culprits, &now).await? {
                    Some(next) => next,
                    None => {
                        let culprit = self.halve(&culprits, &now).await?;
                        culprits.push(culprit);
                        self.start(&self.without(&culprits), false).await?
                    }
                };
            }
            if culprits.is_empty() {
                return Ok(Answer::StartsFine);
            }
            let needing_them = self
                .without(&culprits)
                .into_iter()
                .filter(|hash| !culprits.contains(hash))
                .collect();
            Ok(Answer::Found {
                culprits,
                needing_them,
            })
        }

        /// Leaves out the mods the log points at, one at a time. Says how the game does
        /// without the right one, or nothing if none of them made a difference.
        async fn try_suspects(
            &mut self,
            culprits: &mut Vec<String>,
            crash: &Crash,
        ) -> std::result::Result<Option<Option<Crash>>, Stop> {
            let off = self.without(culprits);
            let blamed = self.jars.blame(&crash.text);
            for suspect in blamed
                .iter()
                .filter(|hash| !off.contains(*hash))
                .take(SUSPECTS)
            {
                culprits.push(suspect.clone());
                let next = self.start(&self.without(culprits), false).await?;
                let moved_on = next.as_ref().is_none_or(|next| {
                    // Another mod breaking now means this one no longer is.
                    let now = self.jars.blame(&next.text);
                    !now.is_empty() && !now.iter().any(|hash| blamed.contains(hash))
                });
                if moved_on {
                    return Ok(Some(next));
                }
                culprits.pop();
            }
            Ok(None)
        }

        /// Tests ever smaller groups of what's left. When two mods only crash together,
        /// leaving out one of them is enough.
        async fn halve(
            &mut self,
            culprits: &[String],
            crash: &Crash,
        ) -> std::result::Result<String, Stop> {
            let off = self.without(culprits);
            let left: Vec<String> = self
                .lock
                .mods
                .iter()
                .filter(|entry| entry.enabled && !off.contains(&entry.hash))
                .map(|entry| entry.hash.clone())
                .collect();
            let mut groups = Bisect::new(left, self.needs.clone());
            let mut step = groups.step();
            loop {
                step = match step {
                    Step::Test { enabled, .. } => {
                        let on: BTreeSet<String> = enabled.into_iter().collect();
                        let off = self
                            .lock
                            .mods
                            .iter()
                            .filter(|entry| !on.contains(&entry.hash))
                            .map(|entry| entry.hash.clone())
                            .collect();
                        let crashed = self.start(&off, false).await?.is_some();
                        groups.report(if crashed {
                            Verdict::Crashes
                        } else {
                            Verdict::Works
                        })
                    }
                    Step::Found { culprits } => {
                        return culprits
                            .last()
                            .cloned()
                            .ok_or(Stop::Answer(Answer::Unclear));
                    }
                    Step::NotAMod => {
                        return Err(Stop::Answer(Answer::NotAMod {
                            reason: crash.reason.clone(),
                        }));
                    }
                };
            }
        }

        /// These mods and everything that can't start without them.
        fn without(&self, culprits: &[String]) -> BTreeSet<String> {
            with_dependents(&self.needs, culprits)
        }

        /// Starts the game without these mods, and gives the crash if there is one.
        async fn start(
            &mut self,
            off: &BTreeSet<String>,
            first: bool,
        ) -> std::result::Result<Option<Crash>, Stop> {
            if self.began.elapsed() >= LONG_ENOUGH {
                return Err(Stop::Answer(Answer::Unclear));
            }
            let mut lock = self.lock.clone();
            for entry in &mut lock.mods {
                entry.enabled &= !off.contains(&entry.hash);
            }
            match self.game.start(&lock).await? {
                Outcome::Failed { reason, text } => Ok(Some(Crash { reason, text })),
                Outcome::Loaded => Ok(None),
                Outcome::Cancelled => Err(Stop::Answer(Answer::Cancelled)),
                Outcome::OutOfTime | Outcome::Unexplained if first => {
                    Err(Stop::Answer(Answer::Unclear))
                }
                // It isn't the crash being looked for, whatever it is.
                Outcome::OutOfTime | Outcome::Unexplained => Ok(None),
            }
        }
    }
}

#[cfg(windows)]
mod hidden {
    use super::CrashSearch;
    use super::search::{Answer, find};
    use crate::Core;
    use crate::auth::Session;
    use crate::crash::CrashMod;
    use crate::error::{Error, Result};
    use crate::event::Task;
    use crate::instance::Instance;
    use crate::lock::Lockfile;
    use crate::trial::{Outcome, Starts, Trial};
    use crate::waymarks::WaymarkKind;

    /// Says how far along it is before each start.
    struct Counted<'a> {
        trial: Trial<'a>,
        starts: usize,
    }

    impl Starts for Counted<'_> {
        async fn start(&mut self, lock: &Lockfile) -> Result<Outcome> {
            self.starts += 1;
            self.trial.saying = format!("Test {}", self.starts);
            self.trial.start(lock).await
        }
    }

    impl Core {
        pub(super) async fn find_crash_with(
            &self,
            instance: &Instance,
            session: Session,
        ) -> Result<CrashSearch> {
            if self.sandbox_for(instance)?.is_some() {
                return Err(Error::Other(
                    "Finding a crash starts the mods outside the sandbox. Turn the sandbox off for this instance first.".into(),
                ));
            }
            let task = Task::start(
                &self.events,
                format!("Finding what crashes {}", instance.name),
            );
            let listed = self.list_check(&instance.id);
            let result = async {
                let (lock, trial) = {
                    let _claim = self.claim(&instance.id)?;
                    let trial =
                        Trial::new(self, instance, session, listed.stop.clone(), &task).await?;
                    (self.lockfile(&instance.id)?, trial)
                };
                let mut game = Counted { trial, starts: 0 };
                let answer = find(&lock, &self.store, &mut game).await?;
                self.settle_search(&instance.id, &lock, answer)
            }
            .await;
            match &result {
                Ok(_) => task.finish(),
                Err(error) => task.fail(error.to_string()),
            }
            result
        }

        fn settle_search(&self, id: &str, lock: &Lockfile, answer: Answer) -> Result<CrashSearch> {
            let (culprits, needing_them) = match answer {
                Answer::Found {
                    culprits,
                    needing_them,
                } => (culprits, needing_them),
                Answer::StartsFine => return Ok(CrashSearch::StartsFine),
                Answer::NotAMod { reason } => return Ok(CrashSearch::NotAMod { reason }),
                Answer::Unclear => return Ok(CrashSearch::Unclear),
                Answer::Cancelled => return Ok(CrashSearch::Cancelled),
            };
            let name = |hash: &String| lock.find(hash).map(|entry| entry.name.clone());
            let mods = culprits
                .iter()
                .filter_map(|hash| self.crash_mod(id, lock, hash))
                .collect();
            // Going back doesn't help these, so nothing looks for their earlier versions.
            let waiting = needing_them
                .iter()
                .filter_map(|hash| lock.find(hash))
                .map(|entry| CrashMod::new(entry, None))
                .collect();
            let label = match culprits.as_slice() {
                [one] => name(one).map(|name| format!("Turned off {name}, which crashed")),
                _ => None,
            }
            .unwrap_or_else(|| format!("Turned off {} mods that crashed", culprits.len()));
            let off = |hash: &String| culprits.contains(hash) || needing_them.contains(hash);
            let same = self.lockfile(id)?.mods == lock.mods;
            let switched = same
                .then(|| self.switch_mods(id, |entry| entry.enabled && !off(&entry.hash)))
                .transpose();
            // Knowing which mod it was is worth more than having it switched off.
            let switched_off = match switched {
                Ok(done) => done.is_some(),
                Err(error) => {
                    tracing::warn!(%error, instance = id, "could not switch off a crashing mod");
                    false
                }
            };
            if switched_off {
                self.trail(id).mark(&label, WaymarkKind::Update)?;
            }
            Ok(CrashSearch::Found {
                mods,
                needing_them: waiting,
                switched_off,
            })
        }
    }
}

impl Core {
    /// Finds the mod that stops this instance from starting and switches it off.
    /// `cancel_check` ends it early.
    pub async fn find_crash(&self, id: &str) -> Result<CrashSearch> {
        #[cfg(windows)]
        {
            let instance = self.instance(id)?;
            if self.being_checked(id) {
                return Err(crate::Error::Other(
                    "This instance is already being tested. Wait for that to finish first.".into(),
                ));
            }
            let session = self.session().await?;
            self.find_crash_with(&instance, session).await
        }
        #[cfg(not(windows))]
        {
            self.instance(id)?;
            Ok(CrashSearch::Unavailable)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::search::{Answer, find};
    use super::*;
    use crate::lock::{Loader, LockedMod, Lockfile, Origin, Side, Source};
    use crate::store::Store;
    use crate::trial::{Outcome, Starts};

    fn entry(name: &str, requires: &[&str]) -> LockedMod {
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
            requires: requires.iter().map(|name| name.to_string()).collect(),
            remote_hash: None,
        }
    }

    struct Game<F> {
        answer: F,
        starts: usize,
    }

    impl<F: Fn(&[&str]) -> Outcome + Send> Starts for Game<F> {
        async fn start(&mut self, lock: &Lockfile) -> Result<Outcome> {
            self.starts += 1;
            let on: Vec<&str> = lock
                .mods
                .iter()
                .filter(|entry| entry.enabled)
                .map(|entry| entry.name.as_str())
                .collect();
            Ok((self.answer)(&on))
        }
    }

    fn crash(text: &str) -> Outcome {
        Outcome::Failed {
            reason: "it broke".into(),
            text: text.into(),
        }
    }

    async fn search(
        mods: Vec<LockedMod>,
        answer: impl Fn(&[&str]) -> Outcome + Send,
    ) -> (Answer, usize) {
        let dir = tempfile::tempdir().unwrap();
        let mut lock = Lockfile::new("1.21.4", Loader::default());
        lock.mods = mods;
        let mut game = Game { answer, starts: 0 };
        let found = find(&lock, &Store::new(dir.path()), &mut game)
            .await
            .unwrap();
        (found, game.starts)
    }

    fn found(culprits: &[&str], needing_them: &[&str]) -> Answer {
        let owned = |names: &[&str]| names.iter().map(|name| name.to_string()).collect();
        Answer::Found {
            culprits: owned(culprits),
            needing_them: owned(needing_them),
        }
    }

    fn many() -> Vec<LockedMod> {
        (0..40).map(|n| entry(&format!("m{n}"), &[])).collect()
    }

    #[tokio::test]
    async fn a_mod_the_log_names_takes_two_starts() {
        let (answer, starts) = search(many(), |on| {
            if on.contains(&"m17") {
                crash("Mod File: /game/mods/m17.jar")
            } else {
                Outcome::Loaded
            }
        })
        .await;
        assert_eq!((answer, starts), (found(&["m17"], &[]), 2));
    }

    #[tokio::test]
    async fn a_mod_nothing_names_is_found_in_groups() {
        let (answer, starts) = search(many(), |on| {
            if on.contains(&"m17") {
                crash("no idea")
            } else {
                Outcome::Loaded
            }
        })
        .await;
        assert_eq!(answer, found(&["m17"], &[]));
        assert!(starts <= 15, "{starts} starts");
    }

    #[tokio::test]
    async fn a_wrongly_named_mod_stays_on() {
        let (answer, _) = search(many(), |on| {
            if on.contains(&"m17") {
                crash("Mod File: /game/mods/m3.jar")
            } else {
                Outcome::Loaded
            }
        })
        .await;
        assert_eq!(answer, found(&["m17"], &[]));
    }

    #[tokio::test]
    async fn several_broken_mods_are_all_found() {
        let (answer, _) = search(many(), |on| {
            for bad in ["m4", "m30"] {
                if on.contains(&bad) {
                    return crash(&format!("Mod File: {bad}.jar"));
                }
            }
            if on.contains(&"m9") {
                return crash("no idea");
            }
            Outcome::Loaded
        })
        .await;
        let Answer::Found { mut culprits, .. } = answer else {
            panic!("{answer:?}");
        };
        culprits.sort();
        assert_eq!(culprits, ["m30", "m4", "m9"]);
    }

    #[tokio::test]
    async fn mods_that_need_the_culprit_go_off_with_it() {
        let mods = vec![
            entry("library", &[]),
            entry("addon", &["library"]),
            entry("more", &["addon"]),
            entry("other", &[]),
        ];
        let (answer, _) = search(mods, |on| {
            if on.contains(&"library") {
                crash("Mod File: library.jar")
            } else {
                Outcome::Loaded
            }
        })
        .await;
        assert_eq!(answer, found(&["library"], &["addon", "more"]));
    }

    #[tokio::test]
    async fn a_crash_that_isn_t_a_mod_s_or_isn_t_there_is_reported_as_such() {
        let (answer, _) = search(many(), |_| crash("no idea")).await;
        assert_eq!(
            answer,
            Answer::NotAMod {
                reason: "it broke".into()
            }
        );
        assert_eq!(
            search(many(), |_| Outcome::Loaded).await.0,
            Answer::StartsFine
        );
        assert_eq!(
            search(many(), |_| Outcome::Cancelled).await.0,
            Answer::Cancelled
        );
        assert_eq!(
            search(many(), |_| Outcome::OutOfTime).await.0,
            Answer::Unclear
        );
    }
}
