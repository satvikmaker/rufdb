//! A small JSON database in a file.
//!
//! The data is an ordinary Rust value. Change it with ordinary Rust, and rufdb
//! keeps it in a JSON file you can read, diff and edit. A write replaces the
//! file atomically, and [transactions](RufDBSync::transaction) keep several
//! processes from losing each other's changes.
//!
//! ```no_run
//! use serde::{Deserialize, Serialize};
//!
//! #[derive(Serialize, Deserialize, Default)]
//! struct Data {
//!     posts: Vec<Post>,
//! }
//!
//! #[derive(Serialize, Deserialize)]
//! struct Post {
//!     title: String,
//!     views: u32,
//! }
//!
//! fn main() -> Result<(), rufdb::Error> {
//!     // Load db.json, or start from the default if there is none yet.
//!     let mut db = rufdb::open("db.json", Data::default())?;
//!
//!     // Change the data and store it.
//!     db.update(|data| data.posts.push(Post { title: "Hello".into(), views: 0 }))?;
//!
//!     // Query it with iterators.
//!     let popular = db.data.posts.iter().filter(|post| post.views > 100).count();
//!     println!("{popular} popular posts");
//!     Ok(())
//! }
//! ```
//!
//! [`open`] is a [`RufDBSync`] over a [`JsonFileSync`](adapters::JsonFileSync),
//! and [`open_async`] a [`RufDB`] over a [`JsonFile`](adapters::JsonFile). Pair
//! them with other [`adapters`] to use another file format, memory, or storage
//! of your own.
//!
//! # Features
//!
//! - `async` (default): the async file adapters and [`open_async`], on Tokio.
//! - `ffi`: the C API. See `include/rufdb.h` in the repository.
//! - `cli`: the `rufdb` command-line tool.
//!
//! JSON objects held as [`serde_json::Value`] are written with their keys
//! sorted. To keep insertion order, enable serde_json's `preserve_order`
//! feature in your own `Cargo.toml`.

mod adapter;
pub mod adapters;
mod database;
mod error;
#[cfg(feature = "ffi")]
pub mod ffi;
mod fs;
#[doc(hidden)]
pub mod journal;
mod json;
mod merge;

use std::path::PathBuf;

use serde::Serialize;
use serde::de::DeserializeOwned;

pub use adapter::{Adapter, LockGuard, SyncAdapter};
pub use database::{Low, LowSync, RufDB, RufDBSync};
pub use error::{Error, Operation};
pub use merge::json_merge_patch;

/// Open the JSON file at `path`, using `default_data` if it does not exist yet.
///
/// The file is created by the first write, not by this.
pub fn open<T: Serialize + DeserializeOwned>(
    path: impl Into<PathBuf>,
    default_data: T,
) -> Result<RufDBSync<T>, Error> {
    let mut db = RufDBSync::new(adapters::JsonFileSync::new(path), default_data);
    db.read()?;
    Ok(db)
}

/// The async counterpart of [`open`]. Needs a Tokio runtime.
#[cfg(feature = "async")]
pub async fn open_async<T: Serialize + DeserializeOwned + Send + 'static>(
    path: impl Into<PathBuf>,
    default_data: T,
) -> Result<RufDB<T>, Error> {
    let mut db = RufDB::new(adapters::JsonFile::new(path), default_data);
    db.read().await?;
    Ok(db)
}
