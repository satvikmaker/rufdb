//! Key-value ("web storage") adapters, behind the `browser` feature.
//!
//! # Building for wasm
//!
//! The `async` feature is on by default and pulls in `tokio`'s `fs`, which does
//! not compile for `wasm32-unknown-unknown`. Turn the defaults off:
//!
//! ```sh
//! cargo build --target wasm32-unknown-unknown --no-default-features --features browser
//! ```
//!
//! Plain `--features browser` fails with *"Only features sync,macros,io-util,rt,time
//! are supported on wasm"* from `tokio`, which is confusing because nothing in
//! this module uses `tokio` at all.
//!
//! # Bring your own storage
//!
//! This crate deliberately depends on no wasm bindings. [`WebStorage`] talks to
//! a [`StorageBackend`] you implement — wrap `web_sys::Storage` on wasm, or any
//! key-value store natively, which is also what makes these adapters testable
//! off-target.
//!
//! [`LocalStorage`] and [`SessionStorage`] are convenience constructors that
//! both produce a [`WebStorage`]; the persistence distinction lives entirely in
//! the backend you supply, not in these types.

mod local_storage;
mod session_storage;
mod web_storage;

pub use local_storage::LocalStorage;
pub use session_storage::SessionStorage;
pub use web_storage::{StorageBackend, WebStorage};
