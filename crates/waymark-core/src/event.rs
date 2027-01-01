//! Everything the core reports while it works. The desktop app forwards these
//! to the UI and the CLI prints them.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::sync::watch;

use crate::crash::CrashReport;
use crate::error::{Error, Result};

#[derive(Clone, Debug, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Event {
    TaskStarted {
        id: String,
        title: String,
    },
    TaskProgress {
        id: String,
        done: u64,
        total: u64,
        detail: String,
        /// Files are coming in, so it can be paused and `done` counts bytes.
        downloading: bool,
    },
    TaskFinished {
        id: String,
    },
    /// The player stopped it.
    TaskCancelled {
        id: String,
    },
    TaskFailed {
        id: String,
        message: String,
    },
    GameStarted {
        instance: String,
        pid: u32,
    },
    GameLog {
        instance: String,
        line: String,
        error: bool,
    },
    GameExited {
        instance: String,
        code: Option<i32>,
        played_secs: u64,
        crash: Option<CrashReport>,
    },
    /// A world couldn't be backed up before playing. The game starts anyway.
    BackupFailed {
        instance: String,
        world: String,
        message: String,
    },
    ServerStopped {
        instance: String,
    },
}

pub type Emitter = Arc<dyn Fn(Event) + Send + Sync>;

pub fn silent() -> Emitter {
    Arc::new(|_| {})
}

/// A unit of work shown in the UI. Progress is throttled so a download of
/// thousands of small files can't flood the IPC bridge and stall rendering.
pub struct Task {
    running: Arc<Running>,
    emit: Emitter,
    last: Mutex<Instant>,
}

/// Work that's under way, for a window that opens in the middle of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TaskView {
    pub id: String,
    pub title: String,
    pub done: u64,
    pub total: u64,
    pub detail: String,
    /// Files are coming in, so it can be paused and `done` counts bytes.
    pub downloading: bool,
    pub paused: bool,
}

struct Running {
    view: Mutex<TaskView>,
    control: Control,
    started: Instant,
}

/// Every task that hasn't ended. Ids are unique, so tests can share it.
static RUNNING: LazyLock<Mutex<HashMap<String, Arc<Running>>>> = LazyLock::new(Mutex::default);

fn running() -> std::sync::MutexGuard<'static, HashMap<String, Arc<Running>>> {
    RUNNING.lock().expect("task list poisoned")
}

/// Everything under way, oldest first.
pub fn tasks() -> Vec<TaskView> {
    let mut all: Vec<Arc<Running>> = running().values().cloned().collect();
    all.sort_by_key(|task| task.started);
    all.iter()
        .map(|task| {
            let mut view = task.view.lock().expect("task poisoned").clone();
            view.paused = task.control.is(Flow::Paused);
            view
        })
        .collect()
}

/// Pauses a task's downloads or lets them go on. Whatever else it's doing runs to
/// its end first. False if the task is already over.
pub fn pause_task(id: &str, paused: bool) -> bool {
    let task = running().get(id).cloned();
    task.is_some_and(|task| {
        task.control
            .set(if paused { Flow::Paused } else { Flow::Going })
    })
}

/// Stops a task at its next download. False if it's already over.
pub fn cancel_task(id: &str) -> bool {
    let task = running().get(id).cloned();
    task.is_some_and(|task| task.control.set(Flow::Cancelled))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Flow {
    Going,
    Paused,
    Cancelled,
}

/// Lets the player hold a task's downloads, or stop them.
pub(crate) struct Control(watch::Sender<Flow>);

impl Default for Control {
    fn default() -> Self {
        Control(watch::Sender::new(Flow::Going))
    }
}

impl Control {
    fn is(&self, flow: Flow) -> bool {
        *self.0.borrow() == flow
    }

    /// Nothing brings a cancelled task back.
    fn set(&self, flow: Flow) -> bool {
        self.0.send_if_modified(|now| {
            let change = *now != Flow::Cancelled && *now != flow;
            if change {
                *now = flow;
            }
            change
        });
        self.is(flow)
    }

    /// Waits out a pause.
    pub(crate) async fn ready(&self) -> Result<()> {
        let mut flow = self.0.subscribe();
        let now = flow.wait_for(|flow| *flow != Flow::Paused).await;
        match now.as_deref() {
            Ok(Flow::Cancelled) => Err(Error::Cancelled),
            _ => Ok(()),
        }
    }

    /// Returns once the task is paused or cancelled.
    pub(crate) async fn halted(&self) {
        let mut flow = self.0.subscribe();
        if flow.wait_for(|flow| *flow != Flow::Going).await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

const PROGRESS_INTERVAL: Duration = Duration::from_millis(66);

impl Task {
    pub fn start(emit: &Emitter, title: impl Into<String>) -> Self {
        let id = uuid::Uuid::new_v4().simple().to_string();
        let title = title.into();
        let task = Arc::new(Running {
            view: Mutex::new(TaskView {
                id: id.clone(),
                title: title.clone(),
                done: 0,
                total: 0,
                detail: "Starting".into(),
                downloading: false,
                paused: false,
            }),
            control: Control::default(),
            started: Instant::now(),
        });
        running().insert(id.clone(), task.clone());
        emit(Event::TaskStarted { id, title });
        Task {
            running: task,
            emit: emit.clone(),
            last: Mutex::new(Instant::now() - PROGRESS_INTERVAL),
        }
    }

    fn id(&self) -> String {
        self.running.view.lock().expect("task poisoned").id.clone()
    }

    pub(crate) fn control(&self) -> &Control {
        &self.running.control
    }

    pub fn progress(&self, done: u64, total: u64, detail: &str) {
        self.report(done, total, detail, false);
    }

    /// Progress in bytes, while the player can pause.
    pub(crate) fn downloading(&self, done: u64, total: u64, detail: &str) {
        self.report(done, total, detail, true);
    }

    fn report(&self, done: u64, total: u64, detail: &str, downloading: bool) {
        let mut last = self.last.lock().expect("progress clock poisoned");
        if done < total && last.elapsed() < PROGRESS_INTERVAL {
            return;
        }
        *last = Instant::now();
        let id = {
            let mut view = self.running.view.lock().expect("task poisoned");
            (view.done, view.total, view.downloading) = (done, total, downloading);
            if view.detail != detail {
                view.detail = detail.to_string();
            }
            view.id.clone()
        };
        (self.emit)(Event::TaskProgress {
            id,
            done,
            total,
            detail: detail.to_string(),
            downloading,
        });
    }

    pub fn finish(self) {
        (self.emit)(Event::TaskFinished { id: self.id() });
    }

    pub fn fail(self, message: impl Into<String>) {
        let id = self.id();
        (self.emit)(if self.control().is(Flow::Cancelled) {
            Event::TaskCancelled { id }
        } else {
            Event::TaskFailed {
                id,
                message: message.into(),
            }
        });
    }
}

impl Drop for Task {
    fn drop(&mut self) {
        running().remove(&self.id());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_task_can_be_held_and_stopped_while_it_runs() {
        let task = Task::start(&silent(), "Installing");
        let id = task.id();
        let listed = || tasks().into_iter().find(|view| view.id == id);
        task.downloading(5, 10, "Downloading");
        let view = listed().unwrap();
        assert!(view.downloading && !view.paused && view.done == 5);

        assert!(pause_task(&id, true));
        assert!(listed().unwrap().paused);
        task.control().halted().await;
        let waiting = tokio::time::timeout(Duration::from_millis(20), task.control().ready());
        assert!(waiting.await.is_err(), "a paused task waits");
        assert!(pause_task(&id, false));
        task.control().ready().await.unwrap();

        assert!(cancel_task(&id));
        assert!(!pause_task(&id, false), "a cancelled task stays cancelled");
        assert!(matches!(
            task.control().ready().await,
            Err(Error::Cancelled)
        ));
        task.finish();
        assert!(listed().is_none() && !cancel_task(&id));
    }
}
