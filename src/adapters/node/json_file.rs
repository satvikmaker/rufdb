use std::path::Path;

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::adapters::{check_depth, parse_json};
use crate::core::adapter::SyncAdapter;
use crate::error::RufDbError;

use super::data_file::DataFileSync;

#[cfg(feature = "async")]
use super::data_file::DataFile;
#[cfg(feature = "async")]
use crate::core::adapter::{Adapter, AdapterFuture};

/// Pretty-print with a 2-space indent, matching lowdb's
/// `JSON.stringify(data, null, 2)`. Both flavours must agree on this.
fn stringify_json<T: Serialize>(data: &T) -> Result<String, RufDbError> {
    let text = serde_json::to_string_pretty(data).map_err(RufDbError::from)?;
    // Refuse to write what we would refuse to read back.
    //
    // This bounds what reaches storage; it cannot bound `serde_json`'s own
    // recursion while serializing, which has already happened by the time the
    // check runs. A caller who has built a value thousands of levels deep in
    // memory can still overflow the stack inside `to_string*` — and inside that
    // value's `Drop`. Both are inherent to `serde_json::Value` being a
    // recursive type. The guarantee that matters holds: nothing arriving from
    // *outside* — a file, a C string, a JS or Python object — is ever parsed
    // unbounded.
    check_depth(&text)?;
    Ok(text)
}

/// Async JSON file adapter — equivalent to lowdb's `JSONFile<T>`.
///
/// Extends `DataFile<T>` with `serde_json` for parsing and pretty-printing
/// (2-space indent, matching lowdb's `JSON.stringify(data, null, 2)`).
///
/// # Example
/// ```
/// use rufdb::adapters::JSONFile;
/// use serde::{Serialize, Deserialize};
///
/// #[derive(Serialize, Deserialize, Clone)]
/// struct Db { posts: Vec<String> }
///
/// let adapter = JSONFile::<Db>::new("db.json");
/// ```
#[cfg(feature = "async")]
pub struct JSONFile<T>
where
    T: Serialize + DeserializeOwned + Send + Sync,
{
    inner: DataFile<T>,
}

#[cfg(feature = "async")]
impl<T> JSONFile<T>
where
    T: Serialize + DeserializeOwned + Send + Sync,
{
    pub fn new<P: AsRef<Path>>(filename: P) -> Self {
        Self {
            inner: DataFile::new(
                filename,
                |s: &str| parse_json(s),
                |data: &T| stringify_json(data),
            ),
        }
    }
}

#[cfg(feature = "async")]
impl<T> Adapter<T> for JSONFile<T>
where
    T: Serialize + DeserializeOwned + Send + Sync,
{
    fn read(&self) -> AdapterFuture<'_, Option<T>> {
        self.inner.read()
    }

    fn write(&self, data: &T) -> AdapterFuture<'_, ()> {
        self.inner.write(data)
    }
}

/// Synchronous JSON file adapter — equivalent to lowdb's `JSONFileSync<T>`.
pub struct JSONFileSync<T>
where
    T: Serialize + DeserializeOwned,
{
    inner: DataFileSync<T>,
}

impl<T> JSONFileSync<T>
where
    T: Serialize + DeserializeOwned,
{
    pub fn new<P: AsRef<Path>>(filename: P) -> Self {
        Self {
            inner: DataFileSync::new(
                filename,
                |s: &str| parse_json(s),
                |data: &T| stringify_json(data),
            ),
        }
    }
}

impl<T> SyncAdapter<T> for JSONFileSync<T>
where
    T: Serialize + DeserializeOwned,
{
    fn read(&self) -> Result<Option<T>, RufDbError> {
        self.inner.read()
    }

    fn write(&self, data: &T) -> Result<(), RufDbError> {
        self.inner.write(data)
    }
}
