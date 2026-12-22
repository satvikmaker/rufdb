//! Node.js native bindings for rufdb via napi-rs.
//!
//! Exposes a high-level JavaScript API modelled on lowdb. It is not a
//! drop-in replacement: `getData()` returns a **copy**, and `update()` takes an
//! RFC 7396 merge patch rather than a mutation callback. `DIFFERENCES.md` at
//! the repository root has the full list.
//!
//! ```javascript
//! const { RufDb } = require('@rufdb/node');
//!
//! // Create or open a database
//! const db = new RufDb('db.json', { posts: [], users: [] });
//!
//! // Read from disk
//! db.read();
//!
//! // Access data
//! console.log(db.getData());
//!
//! // Modify and write
//! db.setData({ posts: [{ id: 1, title: 'Hello' }], users: [] });
//! db.write();
//! ```

mod convert;

use convert::{js_to_json, json_to_js};
use napi::bindgen_prelude::*;
use napi_derive::napi;
use rufdb::LowSync;
use rufdb::SyncAdapter;
use rufdb::adapters::JSONFileSync;
use rufdb::json_merge_patch;
use std::cell::RefCell;

/// Map a `RufDbError` onto a JS `Error` whose `code` a caller can branch on.
///
/// Every error used to arrive as `GenericFailure`, so JavaScript had to match
/// on the message to tell a corrupt database from a missing directory. The
/// Python binding already distinguishes these; this is the same split, spelled
/// the Node way — napi surfaces `Status` as `err.code`.
fn to_js_err(e: rufdb::RufDbError) -> Error {
    use rufdb::RufDbError as E;
    let status = match e {
        // Bad data the caller handed us, or found on disk.
        E::Json(_) | E::DepthLimit { .. } => Status::InvalidArg,
        E::Io { .. } | E::Lock | E::Custom(_) => Status::GenericFailure,
    };
    Error::new(status, e.to_string())
}

/// A synchronous JSON file database — the main entry point for Node.js.
///
/// This is the Rust equivalent of lowdb's `LowSync` with a `JSONFileSync`
/// adapter, exposed as a native Node.js class.
///
/// @example
/// ```typescript
/// const db = new RufDb('db.json', { posts: [], users: [] });
/// db.read();
/// console.log(db.getData()); // { posts: [], users: [] }
///
/// db.setData({ posts: [{ id: 1, title: 'Hello' }], users: [] });
/// db.write();
/// ```
#[napi]
pub struct RufDb {
    inner: RefCell<rufdb::JsonDb>,
}

#[napi]
impl RufDb {
    /// Create a new database instance.
    ///
    /// @param path - Path to the JSON file
    /// @param defaultData - Default data (used if file doesn't exist)
    #[napi(constructor)]
    pub fn new(
        env: &Env,
        path: String,
        #[napi(ts_arg_type = "JsonValue")] default_data: Unknown<'_>,
    ) -> Result<Self> {
        let default_data = js_to_json(env, &default_data)?;
        let adapter = JSONFileSync::new(&path);
        let db = LowSync::new(adapter, default_data);
        Ok(Self {
            inner: RefCell::new(db),
        })
    }

    /// Read data from the JSON file into memory.
    ///
    /// If the file doesn't exist, the default data is preserved.
    #[napi]
    pub fn read(&self) -> Result<()> {
        self.inner.borrow_mut().read().map_err(to_js_err)
    }

    /// Write the current in-memory data to the JSON file.
    #[napi]
    pub fn write(&self) -> Result<()> {
        self.inner.borrow().write().map_err(to_js_err)
    }

    /// Get the current data as a JavaScript object.
    ///
    /// A **copy**, not a live view — mutating it does not touch the database.
    #[napi(ts_return_type = "JsonValue")]
    pub fn get_data<'a>(&self, env: &'a Env) -> Result<Unknown<'a>> {
        json_to_js(env, &self.inner.borrow().data, 0)
    }

    /// Set the data from a JavaScript object.
    #[napi]
    pub fn set_data(
        &self,
        env: &Env,
        #[napi(ts_arg_type = "JsonValue")] data: Unknown<'_>,
    ) -> Result<()> {
        self.inner.borrow_mut().data = js_to_json(env, &data)?;
        Ok(())
    }

    /// Update the data using a JSON merge patch, then write to disk.
    ///
    /// The patch follows RFC 7396 semantics:
    /// - Object keys in the patch are merged into the existing data
    /// - `null` values in the patch delete the corresponding key
    /// - Non-object patches replace the entire data
    #[napi]
    pub fn update(
        &self,
        env: &Env,
        #[napi(ts_arg_type = "JsonValue")] patch: Unknown<'_>,
    ) -> Result<()> {
        let patch = js_to_json(env, &patch)?;
        let mut inner = self.inner.borrow_mut();
        // Apply to a copy first: a failed write used to leave the patch applied
        // in memory, so every later `write()` re-attempted it — and if the
        // patch was what made the write fail, the database was wedged with no
        // way to recover, since `data` is not exposed.
        let mut candidate = inner.data.clone();
        json_merge_patch(&mut candidate, &patch);
        let previous = std::mem::replace(&mut inner.data, candidate);
        match inner.write() {
            Ok(()) => Ok(()),
            Err(e) => {
                inner.data = previous;
                Err(to_js_err(e))
            }
        }
    }
}

/// Standalone function: read a JSON database file and return its contents.
#[napi(ts_return_type = "JsonValue")]
pub fn read_db<'a>(
    env: &'a Env,
    path: String,
    #[napi(ts_arg_type = "JsonValue")] default_data: Unknown<'_>,
) -> Result<Unknown<'a>> {
    let default_data = js_to_json(env, &default_data)?;
    let adapter = JSONFileSync::<serde_json::Value>::new(&path);
    let mut db = LowSync::new(adapter, default_data);
    db.read().map_err(to_js_err)?;
    json_to_js(env, &db.data, 0)
}

/// Standalone function: write data to a JSON database file.
#[napi]
pub fn write_db(
    env: &Env,
    path: String,
    #[napi(ts_arg_type = "JsonValue")] data: Unknown<'_>,
) -> Result<()> {
    let data = js_to_json(env, &data)?;
    let adapter = JSONFileSync::<serde_json::Value>::new(&path);
    adapter.write(&data).map_err(to_js_err)
}
