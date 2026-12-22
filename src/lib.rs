//! # rufdb — A fast, file-system based JSON database for Rust
//!
//! rufdb is a Rust port of [lowdb](https://github.com/typicode/lowdb), providing
//! a simple, small JSON database powered by the filesystem. It's written in pure
//! Rust for maximum performance and can be used as:
//!
//! - A **Rust library** (`use rufdb::*`)
//! - A **C library**, behind the `ffi` feature, for any language with a C FFI
//!   (the `ffi` module documents the build command — it is not produced by a
//!   plain `cargo build`)
//! - A **CLI tool** (`rufdb db.json get posts`)
//!
//! Native **Node.js** and **Python** bindings live in `bindings/`; they link
//! this crate directly rather than going through the C layer.
//!
//! ## Quick Start
//!
//! ```rust,no_run
//! use rufdb::presets::json_file_sync_preset;
//! use serde::{Serialize, Deserialize};
//!
//! #[derive(Serialize, Deserialize, Clone, Default)]
//! struct Db {
//!     posts: Vec<Post>,
//! }
//!
//! #[derive(Serialize, Deserialize, Clone)]
//! struct Post {
//!     id: u64,
//!     title: String,
//! }
//!
//! fn main() -> Result<(), rufdb::RufDbError> {
//!     // Create or open a database (reads existing data from disk)
//!     let mut db = json_file_sync_preset("db.json", Db::default())?;
//!
//!     // Mutate and write in one step
//!     db.update(|data| {
//!         data.posts.push(Post { id: 1, title: "Hello rufdb".into() });
//!     })?;
//!
//!     // Or modify data directly and write manually
//!     db.data.posts.push(Post { id: 2, title: "Second post".into() });
//!     db.write()?;
//!
//!     Ok(())
//! }
//! ```
//!
//! ## Async Usage
//!
//! ```rust,no_run
//! # #[cfg(feature = "async")]
//! # async fn example() -> Result<(), rufdb::RufDbError> {
//! use rufdb::presets::json_file_preset;
//! use serde::{Serialize, Deserialize};
//!
//! #[derive(Serialize, Deserialize, Clone, Default)]
//! struct Db { posts: Vec<String> }
//!
//! let mut db = json_file_preset("db.json", Db::default()).await?;
//! db.update(|data| {
//!     data.posts.push("async post".into());
//! }).await?;
//! # Ok(())
//! # }
//! ```
//!
//! ## Behavioral Differences from lowdb
//!
//! rufdb deliberately diverges from lowdb in several places. The three below
//! are where lowdb has a known quirk; `DIFFERENCES.md` at the repository root
//! is the full, authoritative list and covers the rest.
//!
//! 1. **`read()` uses `Option` not truthiness** — lowdb's `if (data)` discards
//!    falsy values (`0`, `""`, `false`). rufdb only discards `None`.
//! 2. **`write()` always writes** — lowdb's `if (this.data)` silently skips
//!    writing falsy data. rufdb unconditionally writes.
//! 3. **`MemorySync.read()` is consistent** — lowdb's `MemorySync` converts
//!    falsy stored values to `null` via `||`. rufdb preserves all values.
//!
//! ## Architecture
//!
//! ```text
//! ┌──────────────────────────────────────────────────┐
//! │  Low<T, A> / LowSync<T, A>                       │  ← Core database
//! │  (data: T, adapter: A)                           │
//! ├──────────────────────────────────────────────────┤
//! │  Adapter<T> / SyncAdapter<T>                     │  ← Trait interface
//! ├───────────┬───────────────┬──────────────────────┤
//! │  Memory   │  WebStorage   │  JSONFile            │  ← Adapters
//! │ (in-mem)  │  (key-value)  │    └ DataFile        │
//! │           │               │        └ TextFile    │
//! └───────────┴───────────────┴──────────────────────┘
//! ```
//!
//! The three file adapters are one composition stack, not alternatives:
//! `JSONFile` adds serde to `DataFile`, which adds pluggable parse/stringify to
//! `TextFile`, which does the atomic string I/O. The file and memory adapters
//! each have a `*Sync` twin with the same shape; `WebStorage` is sync-only, as
//! it is in lowdb.

pub mod adapters;
mod core;
mod error;
mod merge;
pub mod presets;

#[cfg(feature = "ffi")]
pub mod ffi;

pub use crate::core::{Adapter, AdapterFuture, Low, LowSync, SyncAdapter};
pub use adapters::{Memory, MemorySync};
pub use error::RufDbError;
pub use merge::json_merge_patch;

/// The database the C FFI layer and both language bindings all use: arbitrary
/// JSON over a synchronous JSON-file adapter.
///
/// Deliberately not feature-gated. `ffi::DbHandle` is an alias of this rather
/// than the other way round, because the `bindings/` crates depend on rufdb
/// with `default-features = false` and so cannot name anything inside `ffi`.
pub type JsonDb = LowSync<serde_json::Value, adapters::JSONFileSync<serde_json::Value>>;

// Compile every Rust example in README.md as a doctest, so the README cannot
// drift from the API. Gated on the features those examples use; run it with
// `cargo test --all-features`.
#[cfg(all(doctest, feature = "async", feature = "browser"))]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;
