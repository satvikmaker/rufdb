use std::path::{Path, PathBuf};

use super::fs;
use crate::adapter::{LockGuard, SyncAdapter};
use crate::error::Error;

/// Keeps a `String` in a file, as is.
///
/// Every write replaces the file atomically, keeps its permissions, and creates
/// missing directories. If the path is a symlink, the link is replaced.
#[derive(Debug)]
pub struct TextFileSync {
    path: PathBuf,
    durable: bool,
}

impl TextFileSync {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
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
        &self.path
    }
}

impl SyncAdapter<String> for TextFileSync {
    fn read(&self) -> Result<Option<String>, Error> {
        fs::read(&self.path)
    }

    fn write(&self, data: &String) -> Result<(), Error> {
        fs::replace(&self.path, data, self.durable)
    }

    fn lock(&self) -> Result<LockGuard, Error> {
        Ok(LockGuard::new(fs::lock(&self.path)?))
    }
}
