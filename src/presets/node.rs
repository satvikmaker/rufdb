use std::path::Path;

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::adapters::memory::MemorySync;
use crate::core::adapter::SyncAdapter;
use crate::core::low::LowSync;
use crate::error::RufDbError;

#[cfg(feature = "async")]
use crate::adapters::JSONFile;
use crate::adapters::JSONFileSync;

#[cfg(feature = "async")]
use crate::adapters::memory::Memory;
#[cfg(feature = "async")]
use crate::core::adapter::Adapter;
#[cfg(feature = "async")]
use crate::core::low::Low;

/// Check whether we're running in a test environment.
///
/// Mirrors lowdb's `process.env.NODE_ENV === 'test'` behavior: when
/// `RUFDB_TEST_MODE` is `"1"` or `"true"` (case-insensitive), the `_auto`
/// presets use in-memory adapters instead of touching the filesystem.
///
/// The environment variable is the *only* signal. There is deliberately no
/// `cfg!(test)` fallback: presets are generally called from integration tests
/// and downstream crates, where `cfg(test)` is not set for this crate anyway,
/// so such a check would fire almost nowhere it was wanted.
fn is_test_env() -> bool {
    match std::env::var("RUFDB_TEST_MODE") {
        Ok(val) => val == "1" || val.eq_ignore_ascii_case("true"),
        Err(_) => false,
    }
}

/// Async preset — equivalent to lowdb's `JSONFilePreset<Data>`.
///
/// Creates a `Low<T>` with a `JSONFile<T>` adapter, reads existing data
/// from disk (or keeps default), and returns a ready-to-use database.
///
/// For automatic test-mode switching (using in-memory adapters when
/// `RUFDB_TEST_MODE=1`), use [`json_file_preset_auto`] instead.
///
/// # Example
/// ```
/// use rufdb::presets::json_file_preset;
/// use serde::{Serialize, Deserialize};
///
/// #[derive(Serialize, Deserialize, Clone, Default)]
/// struct Db { posts: Vec<String> }
///
/// # async fn example() -> Result<(), rufdb::RufDbError> {
/// let mut db = json_file_preset("db.json", Db::default()).await?;
/// db.data.posts.push("hello".into());
/// db.write().await?;
/// # Ok(())
/// # }
/// ```
#[cfg(feature = "async")]
pub async fn json_file_preset<T, P>(
    filename: P,
    default_data: T,
) -> Result<Low<T, JSONFile<T>>, RufDbError>
where
    T: Serialize + DeserializeOwned + Send + Sync + Clone + 'static,
    P: AsRef<Path>,
{
    let adapter = JSONFile::new(filename);
    let mut db = Low::new(adapter, default_data);
    db.read().await?;
    Ok(db)
}

/// Async preset that auto-switches to memory in test mode.
///
/// Returns a type-erased `Low` so it can hold either a JSONFile or Memory
/// adapter. Use this when you want the `RUFDB_TEST_MODE` auto-switch.
#[cfg(feature = "async")]
pub async fn json_file_preset_auto<T, P>(
    filename: P,
    default_data: T,
) -> Result<Low<T, Box<dyn Adapter<T>>>, RufDbError>
where
    T: Serialize + DeserializeOwned + Send + Sync + Clone + 'static,
    P: AsRef<Path>,
{
    let adapter: Box<dyn Adapter<T>> = if is_test_env() {
        Box::new(Memory::new())
    } else {
        Box::new(JSONFile::new(filename))
    };
    let mut db = Low::new(adapter, default_data);
    db.read().await?;
    Ok(db)
}

/// Sync preset — equivalent to lowdb's `JSONFileSyncPreset<Data>`.
///
/// Creates a `LowSync<T>` with a `JSONFileSync<T>` adapter, reads existing
/// data from disk (or keeps default), and returns a ready-to-use database.
pub fn json_file_sync_preset<T, P>(
    filename: P,
    default_data: T,
) -> Result<LowSync<T, JSONFileSync<T>>, RufDbError>
where
    T: Serialize + DeserializeOwned + Clone,
    P: AsRef<Path>,
{
    let adapter = JSONFileSync::new(filename);
    let mut db = LowSync::new(adapter, default_data);
    db.read()?;
    Ok(db)
}

/// Sync preset that auto-switches to memory in test mode.
///
/// Returns a type-erased `LowSync` so it can hold either a JSONFileSync
/// or MemorySync adapter. Use this when you want the `RUFDB_TEST_MODE`
/// auto-switch, matching lowdb's `NODE_ENV=test` behavior.
pub fn json_file_sync_preset_auto<T, P>(
    filename: P,
    default_data: T,
) -> Result<LowSync<T, Box<dyn SyncAdapter<T>>>, RufDbError>
where
    T: Serialize + DeserializeOwned + Send + Sync + Clone + 'static,
    P: AsRef<Path>,
{
    let adapter: Box<dyn SyncAdapter<T>> = if is_test_env() {
        Box::new(MemorySync::new())
    } else {
        Box::new(JSONFileSync::new(filename))
    };
    let mut db = LowSync::new(adapter, default_data);
    db.read()?;
    Ok(db)
}
