use std::marker::PhantomData;

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::adapter::SyncAdapter;
use crate::error::Error;
use crate::json;

/// A string-to-string store, shaped like the browser's `Storage`.
///
/// Implement it for a type of yours that wraps `web_sys::Storage` on wasm, or
/// any other key-value store.
pub trait StorageBackend {
    fn get_item(&self, key: &str) -> Result<Option<String>, Error>;
    /// Can fail, as the browser's does when its quota is used up.
    fn set_item(&self, key: &str, value: &str) -> Result<(), Error>;
}

/// Keeps the data as compact JSON under one key of a [`StorageBackend`].
///
/// ```
/// use std::cell::RefCell;
/// use std::collections::HashMap;
///
/// use rufdb::adapters::{StorageBackend, WebStorage};
/// use rufdb::{Error, LowSync};
///
/// #[derive(Default)]
/// struct Map(RefCell<HashMap<String, String>>);
///
/// impl StorageBackend for Map {
///     fn get_item(&self, key: &str) -> Result<Option<String>, Error> {
///         Ok(self.0.borrow().get(key).cloned())
///     }
///     fn set_item(&self, key: &str, value: &str) -> Result<(), Error> {
///         self.0.borrow_mut().insert(key.into(), value.into());
///         Ok(())
///     }
/// }
///
/// # fn main() -> Result<(), Error> {
/// let mut db = LowSync::new(WebStorage::new("prefs", Map::default()), vec![1]);
/// db.update(|v| v.push(2))?;
/// assert_eq!(db.adapter.backend().get_item("prefs")?.unwrap(), "[1,2]");
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct WebStorage<T, S> {
    key: String,
    backend: S,
    // `fn(T) -> T`: only text is stored, so `T` should not decide whether the
    // adapter is `Send`.
    _data: PhantomData<fn(T) -> T>,
}

impl<T, S: StorageBackend> WebStorage<T, S> {
    pub fn new(key: impl Into<String>, backend: S) -> Self {
        Self {
            key: key.into(),
            backend,
            _data: PhantomData,
        }
    }

    pub fn backend(&self) -> &S {
        &self.backend
    }
}

impl<T: Serialize + DeserializeOwned, S: StorageBackend> SyncAdapter<T> for WebStorage<T, S> {
    fn read(&self) -> Result<Option<T>, Error> {
        self.backend
            .get_item(&self.key)?
            .map(|text| json::parse(&text))
            .transpose()
    }

    fn write(&self, data: &T) -> Result<(), Error> {
        self.backend.set_item(&self.key, &json::to_compact(data)?)
    }
}
