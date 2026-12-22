//! Tests for the `_auto` preset variants, which switch to in-memory adapters
//! when `RUFDB_TEST_MODE` is set — matching lowdb's `NODE_ENV=test`.
use rufdb::presets::json_file_sync_preset_auto;
use serde::{Deserialize, Serialize};
use std::sync::{Mutex, MutexGuard};
use tempfile::TempDir;

#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
struct Db {
    items: Vec<String>,
}

/// Global mutex to serialize tests that modify environment variables.
///
/// As of edition 2024 `set_var`/`remove_var` are `unsafe`, because mutating the
/// process environment races with any concurrent reader. Holding this lock for
/// the whole test body is what makes those calls sound here: no other test in
/// this binary can touch the environment at the same time.
static ENV_MUTEX: Mutex<()> = Mutex::new(());

/// RAII guard that owns exclusive access to `RUFDB_TEST_MODE`.
///
/// Acquiring it clears the variable, and dropping it clears the variable again,
/// so a panicking test cannot leak test-mode into the tests that follow.
struct EnvGuard(#[allow(dead_code)] MutexGuard<'static, ()>);

impl EnvGuard {
    fn acquire() -> Self {
        // A poisoned lock only means some earlier test panicked. The guarded
        // state is still consistent — `Drop` restored it — so recover and go on.
        let guard = ENV_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
        let this = Self(guard);
        this.clear();
        this
    }

    fn set(&self, value: &str) {
        // SAFETY: `ENV_MUTEX` is held for as long as `self` lives, so no other
        // test in this binary reads or writes the environment concurrently.
        unsafe { std::env::set_var("RUFDB_TEST_MODE", value) };
    }

    fn clear(&self) {
        // SAFETY: as above — `ENV_MUTEX` is held for the lifetime of `self`.
        unsafe { std::env::remove_var("RUFDB_TEST_MODE") };
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        self.clear();
    }
}

#[test]
fn sync_preset_auto_uses_file_by_default() {
    let _env = EnvGuard::acquire();

    let dir = TempDir::new().unwrap();
    let path = dir.path().join("auto.json");

    let mut db = json_file_sync_preset_auto(&path, Db::default()).unwrap();
    db.update(|d| d.items.push("persisted".into())).unwrap();

    assert!(path.exists(), "File should exist after writing data");

    let db2 = json_file_sync_preset_auto(&path, Db::default()).unwrap();
    assert_eq!(db2.data.items, vec!["persisted".to_string()]);
}

#[test]
fn sync_preset_auto_uses_memory_in_test_mode() {
    let env = EnvGuard::acquire();
    env.set("1");

    let dir = TempDir::new().unwrap();
    let path = dir.path().join("auto_test.json");

    let mut db = json_file_sync_preset_auto(&path, Db::default()).unwrap();
    db.update(|d| d.items.push("in-memory".into())).unwrap();

    assert!(!path.exists(), "test mode must not touch the filesystem");
}

#[test]
fn sync_preset_auto_test_mode_accepts_true_string() {
    let env = EnvGuard::acquire();
    env.set("true");

    let dir = TempDir::new().unwrap();
    let path = dir.path().join("auto_true.json");

    let mut db = json_file_sync_preset_auto(&path, Db::default()).unwrap();
    db.update(|d| d.items.push("test".into())).unwrap();

    assert!(!path.exists(), "test mode must not touch the filesystem");
}

#[cfg(feature = "async")]
#[tokio::test]
async fn async_preset_auto_uses_memory_in_test_mode() {
    let env = EnvGuard::acquire();
    env.set("1");

    use rufdb::presets::json_file_preset_auto;

    let dir = TempDir::new().unwrap();
    let path = dir.path().join("async_auto.json");

    let mut db = json_file_preset_auto(&path, Db::default()).await.unwrap();
    db.update(|d| d.items.push("async in-memory".into()))
        .await
        .unwrap();

    assert!(!path.exists(), "test mode must not touch the filesystem");
}
