use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;

use super::data::DataFileSync;
use crate::adapter::{LockGuard, SyncAdapter};
use crate::error::Error;
use crate::json;

#[cfg(feature = "async")]
use super::data::DataFile;
#[cfg(feature = "async")]
use crate::adapter::Adapter;

/// Keeps data in a JSON file, indented by two spaces.
///
/// Every write replaces the file atomically; see
/// [`TextFileSync`](super::TextFileSync).
#[derive(Debug)]
pub struct JsonFileSync<T>(DataFileSync<T>);

impl<T: Serialize + DeserializeOwned> JsonFileSync<T> {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self(DataFileSync::new(
            path,
            |s| json::parse(s),
            |d| json::to_pretty(d),
        ))
    }

    /// See [`TextFileSync::durable`](super::TextFileSync::durable).
    pub fn durable(self) -> Self {
        Self(self.0.durable())
    }

    pub fn path(&self) -> &Path {
        self.0.path()
    }
}

impl<T> SyncAdapter<T> for JsonFileSync<T> {
    fn read(&self) -> Result<Option<T>, Error> {
        self.0.read()
    }

    fn write(&self, data: &T) -> Result<(), Error> {
        self.0.write(data)
    }

    fn lock(&self) -> Result<LockGuard, Error> {
        self.0.lock()
    }
}

/// The async counterpart of [`JsonFileSync`]. Writes follow the rules of
/// [`TextFile`](super::TextFile).
#[cfg(feature = "async")]
#[derive(Debug)]
pub struct JsonFile<T>(DataFile<T>);

#[cfg(feature = "async")]
impl<T: Serialize + DeserializeOwned> JsonFile<T> {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self(DataFile::new(
            path,
            |s| json::parse(s),
            |d| json::to_pretty(d),
        ))
    }

    /// See [`TextFile::durable`](super::TextFile::durable).
    pub fn durable(self) -> Self {
        Self(self.0.durable())
    }

    pub fn path(&self) -> &Path {
        self.0.path()
    }
}

#[cfg(feature = "async")]
impl<T: Send + 'static> Adapter<T> for JsonFile<T> {
    fn read(&self) -> impl Future<Output = Result<Option<T>, Error>> + Send {
        self.0.read()
    }

    fn write(&self, data: &T) -> impl Future<Output = Result<(), Error>> + Send {
        self.0.write(data)
    }

    fn lock(&self) -> impl Future<Output = Result<LockGuard, Error>> + Send {
        self.0.lock()
    }
}
