use std::path::{Path, PathBuf};
use std::sync::{Mutex, Weak};

use crate::adapter::{LockGuard, SyncAdapter};
use crate::error::Error;
use crate::fs::{Flush, LockFile, Locked, WriteLock};
use crate::journal;

/// Keeps a `String` in a file, as is.
///
/// Every write replaces the file atomically, keeps its permissions, and creates
/// missing directories. If the path is a symlink, the link is replaced.
#[derive(Debug)]
pub struct TextFileSync {
    path: PathBuf,
    durable: bool,
    /// The lock of the transaction in progress, if there is one.
    lock: Mutex<Weak<Locked>>,
}

impl TextFileSync {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            durable: false,
            lock: Mutex::default(),
        }
    }

    /// Flush every write to the device, so that it survives a power cut. Costs
    /// a few milliseconds per write, or more, depending on the device.
    pub fn durable(mut self) -> Self {
        self.durable = true;
        self
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl SyncAdapter<String> for TextFileSync {
    fn read(&self) -> Result<Option<String>, Error> {
        journal::read(&self.path)
    }

    fn write(&self, data: &String) -> Result<(), Error> {
        let lock = match LockFile::upgrade(&self.lock) {
            Some(lock) => WriteLock::Transaction(lock),
            None => WriteLock::wait(&self.path)?,
        };
        journal::replace(&self.path, data, Flush::if_durable(self.durable), lock)
    }

    fn lock(&self) -> Result<LockGuard, Error> {
        let lock = LockFile::lock(&self.path)?;
        lock.remember_in(&self.lock);
        Ok(LockGuard::new(lock))
    }
}
