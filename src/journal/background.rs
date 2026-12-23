//! When to fold a journal: soon after a change, but not all the time.

use std::fs::File;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::thread;
use std::time::{Duration, Instant};

use super::fold::{finish, fold, sweep};
use crate::error::Error;

/// How long a change can be missing from the JSON file.
const DELAY: Duration = Duration::from_secs(1);

/// If folding takes long, do it less often: at most this part of the time.
const SHARE: u32 = 20;

/// How long to wait for the lock before trying again later.
const PATIENCE: Duration = Duration::from_secs(1);

/// The same when the process ends. It may hold the lock itself.
const PATIENCE_AT_THE_END: Duration = Duration::from_millis(100);

/// The longest time between two attempts that fail.
const MAX_DELAY: Duration = Duration::from_secs(60);

/// Those that have something to fold, or to tidy up, when the process ends.
static JOBS: Mutex<Vec<Arc<Job>>> = Mutex::new(vec![]);

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Folds the journal of a file. It has a thread only while there are changes.
#[derive(Debug)]
pub(super) struct Job {
    path: PathBuf,
    durable: bool,
    /// Whether there were changes since the last fold began.
    work: AtomicBool,
    /// Whether to look for files that a program left behind when it was killed.
    has_leftovers: AtomicBool,
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Debug)]
struct State {
    thread: Thread,
    /// The journal, if it is open. See [`Job::uses`].
    file: Weak<File>,
    /// Whether nobody is left who could make changes.
    is_abandoned: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Thread {
    None,
    Running,
    /// It was told to end.
    Ending,
}

impl Job {
    pub(super) fn new(path: PathBuf, durable: bool) -> Self {
        Self {
            path,
            durable,
            work: AtomicBool::new(false),
            has_leftovers: AtomicBool::new(false),
            state: Mutex::new(State {
                thread: Thread::None,
                file: Weak::new(),
                is_abandoned: false,
            }),
            changed: Condvar::new(),
        }
    }

    /// Let others know that somebody has this journal open, so that they do not
    /// delete it. If they do, that costs time, but no changes.
    pub(super) fn uses(self: &Arc<Self>, file: &Arc<File>) {
        // On Windows, this would keep others from writing.
        if cfg!(unix) {
            let _ = file.try_lock_shared();
        }
        locked(&self.state).file = Arc::downgrade(file);
        self.enter();
    }

    fn enter(self: &Arc<Self>) {
        let mut jobs = locked(&JOBS);
        if !jobs.iter().any(|job| Arc::ptr_eq(job, self)) {
            jobs.push(Arc::clone(self));
        }
    }

    fn leave(&self) {
        locked(&JOBS).retain(|job| !std::ptr::eq(&**job, self));
    }

    /// There are changes that somebody else made. If that program was killed, it
    /// can have been while it folded them.
    pub(super) fn there_is_work_of_others(self: &Arc<Self>) {
        self.has_leftovers.store(true, Ordering::Release);
        self.there_is_work();
    }

    pub(super) fn there_is_work(self: &Arc<Self>) {
        // Nearly always there is some already, so this has to cost nothing.
        if self.work.load(Ordering::Acquire) || self.work.swap(true, Ordering::AcqRel) {
            return;
        }
        self.enter();
        let mut state = locked(&self.state);
        if state.thread != Thread::None {
            return;
        }
        let job = Arc::clone(self);
        let spawned = thread::Builder::new()
            .name("rufdb journal".into())
            .spawn(move || job.run());
        // Without it, the changes stay in the journal until the end.
        if spawned.is_ok() {
            state.thread = Thread::Running;
        }
    }

    /// Nobody will make changes any more. Those that there are get folded.
    pub(super) fn abandon(&self) {
        let mut state = locked(&self.state);
        state.is_abandoned = true;
        if state.thread == Thread::None && !self.work.load(Ordering::Acquire) {
            self.leave();
        }
    }

    fn run(&self) {
        let mut delay = DELAY;
        loop {
            let state = locked(&self.state);
            let (mut state, _) = self
                .changed
                .wait_timeout_while(state, delay, |state| state.thread == Thread::Running)
                .unwrap_or_else(|e| e.into_inner());
            if state.thread == Thread::Ending || !self.work.swap(false, Ordering::AcqRel) {
                state.thread = Thread::None;
                if state.is_abandoned {
                    self.leave();
                }
                self.changed.notify_all();
                return;
            }
            drop(state);

            let started = Instant::now();
            if matches!(fold(&self.path, self.durable, PATIENCE), Ok(true)) {
                delay = DELAY.max(started.elapsed() * SHARE);
                if self.has_leftovers.swap(false, Ordering::AcqRel) {
                    let _ = sweep(&self.path, PATIENCE);
                }
            } else {
                // The changes are safe in the journal. Try again: a disk does
                // not stay full. If it does, `finish` says so.
                self.work.store(true, Ordering::Release);
                delay = (delay * 2).min(MAX_DELAY);
            }
        }
    }

    /// Fold what is left, now and on this thread, and tidy up.
    pub(super) fn finish(&self) -> Result<(), Error> {
        self.finish_within(PATIENCE).and_then(|done| match done {
            true => Ok(()),
            false => Err(Error::custom(format!(
                "{} is not up to date: another program keeps it locked. Its journal has the \
                 changes",
                self.path.display()
            ))),
        })
    }

    fn finish_within(&self, patience: Duration) -> Result<bool, Error> {
        let mut state = locked(&self.state);
        if state.thread == Thread::Running {
            state.thread = Thread::Ending;
            self.changed.notify_all();
        }
        let state = self
            .changed
            .wait_while(state, |state| state.thread != Thread::None)
            .unwrap_or_else(|e| e.into_inner());
        self.work.store(false, Ordering::Release);
        self.leave();
        drop(state);
        let has_leftovers = self.has_leftovers.swap(false, Ordering::AcqRel);
        finish(&self.path, self.durable, patience, has_leftovers)
    }
}

/// Fold every journal of this process, and tidy up, before it ends. If one of
/// them cannot be folded, its changes are safe in the journal.
pub fn fold_all() {
    let jobs = std::mem::take(&mut *locked(&JOBS));
    for job in &jobs {
        if let Some(file) = locked(&job.state).file.upgrade() {
            let _ = file.unlock();
        }
    }
    for job in jobs {
        let _ = job.finish_within(PATIENCE_AT_THE_END);
    }
}
