//! The filesystem operations every file adapter is built on.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::hash::{BuildHasher, RandomState};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use crate::error::{Error, Operation};

/// Read a text file, or `None` if it does not exist.
pub(super) fn read(path: &Path) -> Result<Option<String>, Error> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            // Nothing can ever be stored at a path like "".
            file_name(Operation::Read, path)?;
            Ok(None)
        }
        Err(e) => Err(Error::io(Operation::Read, path, e)),
    }
}

/// Replace a file's contents in one atomic step.
///
/// The text goes to a private file beside the target, which is then renamed
/// over it. A reader sees all of the old contents or all of the new, and
/// concurrent writers cannot mix theirs. With `durable`, the new contents are
/// also on the device before this returns.
pub(super) fn replace(path: &Path, text: &str, durable: bool) -> Result<(), Error> {
    let random = RandomState::new().hash_one(());
    let staging = sibling(Operation::Write, path, &format!("{random:016x}.tmp"))?;
    let permissions = match fs::metadata(path) {
        Ok(metadata) => Some(metadata.permissions()),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => return Err(Error::io(Operation::Write, path, e)),
    };

    // `create_new` never follows a symlink someone else left at this path.
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if permissions.is_some() {
        // Until it has the old file's permissions, nobody else may read it.
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    }
    let file = open_sibling(Operation::Create, &staging, &options)?;

    let result = fill_and_rename(file, &staging, path, text, permissions, durable);
    if result.is_err() {
        // The write's own error is the one worth reporting.
        let _ = fs::remove_file(&staging);
    }
    result
}

fn fill_and_rename(
    file: File,
    staging: &Path,
    path: &Path,
    text: &str,
    permissions: Option<fs::Permissions>,
    durable: bool,
) -> Result<(), Error> {
    // A rename is durable once its directory is flushed. Windows has no way to
    // do that, and journals renames itself.
    let parent = directory(path);
    let to_flush = if durable && cfg!(unix) {
        // Before the rename, so that failing here leaves the old file in place.
        Some(File::open(parent).map_err(|e| Error::io(Operation::Flush, parent, e))?)
    } else {
        None
    };
    fill(file, text, permissions, durable)
        .and_then(|()| rename(staging, path))
        .map_err(|e| Error::io(Operation::Write, path, e))?;
    if let Some(parent_file) = to_flush {
        parent_file
            .sync_all()
            .map_err(|e| Error::io(Operation::Flush, parent, e))?;
    }
    Ok(())
}

fn fill(
    mut file: File,
    text: &str,
    permissions: Option<fs::Permissions>,
    durable: bool,
) -> io::Result<()> {
    file.write_all(text.as_bytes())?;
    if let Some(permissions) = permissions {
        file.set_permissions(permissions)?;
    }
    if durable {
        file.sync_all()?;
    }
    Ok(())
}

/// Windows refuses to replace a file that a virus scanner or an indexer has
/// open, usually for a few milliseconds. Retry for up to a second.
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    const ACCESS_DENIED: i32 = 5;
    const SHARING_VIOLATION: i32 = 32;

    for _ in 0..20 {
        match fs::rename(from, to) {
            Err(e)
                if cfg!(windows)
                    && matches!(e.raw_os_error(), Some(ACCESS_DENIED | SHARING_VIOLATION)) =>
            {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            result => return result,
        }
    }
    fs::rename(from, to)
}

/// Wait for, then hold, the lock that serializes transactions on `path`, until
/// the returned file is closed. The system releases it if the process dies.
///
/// The lock is on a `.<name>.lock` file beside the target, because every write
/// replaces the target itself. It stays behind: deleting it would let two
/// processes hold "the" lock on two different files.
///
/// A signal can end the wait with [`ErrorKind::Interrupted`]. That is left to
/// the caller, because Python has to run its signal handlers before it goes on.
pub(super) fn lock(path: &Path) -> Result<File, Error> {
    let lock_path = sibling(Operation::Lock, path, "lock")?;
    let mut options = OpenOptions::new();
    // Windows only locks a file that is open for reading or writing.
    options.create(true).truncate(false).write(true);
    let file = open_sibling(Operation::Lock, &lock_path, &options)?;
    file.lock()
        .map_err(|e| Error::io(Operation::Lock, &lock_path, e))?;
    Ok(file)
}

/// Open `path`, creating its directory first if that is what was missing.
fn open_sibling(op: Operation, path: &Path, options: &OpenOptions) -> Result<File, Error> {
    let result = match options.open(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => {
            let parent = directory(path);
            fs::create_dir_all(parent).map_err(|e| Error::io(Operation::Create, parent, e))?;
            options.open(path)
        }
        result => result,
    };
    result.map_err(|e| Error::io(op, path, e))
}

fn directory(path: &Path) -> &Path {
    match path.parent() {
        Some(parent) if parent != Path::new("") => parent,
        _ => Path::new("."),
    }
}

/// `.<name>.<suffix>`, in the same directory as `path`.
fn sibling(op: Operation, path: &Path, suffix: &str) -> Result<PathBuf, Error> {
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
