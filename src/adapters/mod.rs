//! Where a database keeps its data.

mod file;
mod memory;
mod web_storage;

pub use crate::error::MAX_DEPTH;
#[cfg(feature = "async")]
pub use file::{DataFile, JsonFile, TextFile};
pub use file::{DataFileSync, JsonFileSync, TextFileSync};
pub use memory::{Memory, MemorySync};
pub use web_storage::{StorageBackend, WebStorage};
