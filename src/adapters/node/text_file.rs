use std::fs::{File, OpenOptions};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::core::adapter::SyncAdapter;

#[cfg(feature = "async")]
use crate::core::adapter::{Adapter, AdapterFuture};
use crate::error::RufDbError;
#[cfg(feature = "async")]
use std::sync::Arc;
#[cfg(feature = "async")]
use tokio::sync::Mutex;

/// Distinguishes concurrent writers within this process.
static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// How many staging names to try before giving up.
///
/// Only a name collision retries, which needs a 64-bit clash or a hostile
/// process pre-creating the exact path; a handful of attempts is plenty.
const STAGING_ATTEMPTS: u32 = 8;

/// Build a staging path that no other writer can be using and that nobody
/// outside this process can predict.
///
/// Any two writers aiming at the same target — two threads, two adapter
/// instances, two processes — must not share a staging file, or they clobber
/// each other's data and race on the rename, leaving `rename` as the only
/// shared step, which is atomic.
///
/// Unpredictability is a second, separate requirement. The name used to be
/// `.{name}.{pid}.{seq}.tmp` with `seq` counting from zero in every process,
/// so anyone able to create files in the database's directory could work out
/// the next staging path and pre-plant a symlink there — redirecting the write
/// to a file of their choosing and leaving the database itself a symlink that
/// every later read follows. `RandomState` is seeded by the OS, which gets the
/// unpredictability without taking on a `rand` dependency.
fn staging_path(filename: &Path) -> PathBuf {
    let parent = filename.parent().unwrap_or(Path::new("."));
    let name = filename.file_name().unwrap_or_default().to_string_lossy();
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u64(seq);
    hasher.write_u32(std::process::id());
    parent.join(format!(".{}.{:016x}.tmp", name, hasher.finish()))
}

/// Create the staging file, refusing to reuse or follow anything already there.
///
/// `create_new` is what makes a pre-planted staging path harmless: it fails
/// rather than following a symlink or truncating an existing file. The `0600`
/// mode closes a second hole — the staging file holds the *entire* database,
/// and creating it at the umask default left a `0600` database world-readable
/// for the whole duration of every write. [`inherit_permissions`] widens it to
/// the target's mode just before the rename.
fn create_staging(target: &Path) -> std::io::Result<(File, PathBuf)> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }

    let mut last_collision = None;
    for _ in 0..STAGING_ATTEMPTS {
        let staging = staging_path(target);
        match options.open(&staging) {
            Ok(file) => return Ok((file, staging)),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => last_collision = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(last_collision.unwrap_or_else(|| {
        std::io::Error::new(ErrorKind::AlreadyExists, "no staging name was available")
    }))
}

/// Flush the renamed entry so the swap survives a crash, not just a concurrent
/// reader.
///
/// Best effort: a platform that will not hand out a directory handle (Windows)
/// simply skips it, which is no worse than not trying.
#[cfg(feature = "fsync")]
fn sync_parent(target: &Path) {
    let parent = match target.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    if let Ok(dir) = File::open(parent) {
        let _ = dir.sync_all();
    }
}

/// Deletes the staging file on drop unless disarmed.
///
/// The error paths clean up explicitly, but a dropped future does not run them.
/// Since staging names are unique per write, a cancelled write would otherwise
/// leave a new hidden file beside the database every time.
///
/// The async path runs the whole staged write inside `spawn_blocking` so that
/// this guard cannot drop before the syscalls run. Doing it with `tokio::fs`
/// instead left a real window: the guard unlinked a staging file the blocking
/// thread had not created yet, orphaning a full copy of the database on a large
/// fraction of cancelled writes.
struct StagingGuard(Option<PathBuf>);

impl StagingGuard {
    fn new(path: PathBuf) -> Self {
        Self(Some(path))
    }

    /// Call once the staging file has been renamed into place.
    fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for StagingGuard {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            // A blocking unlink, but only on the failure/cancellation path.
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Carry the target's permissions onto the staging file before it is renamed
/// into place.
///
/// A rename replaces the inode, so without this the mode falls back to the
/// process umask — a database deliberately restricted to `0600` would become
/// world-readable on the next save.
fn inherit_permissions(target: &Path, staging: &Path) -> std::io::Result<()> {
    match std::fs::metadata(target) {
        Ok(meta) => std::fs::set_permissions(staging, meta.permissions()),
        // No target yet: the staging file's default mode is the right answer.
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Write the payload out and swap it in, reporting which step failed.
///
/// Split out so [`commit_atomically`] can keep the staging file's cleanup
/// guard alive across every one of these fallible steps.
fn stage_and_swap(
    target: &Path,
    staging: &Path,
    mut file: File,
    data: &str,
) -> Result<(), (&'static str, std::io::Error)> {
    file.write_all(data.as_bytes())
        .map_err(|e| ("stage the new contents of", e))?;
    // Get the bytes onto the device *before* the rename publishes the name. A
    // rename can otherwise be durable while the data behind it is not, which is
    // the classic way a crash turns a database into a zero-length file.
    //
    // Off by default: one full device flush per write, measured on an SSD at
    // ~11.7 ms against 0.30 ms for a 4 KiB payload (3283 -> 85 writes/s) and
    // ~12.3 ms against 0.72 ms at 512 KiB. The cost barely moves with payload
    // size because it is flush latency, not throughput. lowdb and `steno` do
    // not do it either, so the default keeps parity; `fsync` opts in for
    // callers who would rather pay than risk a truncated file after a power
    // loss.
    #[cfg(feature = "fsync")]
    file.sync_all()
        .map_err(|e| ("flush the new contents of", e))?;
    drop(file);

    inherit_permissions(target, staging)
        .map_err(|e| ("carry permissions onto the staging file for", e))?;
    std::fs::rename(staging, target).map_err(|e| ("commit the new contents of", e))?;
    // The rename is only as durable as the directory entry recording it.
    #[cfg(feature = "fsync")]
    sync_parent(target);
    Ok(())
}

/// Stage `data` beside `target` and swap it in with an atomic rename.
///
/// Shared by both adapters. The async one runs this inside `spawn_blocking`
/// rather than reimplementing it with `tokio::fs`, because a dropped future
/// cannot cancel a blocking closure — which is what keeps [`StagingGuard`] from
/// unlinking a staging file that has not been created yet.
fn commit_atomically(target: &Path, data: &str) -> Result<(), RufDbError> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| RufDbError::io("create directory for", target, e))?;
    }

    let (file, staging) = create_staging(target)
        .map_err(|e| RufDbError::io("stage the new contents of", target, e))?;
    let mut staging_guard = StagingGuard::new(staging.clone());

    if let Err((op, e)) = stage_and_swap(target, &staging, file, data) {
        // `staging_guard` removes the staging file as it drops; a failed
        // cleanup must not mask the write error that actually matters.
        return Err(RufDbError::io(op, target, e));
    }
    staging_guard.disarm();
    Ok(())
}

/// Shared coalescer state.
///
/// Each write takes a ticket, parks its data in `pending`, then queues on
/// `write_lock`. Whoever wins the lock flushes the newest pending data,
/// which may belong to a later writer — that is the point of coalescing.
/// The flusher records what happened in `last_flush` so the writers whose
/// data it absorbed can report the real outcome instead of guessing.
#[cfg(feature = "async")]
#[derive(Default)]
struct Coalescer {
    next_ticket: AtomicU64,
    /// Newest unflushed write, as `(ticket, data)`.
    pending: Mutex<Option<(u64, String)>>,
    /// Serializes disk I/O.
    ///
    /// Load-bearing that this is `tokio`'s FIFO-fair mutex: queue order then
    /// matches ticket order, which is what lets an absorbed writer conclude the
    /// flush it reads from `last_flush` is the one that took its data.
    ///
    /// Held through an *owned* guard that moves into the blocking flush, so the
    /// lock is released when the rename finishes rather than when the caller's
    /// future is dropped. See [`TextFile::write`].
    write_lock: Arc<Mutex<()>>,
    /// `(highest ticket covered, the failure if there was one)`.
    ///
    /// The error itself, not a string: flattening it used to turn every
    /// coalesced I/O failure into a `Custom`, so the same disk-full event
    /// surfaced as a different error type depending on who flushed it.
    ///
    /// A `std` mutex, not tokio's: it is written from inside the blocking
    /// flush, and is never held across an await.
    last_flush: std::sync::Mutex<Option<(u64, Option<RufDbError>)>>,
}

#[cfg(feature = "async")]
impl Coalescer {
    /// Read or write `last_flush`, ignoring poisoning.
    ///
    /// A panic mid-flush leaves the record stale, not corrupt, and refusing to
    /// serve later writers because an earlier one panicked would turn one
    /// failure into a permanently broken adapter.
    fn last_flush(&self) -> std::sync::MutexGuard<'_, Option<(u64, Option<RufDbError>)>> {
        self.last_flush.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Async text file adapter — equivalent to lowdb's `TextFile`.
///
/// Reads and writes raw strings to/from a file. Uses atomic writes
/// (stage into a private temp file, then rename) to prevent data
/// corruption.
///
/// The staging path is computed per write, so the
/// coalescer's mutex is not what keeps concurrent writers from clobbering each
/// other — it only serializes writes through *this* adapter. Two `TextFile`
/// instances on the same path still need private staging files.
///
/// Includes a **write coalescer** (equivalent to lowdb's `steno.Writer`):
/// concurrent writes are serialized through a mutex and only the most
/// recent pending data is written, matching steno's last-writer-wins
/// semantics. A caller whose data another writer absorbed receives that
/// writer's actual result, so `Ok(())` means a write no older than yours
/// reached disk — not necessarily your exact bytes. That is steno's contract;
/// what it rules out is reporting success when nothing landed at all.
#[cfg(feature = "async")]
pub struct TextFile {
    filename: PathBuf,
    state: Arc<Coalescer>,
}

#[cfg(feature = "async")]
impl TextFile {
    pub fn new<P: AsRef<Path>>(filename: P) -> Self {
        Self {
            filename: filename.as_ref().to_path_buf(),
            state: Arc::new(Coalescer::default()),
        }
    }
}

#[cfg(feature = "async")]
impl Adapter<String> for TextFile {
    fn read(&self) -> AdapterFuture<'_, Option<String>> {
        let path = self.filename.clone();
        Box::pin(async move {
            match tokio::fs::read_to_string(&path).await {
                Ok(content) => Ok(Some(content)),
                Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
                Err(e) => Err(RufDbError::io("read", &path, e)),
            }
        })
    }

    fn write(&self, data: &String) -> AdapterFuture<'_, ()> {
        let data = data.clone();
        let state = self.state.clone();
        let path = self.filename.clone();

        Box::pin(async move {
            // Take the ticket under the same lock that parks the data. Taking
            // it before the `.await` let a task yield in between, so a lower
            // ticket could be parked after a higher one — and an absorbed
            // writer whose ticket was never "covered" then fell through to a
            // blanket `Ok(())` while its data was never written.
            let ticket = {
                let mut pending = state.pending.lock().await;
                let ticket = state.next_ticket.fetch_add(1, Ordering::Relaxed);
                *pending = Some((ticket, data));
                ticket
            };

            // Serialize all disk I/O. An *owned* guard, because it has to
            // outlive this future: see the flush below.
            let guard = state.write_lock.clone().lock_owned().await;

            // Take whatever is newest now — possibly a later writer's data.
            let latest = state.pending.lock().await.take();

            let Some((covered_ticket, to_write)) = latest else {
                // Someone else flushed while we queued, and their flush
                // included our data. Report that flush's real outcome — a
                // blanket `Ok(())` would claim success even when every
                // write failed and the file was never touched.
                return match &*state.last_flush() {
                    Some((flushed, Some(error))) if *flushed >= ticket => Err(error.clone()),
                    // The covering flush succeeded. (The no-record case is
                    // unreachable: our entry was taken, so some flush
                    // recorded itself before releasing `write_lock`.)
                    _ => Ok(()),
                };
            };

            // The guard and the outcome-recording both move *into* the blocking
            // task, so the flush is indivisible: a dropped future abandons only
            // the report, never the write, and never the lock.
            //
            // Releasing the lock on drop instead was a silent lost update.
            // `spawn_blocking` already made the commit itself uncancellable, but
            // the guard lived out here — so cancelling a write handed the lock
            // to the next writer while the abandoned rename was still in
            // flight, and the older payload frequently landed last, on top of a
            // newer write that had already been told `Ok(())`.
            let flush_state = state.clone();
            tokio::task::spawn_blocking(move || {
                let result = commit_atomically(&path, &to_write);
                *flush_state.last_flush() = Some((covered_ticket, result.as_ref().err().cloned()));
                drop(guard);
                result
            })
            .await
            .map_err(|e| RufDbError::Custom(format!("write task did not complete: {e}")))?
        })
    }
}

/// Synchronous text file adapter — equivalent to lowdb's `TextFileSync`.
///
/// Writes atomically: stage into a private temp file, then rename over the
/// target. A reader therefore always sees either the whole previous file or the
/// whole new one, never a partial write, and concurrent writers resolve to
/// last-writer-wins instead of corrupting each other.
///
/// Two consequences of committing by rename are worth knowing:
///
/// - **Symlinks are replaced, not followed.** If the target is a symlink, the
///   first write leaves a regular file in its place and the link's original
///   destination keeps its old contents.
/// - **Permissions are carried over** from the previous file, so a database you
///   restricted to `0600` stays that way. On Unix a brand-new file is created
///   `0600` — the staging file is created private so the database is never
///   briefly world-readable, and with no previous file there is nothing to
///   widen it to. `chmod` it once if other users need to read it.
pub struct TextFileSync {
    filename: PathBuf,
}

impl TextFileSync {
    pub fn new<P: AsRef<Path>>(filename: P) -> Self {
        Self {
            filename: filename.as_ref().to_path_buf(),
        }
    }
}

impl SyncAdapter<String> for TextFileSync {
    fn read(&self) -> Result<Option<String>, RufDbError> {
        match std::fs::read_to_string(&self.filename) {
            Ok(content) => Ok(Some(content)),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(RufDbError::io("read", &self.filename, e)),
        }
    }

    fn write(&self, data: &String) -> Result<(), RufDbError> {
        commit_atomically(&self.filename, data)
    }
}
