//! `RufDB`, `RufDBSync`, `open` and the adapters that are not files.

use rufdb::adapters::{JsonFileSync, Memory, MemorySync, StorageBackend, WebStorage};
use rufdb::{Adapter, Error, RufDB, RufDBSync, SyncAdapter};
use serde::{Deserialize, Serialize};
use tempfile::tempdir;

#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
struct Data {
    posts: Vec<String>,
}

#[test]
fn open_reads_what_was_written_and_creates_nothing_itself() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("db.json");

    let mut db = rufdb::open(&path, Data::default()).unwrap();
    assert_eq!(db.data, Data::default());
    assert!(!path.exists());

    db.update(|d| d.posts.push("a".into())).unwrap();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "{\n  \"posts\": [\n    \"a\"\n  ]\n}"
    );
    assert_eq!(rufdb::open(&path, Data::default()).unwrap().data, db.data);
}

#[cfg(feature = "async")]
#[tokio::test]
async fn open_async_reads_what_was_written() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("db.json");
    let mut db = rufdb::open_async(&path, Data::default()).await.unwrap();
    db.update(|d| d.posts.push("a".into())).await.unwrap();
    assert_eq!(rufdb::open(&path, Data::default()).unwrap().data, db.data);
}

#[test]
fn read_drops_changes_that_were_not_written() {
    let mut db = RufDBSync::new(MemorySync::new(), 1);
    db.data = 2;
    db.read().unwrap();
    assert_eq!(db.data, 2, "nothing stored yet, so nothing to load");

    db.write().unwrap();
    db.data = 3;
    db.read().unwrap();
    assert_eq!(db.data, 2);
}

/// lowdb 7 takes `0`, `""` and `false` for "no data".
#[test]
fn falsy_data_is_stored_like_any_other() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("db.json");
    RufDBSync::new(JsonFileSync::new(&path), 0).write().unwrap();
    assert_eq!(rufdb::open(&path, 7).unwrap().data, 0);
}

#[test]
fn a_transaction_starts_from_what_is_stored_and_returns_a_value() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("db.json");
    let mut stale = rufdb::open(&path, 0).unwrap();
    rufdb::open(&path, 10).unwrap().write().unwrap();

    let result = stale.transaction(|n| {
        *n += 1;
        Ok(*n * 2)
    });
    assert_eq!(result.unwrap(), 22);
    assert_eq!(stale.data, 11);
    assert_eq!(rufdb::open(&path, 0).unwrap().data, 11);
}

#[test]
fn a_failed_transaction_changes_nothing() {
    let mut db = RufDBSync::new(MemorySync::new(), vec![1]);
    for stored in [None, Some(vec![1])] {
        let result: Result<(), Error> = db.transaction(|v| {
            v.push(2);
            Err(Error::custom("no"))
        });
        assert_eq!(result.unwrap_err().to_string(), "no");
        assert_eq!(db.data, [1]);
        assert_eq!(db.adapter.read().unwrap(), stored);
        db.write().unwrap();
    }
}

/// Refuses every write.
struct Full;

impl SyncAdapter<i32> for Full {
    fn read(&self) -> Result<Option<i32>, Error> {
        Ok(None)
    }
    fn write(&self, _: &i32) -> Result<(), Error> {
        Err(Error::custom("full"))
    }
}

impl Adapter<i32> for Full {
    async fn read(&self) -> Result<Option<i32>, Error> {
        Ok(None)
    }
    async fn write(&self, _: &i32) -> Result<(), Error> {
        Err(Error::custom("full"))
    }
}

fn increment(n: &mut i32) -> Result<i32, Error> {
    *n += 1;
    Ok(*n)
}

#[test]
fn when_storing_fails_update_keeps_the_change_and_transaction_does_not() {
    let mut db = RufDBSync::new(Full, 0);
    db.transaction(increment).unwrap_err();
    assert_eq!(db.data, 0);
    db.update(|n| *n += 1).unwrap_err();
    assert_eq!(db.data, 1);
}

#[tokio::test]
async fn the_async_database_behaves_the_same() {
    let mut db = RufDB::new(Memory::new(), 1);
    db.read().await.unwrap();
    db.update(|n| *n += 1).await.unwrap();
    db.data = 99;
    assert_eq!(db.transaction(increment).await.unwrap(), 3);
    let fail = |n: &mut i32| {
        *n = 99;
        Err::<(), _>(Error::custom("no"))
    };
    db.transaction(fail).await.unwrap_err();
    assert_eq!(db.data, 3);
    assert_eq!(db.adapter.read().await.unwrap(), Some(3));

    let mut full = RufDB::new(Full, 0);
    full.transaction(increment).await.unwrap_err();
    assert_eq!(full.data, 0);
    full.update(|n| *n += 1).await.unwrap_err();
    assert_eq!(full.data, 1);
}

/// So that a type of yours with a database in it can derive `Debug`.
#[test]
fn databases_can_be_printed() {
    let db = RufDBSync::new(JsonFileSync::new("db.json"), vec![1]);
    let text = format!("{db:?}");
    assert!(text.contains("db.json") && text.contains("[1]"), "{text}");
}

/// A browser's storage when its quota is used up.
struct FullStorage;

impl StorageBackend for FullStorage {
    fn get_item(&self, _: &str) -> Result<Option<String>, Error> {
        Ok(None)
    }
    fn set_item(&self, _: &str, _: &str) -> Result<(), Error> {
        Err(Error::custom("QuotaExceededError"))
    }
}

#[test]
fn a_write_that_the_storage_refuses_is_an_error() {
    let mut db = RufDBSync::new(WebStorage::new("key", FullStorage), 1);
    db.read().unwrap();
    assert_eq!(db.write().unwrap_err().to_string(), "QuotaExceededError");
}

/// `Clone` is somebody else's code, and runs while the slot is locked.
#[test]
fn memory_outlives_a_panic_in_clone() {
    #[derive(Debug, PartialEq)]
    struct Fragile(bool);
    impl Clone for Fragile {
        fn clone(&self) -> Self {
            PANIC.with(|panic| assert!(!panic.get(), "no copies today"));
            Self(self.0)
        }
    }
    thread_local!(static PANIC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

    let memory = MemorySync::new();
    memory.write(&Fragile(true)).unwrap();
    PANIC.set(true);
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| memory.read())).unwrap_err();
    PANIC.set(false);
    assert_eq!(memory.read().unwrap(), Some(Fragile(true)));
}

#[test]
fn an_adapter_can_be_chosen_at_run_time() {
    let dir = tempdir().unwrap();
    let adapters: [Box<dyn SyncAdapter<i32> + Send>; 2] = [
        Box::new(MemorySync::new()),
        Box::new(JsonFileSync::new(dir.path().join("db.json"))),
    ];
    for adapter in adapters {
        let mut db = RufDBSync::new(adapter, 0);
        db.transaction(increment).unwrap();
        assert_eq!(db.adapter.read().unwrap(), Some(1));
    }
    let lock = dir.path().join(".db.json.lock");
    assert!(lock.exists(), "the transaction did not lock the file");
}
