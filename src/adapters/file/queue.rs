use std::fmt;
use std::fs::File;
use std::mem;
use std::panic::resume_unwind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::thread;

use tokio::sync::{Mutex as AsyncMutex, oneshot};

use crate::adapter::{Adapter, LockGuard};
use crate::error::{Error, Operation};
use crate::fs::{Flush, LockFile};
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
    /// Held for the length of a transaction, so that at most one thread per
    /// adapter waits for the file lock.
    transacting: Arc<AsyncMutex<()>>,
    /// The file lock of the transaction in progress, if there is one.
    lock: Mutex<Weak<File>>,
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
                transacting: Arc::default(),
                lock: Mutex::default(),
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
            let (covers, text, durable) = {
                let mut queue = locked(&file.queue);
                if queue.finished >= number {
                    return queue.outcome.clone();
                }
                // The write that took this text can fail to start: its runtime
                // shut down, or it was polled where there is none.
                let Some(text) = queue.waiting.take() else {
                    return Err(Error::custom(
                        "not written: the write this one was folded into never finished",
                    ));
                };
                (queue.newest, text, mem::take(&mut queue.durable))
            };
            let transaction_lock = LockFile::upgrade(&file.lock);

            // The turn and the lock move into the work: if this future is
            // dropped, nobody else may write until the write has really ended.
            blocking(move || {
                let _turn = turn;
                let flush = Flush::if_durable(durable);
                let outcome = match text {
                    Text::Ready(text) => Ok(text),
                    Text::Compact(json) => journal::lay_out(&json),
                }
                .and_then(|text| journal::replace(&file.path, &text, flush, transaction_lock));
                let mut queue = locked(&file.queue);
                queue.finished = covers;
                queue.outcome = outcome.clone();
                outcome
            })
            .await
        }
    }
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
        let turn = Arc::clone(&self.file.transacting).lock_owned().await;
        let file = Arc::clone(&self.file);
        let lock = wait_for_lock(file).await?;
        lock.remember_in(&self.file.lock);
        Ok(LockGuard::new((lock, turn)))
    }
}
