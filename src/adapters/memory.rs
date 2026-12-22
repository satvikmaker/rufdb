use std::sync::{Mutex, PoisonError};

use crate::adapter::{Adapter, SyncAdapter};
use crate::error::Error;

/// Keeps a copy of the data in memory. For tests, and for state that need not
/// outlive the process.
#[derive(Debug)]
pub struct MemorySync<T>(Mutex<Option<T>>);

impl<T> MemorySync<T> {
    pub fn new() -> Self {
        Self(Mutex::new(None))
    }
}

impl<T> Default for MemorySync<T> {
    fn default() -> Self {
        Self::new()
    }
}

// The slot is only ever replaced whole, so a panic while it is locked cannot
// leave it half-written and poisoning can be ignored.
impl<T: Clone> SyncAdapter<T> for MemorySync<T> {
    fn read(&self) -> Result<Option<T>, Error> {
        Ok(self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone())
    }

    fn write(&self, data: &T) -> Result<(), Error> {
        let copy = data.clone();
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(copy);
        Ok(())
    }
}

/// The async counterpart of [`MemorySync`]. Works on any executor.
#[derive(Debug)]
pub struct Memory<T>(MemorySync<T>);

impl<T> Memory<T> {
    pub fn new() -> Self {
        Self(MemorySync::new())
    }
}

impl<T> Default for Memory<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Clone + Send + Sync> Adapter<T> for Memory<T> {
    async fn read(&self) -> Result<Option<T>, Error> {
        self.0.read()
    }

    async fn write(&self, data: &T) -> Result<(), Error> {
        self.0.write(data)
    }
}
