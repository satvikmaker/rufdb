use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::adapters::browser::{StorageBackend, WebStorage};
use crate::core::low::LowSync;
use crate::error::RufDbError;

/// Sync preset for localStorage-like storage — equivalent to lowdb's
/// `LocalStoragePreset<Data>`.
///
/// Creates a `LowSync<T>` backed by the provided `StorageBackend`,
/// reads existing data from the store (or keeps default), and returns
/// a ready-to-use database.
///
/// # Example
///
/// `StorageBackend` is yours to implement — wrap `web_sys::Storage` on wasm, or
/// any key-value store natively:
/// ```
/// use rufdb::adapters::browser::StorageBackend;
/// use rufdb::presets::local_storage_preset;
/// use serde::{Deserialize, Serialize};
/// use std::collections::HashMap;
/// use std::sync::RwLock;
///
/// struct HashMapStorage(RwLock<HashMap<String, String>>);
///
/// impl StorageBackend for HashMapStorage {
///     fn get_item(&self, key: &str) -> Option<String> {
///         self.0.read().unwrap().get(key).cloned()
///     }
///     fn set_item(&self, key: &str, value: &str) {
///         self.0.write().unwrap().insert(key.to_string(), value.to_string());
///     }
/// }
///
/// #[derive(Serialize, Deserialize, Clone, Default)]
/// struct Data { count: u32 }
///
/// # fn main() -> Result<(), rufdb::RufDbError> {
/// let storage = HashMapStorage(RwLock::new(HashMap::new()));
/// let mut db = local_storage_preset("db", Data::default(), storage)?;
/// db.update(|d| d.count += 1)?;
/// assert_eq!(db.data.count, 1);
/// # Ok(())
/// # }
/// ```
pub fn local_storage_preset<T, S>(
    key: impl Into<String>,
    default_data: T,
    storage: S,
) -> Result<LowSync<T, WebStorage<T>>, RufDbError>
where
    T: Serialize + DeserializeOwned + Clone,
    S: StorageBackend + 'static,
{
    let adapter = WebStorage::new(key, storage);
    let mut db = LowSync::new(adapter, default_data);
    db.read()?;
    Ok(db)
}

/// Sync preset for sessionStorage-like storage — equivalent to lowdb's
/// `SessionStoragePreset<Data>`.
///
/// Same as `local_storage_preset` but intended for ephemeral storage.
pub fn session_storage_preset<T, S>(
    key: impl Into<String>,
    default_data: T,
    storage: S,
) -> Result<LowSync<T, WebStorage<T>>, RufDbError>
where
    T: Serialize + DeserializeOwned + Clone,
    S: StorageBackend + 'static,
{
    let adapter = WebStorage::new(key, storage);
    let mut db = LowSync::new(adapter, default_data);
    db.read()?;
    Ok(db)
}
