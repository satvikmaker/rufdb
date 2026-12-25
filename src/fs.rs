//! The filesystem operations every file adapter is built on.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::hash::{BuildHasher, RandomState};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::error::{Error, Operation};

/// Read a text file, or `None` if it does not exist.
pub(crate) fn read(path: &Path) -> Result<Option<(String, FileId)>, Error> {
    let read = || -> io::Result<(String, FileId)> {
        let mut file = open(path, OpenOptions::new().read(true))?;
        let metadata = file.metadata()?;
        let mut text = String::with_capacity(usize::try_from(metadata.len()).unwrap_or(0));
        file.read_to_string(&mut text)?;
        Ok((text, FileId::new(&metadata)))
    };
    match read() {
        Ok(read) => Ok(Some(read)),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            // Nothing can ever be stored at a path like "".
            file_name(Operation::Read, path)?;
            Ok(None)
        }
        Err(e) => Err(Error::io(Operation::Read, path, e)),
    }
}

/// Tells the contents that a file has now from those it had before, without
/// reading them. Every write replaces the file, so the new one is another file,
/// written at another time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FileId {
    pub inode: u64,
    pub length: u64,
    /// In nanoseconds.
    pub modified: u64,
}

impl FileId {
    fn new(metadata: &fs::Metadata) -> Self {
        let since_epoch = |time: SystemTime| time.duration_since(UNIX_EPOCH).ok();
        let modified = metadata.modified().ok().and_then(since_epoch);
        Self {
            #[cfg(unix)]
            inode: std::os::unix::fs::MetadataExt::ino(metadata),
            #[cfg(not(unix))]
            inode: 0,
            length: metadata.len(),
            // The low bits, which are the ones that differ.
            modified: modified.map_or(0, |time| time.as_nanos() as u64),
        }
    }

    /// `None` if there is no such file.
    pub(crate) fn of(path: &Path) -> Result<Option<Self>, Error> {
        match fs::metadata(path) {
            Ok(metadata) => Ok(Some(Self::new(&metadata))),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(Error::io(Operation::Read, path, e)),
        }
    }

    /// Whether everything written since `time` has another id. Some file systems
    /// have clocks that tick once in two seconds.
    pub(crate) fn tells_changes_since(&self, time: SystemTime) -> bool {
        let time = time.duration_since(UNIX_EPOCH).unwrap_or_default();
        let ticks = Duration::from_secs(2);
        self.modified < time.saturating_sub(ticks).as_nanos() as u64
    }
}

/// How sure to be that what was written survives a power cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Flush {
    /// Leave it to the system.
    Never,
    /// If the new file is there, so are its contents.
    Contents,
    /// The new file is there.
    Everything,
}

impl Flush {
    pub(crate) fn if_durable(durable: bool) -> Self {
        if durable {
            Self::Everything
        } else {
            Self::Never
        }
    }
}

/// Replace a file's contents in one atomic step.
///
/// The text goes to a new file beside the target, which is then renamed over
/// it. A reader sees all of the old contents or all of the new, and
/// concurrent writers cannot mix theirs.
pub(crate) fn replace(path: &Path, text: &str, flush: Flush) -> Result<FileId, Error> {
    Staged::new(path, text, flush)?.commit()
}

/// The next contents of a file, in a new file beside it.
#[derive(Debug)]
pub(crate) struct Staged<'a> {
    target: &'a Path,
    /// `None` once it has been renamed.
    staging: Option<PathBuf>,
    /// The directory, if the rename has to be flushed.
    directory: Option<File>,
    id: FileId,
}

impl<'a> Staged<'a> {
    pub(crate) fn new(target: &'a Path, text: &str, flush: Flush) -> Result<Self, Error> {
        // A forked process has the same random numbers as its parent.
        let (process, random) = (process(), RandomState::new().hash_one(()));
        let suffix = format!("{process:08x}{random:016x}{STAGED}");
        let staging = sibling(Operation::Write, target, &suffix)?;
        let permissions = permissions(target)?;

        let mut options = OpenOptions::new();
        // `create_new` never follows a symlink someone else left at this path.
        options.write(true).create_new(true);
        if permissions.is_some() {
            keep_private(&mut options);
        }
        let file = open_sibling(Operation::Create, &staging, &options)?;

        // From here on, dropping it removes the file.
        let mut staged = Self {
            target,
            staging: Some(staging),
            directory: None,
            id: FileId {
                inode: 0,
                length: 0,
                modified: 0,
            },
        };
        // A rename is durable once its directory is flushed. Windows has no way
        // to do that, and journals renames itself.
        if flush == Flush::Everything && cfg!(unix) {
            // Before the rename, so that failing here leaves the old file there.
            let parent = directory(target);
            let open = File::open(parent).map_err(|e| Error::io(Operation::Flush, parent, e))?;
            staged.directory = Some(open);
        }
        fill(file, text, permissions, flush)
            // Once it is closed: Windows may note the time only then.
            .and_then(|()| fs::metadata(staged.staging.as_ref().expect("not renamed yet")))
            .map(|metadata| staged.id = FileId::new(&metadata))
            .map_err(|e| Error::io(Operation::Write, target, e))?;
        Ok(staged)
    }

    /// What the target will be once this is committed.
    pub(crate) fn id(&self) -> FileId {
        self.id
    }

    pub(crate) fn commit(mut self) -> Result<FileId, Error> {
        let staging = self.staging.as_ref().expect("not renamed yet");
        rename(staging, self.target).map_err(|e| Error::io(Operation::Write, self.target, e))?;
        self.staging = None;
        if let Some(file) = &self.directory {
            file.sync_all()
                .map_err(|e| Error::io(Operation::Flush, directory(self.target), e))?;
        }
        Ok(self.id)
    }
}

impl Drop for Staged<'_> {
    fn drop(&mut self) {
        if let Some(staging) = &self.staging {
            // Whatever stopped it is the error worth reporting.
            let _ = fs::remove_file(staging);
        }
    }
}

const STAGED: &str = ".tmp";

/// Delete what programs left behind that were killed while they wrote this file.
/// To be used with the lock. Even so, others can be about to fold a journal, and
/// then have to start again.
pub(crate) fn remove_staged(target: &Path) {
    let (Some(name), Ok(entries)) = (target.file_name(), fs::read_dir(directory(target))) else {
        return;
    };
    for entry in entries.flatten() {
        let file = entry.file_name();
        let is_staged = || {
            let rest = file.as_encoded_bytes().strip_prefix(b".")?;
            let rest = rest.strip_prefix(name.as_encoded_bytes())?;
            let random = rest.strip_prefix(b".")?.strip_suffix(STAGED.as_bytes())?;
            Some(random.len() >= 16 && random.iter().all(u8::is_ascii_hexdigit))
        };
        if is_staged() == Some(true) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// `None` if there is no such file.
pub(crate) fn permissions(path: &Path) -> Result<Option<fs::Permissions>, Error> {
    match fs::metadata(path) {
        Ok(metadata) => Ok(Some(metadata.permissions())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Error::io(Operation::Write, path, e)),
    }
}

/// Let nobody else read a new file, until it gets the permissions of the file
/// that it belongs to.
pub(crate) fn keep_private(options: &mut OpenOptions) {
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(options, 0o600);
    #[cfg(not(unix))]
    let _ = options;
}

fn fill(
    mut file: File,
    text: &str,
    permissions: Option<fs::Permissions>,
    flush: Flush,
) -> io::Result<()> {
    file.write_all(text.as_bytes())?;
    if let Some(permissions) = permissions {
        file.set_permissions(permissions)?;
    }
    match flush {
        Flush::Never => Ok(()),
        Flush::Contents => file.sync_data(),
        Flush::Everything => file.sync_all(),
    }
}

/// Windows refuses to open a file that somebody is deleting, and to replace or
/// delete one that a virus scanner or an indexer has open. That is over within
/// microseconds, or a few milliseconds. But it looks the same as a file that one
/// may not use, so do not try for longer than about a second.
fn patiently<T>(mut attempt: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    const ACCESS_DENIED: i32 = 5;
    const SHARING_VIOLATION: i32 = 32;

    let mut pause = Duration::from_millis(1);
    let mut waited = Duration::ZERO;
    loop {
        match attempt() {
            Err(e)
                if cfg!(windows)
                    && matches!(e.raw_os_error(), Some(ACCESS_DENIED | SHARING_VIOLATION))
                    && waited < Duration::from_secs(1) =>
            {
                thread::sleep(pause);
                waited += pause;
                pause = (pause * 2).min(Duration::from_millis(50));
            }
            result => return result,
        }
    }
}

pub(crate) fn open(path: &Path, options: &OpenOptions) -> io::Result<File> {
    patiently(|| options.open(path))
}

fn rename(from: &Path, to: &Path) -> io::Result<()> {
    patiently(|| fs::rename(from, to))
}

/// The file whose lock keeps other writers of `path` out. Every write replaces
/// `path` itself, so the lock cannot be on that.
///
/// Where the system tells whether an open file still has a name, whoever is
/// last deletes it. That can leave somebody with the lock of a file that is
/// gone, so all who take the lock make sure that it is not.
#[derive(Debug, Clone)]
pub(crate) struct LockFile(Arc<Locked>);

#[derive(Debug)]
pub(crate) struct Locked {
    file: File,
    /// The process that opened it.
    process: u32,
}

impl Drop for Locked {
    /// Closing the file does not release the lock if a process that was forked
    /// meanwhile has it open too. That process must not release it either.
    fn drop(&mut self) {
        if self.process == process() {
            let _ = self.file.unlock();
        }
    }
}

/// The lock for a write that is not a part of a transaction.
#[derive(Debug)]
pub(crate) enum WriteLock {
    /// Of the transaction that it is a part of after all.
    Transaction(LockFile),
    Own(LockFile),
    /// Some network drives have no locks, and so no transactions either.
    Impossible,
}

impl WriteLock {
    /// Unless somebody else has it.
    #[cfg(feature = "async")]
    pub(crate) fn try_new(path: &Path) -> Result<Option<Self>, Error> {
        let mut lock = None;
        let result = LockFile::try_lock(path, &mut lock);
        Self::or_impossible(result.map(|is_locked| lock.filter(|_| is_locked)))
    }

    pub(crate) fn wait(path: &Path) -> Result<Self, Error> {
        let lock = Self::or_impossible(LockFile::lock(path).map(Some))?;
        Ok(lock.expect("it waited until it had it"))
    }

    fn or_impossible(lock: Result<Option<LockFile>, Error>) -> Result<Option<Self>, Error> {
        match lock {
            Ok(lock) => Ok(lock.map(Self::Own)),
            Err(e) if e.io_kind() == Some(ErrorKind::Unsupported) => Ok(Some(Self::Impossible)),
            Err(e) => Err(e),
        }
    }
}

impl LockFile {
    pub(crate) fn path(path: &Path) -> Result<PathBuf, Error> {
        sibling(Operation::Lock, path, "lock")
    }

    fn open(path: &Path) -> Result<Self, Error> {
        let mut options = OpenOptions::new();
        // Windows only locks a file that is open for reading or writing.
        options.create(true).truncate(false).write(true);
        let file = open_sibling(Operation::Lock, &Self::path(path)?, &options)?;
        let process = process();
        Ok(Self(Arc::new(Locked { file, process })))
    }

    /// Take the lock, unless somebody else has it. `cached` is the lock file, if
    /// it was opened before. It is replaced if it is gone.
    ///
    /// This is a part of every small change. So it does not notice that the
    /// directory was moved: see [`is_at`](Self::is_at).
    pub(crate) fn try_lock(path: &Path, cached: &mut Option<Self>) -> Result<bool, Error> {
        Self::acquire(path, cached, |file| match file.try_lock() {
            Ok(()) => Ok(true),
            Err(TryLockError::WouldBlock) => Ok(false),
            Err(TryLockError::Error(e)) => Err(e),
        })
    }

    /// Wait for the lock, then hold it until [`unlock`](Self::unlock), or until
    /// the last clone is dropped. The system releases it if the process dies.
    ///
    /// A signal can end the wait with [`ErrorKind::Interrupted`]. That is left
    /// to the caller, because Python has to run its signal handlers before it
    /// goes on.
    pub(crate) fn lock(path: &Path) -> Result<Self, Error> {
        let mut attempts = 0;
        loop {
            let mut file = None;
            Self::acquire(path, &mut file, |file| file.lock().map(|()| true))?;
            let file = file.expect("it was opened to lock it");
            attempts += 1;
            // It can have been a long wait. And there may be a file system where
            // this is never so.
            if attempts == 5 || file.is_at(path)? {
                return Ok(file);
            }
        }
    }

    /// Like [`lock`](Self::lock), but give up after a while.
    pub(crate) fn lock_within(path: &Path, limit: Duration) -> Result<Option<Self>, Error> {
        let mut file = None;
        let mut pause = Duration::from_micros(20);
        let started = Instant::now();
        while !Self::try_lock(path, &mut file)? {
            if started.elapsed() > limit {
                return Ok(None);
            }
            thread::sleep(pause);
            pause = (pause * 2).min(Duration::from_millis(5));
        }
        Ok(file)
    }

    /// For an adapter, to know the lock of its own transaction.
    pub(crate) fn remember_in(&self, place: &Mutex<Weak<Locked>>) {
        *place.lock().unwrap_or_else(|e| e.into_inner()) = Arc::downgrade(&self.0);
    }

    /// The lock that was remembered, if this process still holds it.
    pub(crate) fn upgrade(place: &Mutex<Weak<Locked>>) -> Option<Self> {
        let place = place.lock().unwrap_or_else(|e| e.into_inner());
        let locked = place.upgrade()?;
        (locked.process == process()).then_some(Self(locked))
    }

    fn acquire(
        path: &Path,
        cached: &mut Option<Self>,
        lock: impl Fn(&File) -> io::Result<bool>,
    ) -> Result<bool, Error> {
        loop {
            let file = match cached {
                Some(file) => file,
                None => cached.insert(Self::open(path)?),
            };
            let failed = |e| Error::io(Operation::Lock, &Self::path(path).unwrap_or_default(), e);
            if !lock(&file.0.file).map_err(failed)? {
                return Ok(false);
            }
            if Links::of(&file.0.file).map_err(failed)?.has_name {
                return Ok(true);
            }
            *cached = None;
        }
    }

    /// Whether this is still the lock file of `path`. If the directory was moved,
    /// it is the one of a file that is somewhere else now.
    pub(crate) fn is_at(&self, path: &Path) -> Result<bool, Error> {
        is_at(&self.0.file, &Self::path(path)?, Operation::Lock)
    }

    pub(crate) fn unlock(&self) -> Result<(), Error> {
        self.0
            .file
            .unlock()
            .map_err(|e| Error::io(Operation::Lock, Path::new(""), e))
    }

    /// Delete the file, while holding its lock.
    pub(crate) fn remove(&self, path: &Path) -> Result<(), Error> {
        if cfg!(unix) {
            remove(&Self::path(path)?)?;
        }
        Ok(())
    }
}

/// The number of this process, where there are any.
fn process() -> u32 {
    if cfg!(any(unix, windows)) {
        std::process::id()
    } else {
        0
    }
}

/// How long an open file is, and whether it can still be found in a directory.
///
/// Every change to a database asks for this just before it writes. `std` would
/// ask for the times as well, and then Linux has to give the next write a time
/// of its own, which takes longer than the write.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Links {
    pub length: u64,
    /// Always, as far as Rust can tell, on systems other than Unix.
    pub has_name: bool,
    /// The device, and which file it is there. `None` if Rust cannot tell.
    identity: Option<(u64, u64)>,
}

impl Links {
    pub(crate) fn of(file: &File) -> io::Result<Self> {
        #[cfg(target_os = "linux")]
        if let Some(links) = Self::statx(file, "", rustix::fs::AtFlags::EMPTY_PATH) {
            return Ok(links);
        }
        file.metadata().map(|metadata| Self::new(&metadata))
    }

    fn at(path: &Path) -> io::Result<Self> {
        #[cfg(target_os = "linux")]
        if let Some(links) = Self::statx(rustix::fs::CWD, path, rustix::fs::AtFlags::empty()) {
            return Ok(links);
        }
        fs::metadata(path).map(|metadata| Self::new(&metadata))
    }

    /// Old kernels do not have it, and some sandboxes do not allow it.
    #[cfg(target_os = "linux")]
    fn statx(
        directory: impl std::os::fd::AsFd,
        path: impl rustix::path::Arg,
        flags: rustix::fs::AtFlags,
    ) -> Option<Self> {
        use rustix::fs::StatxFlags;
        let wanted = StatxFlags::SIZE | StatxFlags::NLINK | StatxFlags::INO;
        let found = rustix::fs::statx(directory, path, flags, wanted).ok()?;
        let has_all = StatxFlags::from_bits_retain(found.stx_mask).contains(wanted);
        let device = u64::from(found.stx_dev_major) << 32 | u64::from(found.stx_dev_minor);
        has_all.then_some(Self {
            length: found.stx_size,
            has_name: found.stx_nlink > 0,
            identity: Some((device, found.stx_ino)),
        })
    }

    fn new(metadata: &fs::Metadata) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Self {
            length: metadata.len(),
            #[cfg(unix)]
            has_name: metadata.nlink() > 0,
            #[cfg(not(unix))]
            has_name: true,
            #[cfg(unix)]
            identity: Some((metadata.dev(), metadata.ino())),
            #[cfg(not(unix))]
            identity: None,
        }
    }
}

/// Whether an open file is the one at this path, as far as Rust can tell.
pub(crate) fn is_at(file: &File, path: &Path, op: Operation) -> Result<bool, Error> {
    let error = |e| Error::io(op, path, e);
    let here = Links::of(file).map_err(error)?.identity;
    match Links::at(path) {
        Ok(there) => Ok(here == there.identity),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(error(e)),
    }
}

/// Delete a file, if it is there.
pub(crate) fn remove(path: &Path) -> Result<(), Error> {
    match patiently(|| fs::remove_file(path)) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(Error::io(Operation::Write, path, e)),
        _ => Ok(()),
    }
}

pub(crate) fn exists(path: &Path) -> bool {
    fs::exists(path).unwrap_or(true)
}

/// Open `path`, creating its directory first if that is what was missing.
pub(crate) fn open_sibling(
    op: Operation,
    path: &Path,
    options: &OpenOptions,
) -> Result<File, Error> {
    let result = match open(path, options) {
        Err(e) if e.kind() == ErrorKind::NotFound => {
            let parent = directory(path);
            fs::create_dir_all(parent).map_err(|e| Error::io(Operation::Create, parent, e))?;
            open(path, options)
        }
        result => result,
    };
    result.map_err(|e| Error::io(op, path, e))
}

pub(crate) fn directory(path: &Path) -> &Path {
    match path.parent() {
        Some(parent) if parent != Path::new("") => parent,
        _ => Path::new("."),
    }
}

/// `.<name>.<suffix>`, in the same directory as `path`.
pub(crate) fn sibling(op: Operation, path: &Path, suffix: &str) -> Result<PathBuf, Error> {
    let mut name = OsString::from(".");
    name.push(file_name(op, path)?);
    name.push(".");
    name.push(suffix);
    Ok(path.with_file_name(name))
}

/// The last part of `path`, which paths such as `""` and `..` do not have.
fn file_name(op: Operation, path: &Path) -> Result<&OsStr, Error> {
    path.file_name().ok_or_else(|| {
        let reason = "the path does not name a file";
        Error::io(op, path, io::Error::new(ErrorKind::InvalidInput, reason))
    })
}
