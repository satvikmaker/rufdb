use std::fmt;
use std::future::poll_fn;
use std::mem;
use std::panic::resume_unwind;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::task::Poll;
use std::thread;

use tokio::sync::{Mutex as AsyncMutex, Notify, OwnedMutexGuard, oneshot};

use crate::adapter::{Adapter, LockGuard};
use crate::error::{Error, Operation};
use crate::fs::{Flush, LockFile, Locked, WriteLock};
use crate::journal;

/// The async counterpart of [`TextFileSync`](super::TextFileSync). Needs a
/// Tokio runtime.
///
/// Writes through one adapter, or its clones, happen one at a time, in the
/// order they were called. While one is in progress the rest wait, and then
/// only the newest is written: `Ok(())` means your text, or newer text, is in
/// the file.
///
/// Dropping a write's future does not stop a write that has begun.
#[derive(Clone)]
pub struct TextFile {
    file: Arc<Shared>,
    durable: bool,
}

struct Shared {
    path: PathBuf,
    queue: Mutex<Queue>,
    /// Held for the length of a write.
    writing: Arc<AsyncMutex<()>>,
    /// Held for the length of a transaction, or of a write outside of one, so
    /// that at most one thread per adapter waits for the file lock.
    locking: Arc<AsyncMutex<()>>,
    /// The file lock of the transaction in progress, if there is one.
    lock: Mutex<Weak<Locked>>,
    /// Tells that there is one now.
    has_lock: Notify,
}

/// What lets a write go ahead.
enum Permit {
    Transaction(LockFile),
    /// No transaction can start.
    Locking(OwnedMutexGuard<()>),
}

impl Shared {
    /// To be called when it is this write's turn. A transaction that comes first
    /// waits for that turn, so the write has to be a part of it. If the
    /// transaction still waits for the file lock, so does this.
    async fn permit(&self) -> Permit {
        loop {
            // Before looking, so that nothing happens unseen in between.
            let mut has_lock = pin!(self.has_lock.notified());
            if let Some(lock) = LockFile::upgrade(&self.lock) {
                return Permit::Transaction(lock);
            }
            let mut locking = pin!(Arc::clone(&self.locking).lock_owned());
            let permit = poll_fn(|context| {
                if let Poll::Ready(locking) = locking.as_mut().poll(context) {
                    return Poll::Ready(Some(Permit::Locking(locking)));
                }
                has_lock.as_mut().poll(context).map(|()| None)
            });
            if let Some(permit) = permit.await {
                return permit;
            }
        }
    }

    /// Write the newest text.
    fn write_newest(&self, lock: WriteLock) -> Result<(), Error> {
        let (covers, text, durable) = {
            let mut queue = locked(&self.queue);
            let text = queue.waiting.take();
            (queue.newest, text, mem::take(&mut queue.durable))
        };
        let outcome = match text {
            Some(Text::Ready(text)) => Ok(text),
            Some(Text::Compact(json)) => journal::lay_out(&json),
            // Whoever took it panicked.
            None => Err(Error::custom(
                "not written: the write this one was folded into never finished",
            )),
        }
        .and_then(|text| journal::replace(&self.path, &text, Flush::if_durable(durable), lock));
        let mut queue = locked(&self.queue);
        queue.finished = covers;
        queue.outcome = outcome.clone();
        outcome
    }
}

enum Text {
    Ready(String),
    /// JSON that has no layout yet.
    Compact(String),
}

/// Writes are numbered in call order. `waiting` is always the newest.
struct Queue {
    newest: u64,
    waiting: Option<Text>,
    /// Whether `waiting`, or a write folded into it, has to be durable.
    durable: bool,
    /// The newest write that has finished, and how it went. It stands for every
    /// older one.
    finished: u64,
    outcome: Result<(), Error>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().expect("nothing panics while holding it")
}

/// Run blocking work on Tokio's thread pool. It runs to the end even if the
/// returned future is dropped. If it panics, so does the future: a bug in
/// somebody's `parse` is not a problem with the file.
pub(super) async fn blocking<R: Send + 'static>(
    work: impl FnOnce() -> Result<R, Error> + Send + 'static,
) -> Result<R, Error> {
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => result,
        Err(e) if e.is_panic() => resume_unwind(e.into_panic()),
        // The other way to fail, for work that nobody aborts.
        Err(_) => Err(Error::custom(
            "the Tokio runtime shut down before the file was touched",
        )),
    }
}

/// Take the file lock on a thread of its own. Tokio's pool has a limited number
/// of threads, and if all of them waited here, the transaction they wait for
/// would find none to write with.
async fn wait_for_lock(file: Arc<Shared>) -> Result<LockFile, Error> {
    let (sender, receiver) = oneshot::channel();
    let path = file.path.clone();
    thread::Builder::new()
        .name("rufdb lock".into())
        // Nobody receives it if the transaction was abandoned. That drops the
        // file, and with it the lock.
        .spawn(move || sender.send(LockFile::lock(&file.path)))
        .map_err(|e| Error::io(Operation::Lock, &path, e))?;
    receiver.await.expect("the thread always sends")
}

impl fmt::Debug for TextFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TextFile")
            .field("path", &self.file.path)
            .field("durable", &self.durable)
            .finish_non_exhaustive()
    }
}

impl TextFile {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            file: Arc::new(Shared {
                path: path.into(),
                queue: Mutex::new(Queue {
                    newest: 0,
                    waiting: None,
                    durable: false,
                    finished: 0,
                    outcome: Ok(()),
                }),
                writing: Arc::default(),
                locking: Arc::default(),
                lock: Mutex::default(),
                has_lock: Notify::new(),
            }),
            durable: false,
        }
    }

    /// Flush every write to the device, so that it survives a power cut. Costs
    /// a few milliseconds per write, or more, depending on the device.
    pub fn durable(mut self) -> Self {
        self.durable = true;
        self
    }

    pub fn path(&self) -> &Path {
        &self.file.path
    }

    /// Like [`write`](Adapter::write), without copying the text, and with a
    /// future that borrows nothing.
    ///
    /// The write takes its place in the queue when this is called, not when the
    /// future is first polled.
    pub fn write_owned(
        &self,
        text: String,
    ) -> impl Future<Output = Result<(), Error>> + Send + use<> {
        self.enqueue(Text::Ready(text))
    }

    /// For the language bindings: like [`write_owned`](Self::write_owned) of the
    /// same JSON, indented by two spaces.
    #[doc(hidden)]
    pub fn write_json_owned(
        &self,
        json: String,
    ) -> impl Future<Output = Result<(), Error>> + Send + use<> {
        self.enqueue(Text::Compact(json))
    }

    fn enqueue(&self, text: Text) -> impl Future<Output = Result<(), Error>> + Send + use<> {
        let Self { file, durable } = self.clone();
        let number = {
            let mut queue = locked(&file.queue);
            queue.newest += 1;
            queue.waiting = Some(text);
            queue.durable |= durable;
            queue.newest
        };

        async move {
            let turn = Arc::clone(&file.writing).lock_owned().await;
            {
                let queue = locked(&file.queue);
                if queue.finished >= number {
                    return queue.outcome.clone();
                }
            }
            let permit = file.permit().await;

            // The permit and the turn move into the work: if this future is
            // dropped, nobody else may write until the write has really ended.
            let shared = Arc::clone(&file);
            let attempt = blocking(move || {
                let (lock, locking) = match permit {
                    Permit::Transaction(lock) => (Some(WriteLock::Transaction(lock)), None),
                    Permit::Locking(guard) => (WriteLock::try_new(&shared.path)?, Some(guard)),
                };
                Ok(match lock {
                    Some(lock) => {
                        let _held = (turn, locking);
                        Attempt::Done(shared.write_newest(lock))
                    }
                    None => Attempt::Locked(turn, locking),
                })
            });
            let held = match attempt.await? {
                Attempt::Done(outcome) => return outcome,
                Attempt::Locked(turn, locking) => (turn, locking),
            };
            let lock = wait_for_lock(Arc::clone(&file)).await?;
            blocking(move || {
                let _held = held;
                file.write_newest(WriteLock::Own(lock))
            })
            .await
        }
    }
}

enum Attempt {
    Done(Result<(), Error>),
    /// Somebody else has the file lock.
    Locked(OwnedMutexGuard<()>, Option<OwnedMutexGuard<()>>),
}

impl Adapter<String> for TextFile {
    async fn read(&self) -> Result<Option<String>, Error> {
        let file = Arc::clone(&self.file);
        blocking(move || journal::read(&file.path)).await
    }

    fn write(&self, data: &String) -> impl Future<Output = Result<(), Error>> + Send {
        self.write_owned(data.clone())
    }

    async fn lock(&self) -> Result<LockGuard, Error> {
        let turn = Arc::clone(&self.file.locking).lock_owned().await;
        let file = Arc::clone(&self.file);
        let lock = wait_for_lock(file).await?;
        lock.remember_in(&self.file.lock);
        self.file.has_lock.notify_waiters();
        Ok(LockGuard::new((lock, turn)))
    }
}
