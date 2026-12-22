//! The filesystem operations every file adapter is built on.

use std::fs::{self, File, OpenOptions};
use std::hash::{BuildHasher, RandomState};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use crate::error::{Error, Operation};

/// Read a text file, or `None` if it does not exist.
pub(super) fn read(path: &Path) -> Result<Option<String>, Error> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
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
    let staging = sibling(
        path,
        &format!("{:016x}.tmp", RandomState::new().hash_one(())),
    );
    try_replace(path, &staging, text, durable).map_err(|e| Error::io(Operation::Write, path, e))
}

fn try_replace(path: &Path, staging: &Path, text: &str, durable: bool) -> io::Result<()> {
    let permissions = match fs::metadata(path) {
        Ok(metadata) => Some(metadata.permissions()),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };

    // `create_new` never follows a symlink someone else left at this path.
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if permissions.is_some() {
        // Until it has the old file's permissions, nobody else may read it.
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    }
    let file = with_parent(path, || options.open(staging))?;

    let result = fill(file, text, permissions, durable).and_then(|()| rename(staging, path));
    if result.is_err() {
        // The write's own error is the one worth reporting.
        let _ = fs::remove_file(staging);
        return result;
    }
    if durable {
        sync_directory(path)?;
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

#[cfg(not(windows))]
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    fs::rename(from, to)
}

/// Windows refuses to replace a file that a virus scanner or an indexer has
/// open, usually for a few milliseconds. Retry for up to a second.
#[cfg(windows)]
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    const ACCESS_DENIED: i32 = 5;
    const SHARING_VIOLATION: i32 = 32;

    for _ in 0..20 {
        match fs::rename(from, to) {
            Err(e) if matches!(e.raw_os_error(), Some(ACCESS_DENIED | SHARING_VIOLATION)) => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            result => return result,
        }
    }
    fs::rename(from, to)
}

/// Make a rename in `path`'s directory durable.
#[cfg(unix)]
fn sync_directory(path: &Path) -> io::Result<()> {
    File::open(directory(path))?.sync_all()
}

/// Windows has no way to flush a directory, and journals renames itself.
#[cfg(not(unix))]
fn sync_directory(_path: &Path) -> io::Result<()> {
    Ok(())
}

/// Wait for, then hold, the lock that serializes transactions on `path`, until
/// the returned file is closed. The system releases it if the process dies.
///
/// The lock is on a `.<name>.lock` file beside the target, because every write
/// replaces the target itself. It stays behind: deleting it would let two
/// processes hold "the" lock on two different files.
pub(super) fn lock(path: &Path) -> Result<File, Error> {
    let lock_path = sibling(path, "lock");
    let mut options = OpenOptions::new();
    // Windows only locks a file that is open for reading or writing.
    options.create(true).truncate(false).write(true);
    with_parent(path, || options.open(&lock_path))
        .and_then(|file| file.lock().map(|()| file))
        .map_err(|e| Error::io(Operation::Lock, &lock_path, e))
}

/// Run `open`, creating `path`'s directory first if that is what was missing.
fn with_parent(path: &Path, open: impl Fn() -> io::Result<File>) -> io::Result<File> {
    match open() {
        Err(e) if e.kind() == ErrorKind::NotFound => {
            fs::create_dir_all(directory(path))?;
            open()
        }
        result => result,
    }
}

fn directory(path: &Path) -> &Path {
    match path.parent() {
        Some(parent) if parent != Path::new("") => parent,
        _ => Path::new("."),
    }
}

/// `.<name>.<suffix>`, in the same directory as `path`.
fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = std::ffi::OsString::from(".");
    name.push(path.file_name().unwrap_or_default());
    name.push(".");
    name.push(suffix);
    path.with_file_name(name)
}
