//! Pins the intentional divergences from lowdb recorded in `DIFFERENCES.md`,
//! so the document cannot drift away from the code.
//!
//! The first three are truthiness fixes, each a place where a plausible
//! "simplifying" refactor would quietly reintroduce lowdb's bug with the suite
//! still green. They use non-object `T` on purpose: the object-shaped test data
//! used elsewhere cannot express a "falsy" value, so it cannot exercise any of
//! this. The depth bound is pinned in `durability_tests.rs`, where the rest
//! of the I/O guarantees live.

use rufdb::adapters::{JSONFileSync, MemorySync};
use rufdb::{LowSync, SyncAdapter};
use tempfile::TempDir;

/// Divergence 1: `read()` discards only `None`, never a merely falsy value.
///
/// lowdb's `if (data) this.data = data` throws away `0`, `""` and `false`,
/// leaving the default in place.
#[test]
fn read_adopts_falsy_stored_values_instead_of_discarding_them() {
    let dir = TempDir::new().unwrap();

    // Zero
    let path = dir.path().join("zero.json");
    JSONFileSync::<i64>::new(&path).write(&0).unwrap();
    let mut db = LowSync::new(JSONFileSync::<i64>::new(&path), 99);
    db.read().unwrap();
    assert_eq!(db.data, 0, "stored 0 was discarded as falsy");

    // Empty string
    let path = dir.path().join("empty.json");
    JSONFileSync::<String>::new(&path)
        .write(&String::new())
        .unwrap();
    let mut db = LowSync::new(JSONFileSync::<String>::new(&path), "default".to_string());
    db.read().unwrap();
    assert_eq!(db.data, "", "stored empty string was discarded as falsy");

    // False
    let path = dir.path().join("false.json");
    JSONFileSync::<bool>::new(&path).write(&false).unwrap();
    let mut db = LowSync::new(JSONFileSync::<bool>::new(&path), true);
    db.read().unwrap();
    assert!(!db.data, "stored false was discarded as falsy");
}

/// Divergence 2: `write()` always writes.
///
/// lowdb guards with `if (this.data)`, so a database holding `0`, `""` or
/// `false` silently never persists.
#[test]
fn write_persists_falsy_data_rather_than_skipping_it() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("falsy.json");

    let mut db = LowSync::new(JSONFileSync::<i64>::new(&path), 42);
    db.data = 0;
    db.write().unwrap();

    assert!(path.exists(), "write() skipped a falsy value entirely");
    let reopened = JSONFileSync::<i64>::new(&path).read().unwrap();
    assert_eq!(reopened, Some(0), "falsy data did not reach disk");
}

/// Divergence 3: `MemorySync::read()` round-trips falsy values unchanged.
///
/// lowdb's `MemorySync` returns `this.data || null`, converting every falsy
/// stored value into `null`.
#[test]
fn memory_sync_round_trips_falsy_values_without_nulling_them() {
    let zero = MemorySync::<i64>::new();
    zero.write(&0).unwrap();
    assert_eq!(zero.read().unwrap(), Some(0), "0 became None");

    let empty = MemorySync::<String>::new();
    empty.write(&String::new()).unwrap();
    assert_eq!(
        empty.read().unwrap(),
        Some(String::new()),
        "empty string became None"
    );

    let flag = MemorySync::<bool>::new();
    flag.write(&false).unwrap();
    assert_eq!(flag.read().unwrap(), Some(false), "false became None");

    // And an untouched adapter is still genuinely empty — the distinction the
    // whole `Option` design exists to preserve.
    assert_eq!(MemorySync::<i64>::new().read().unwrap(), None);
}

/// Divergence 4: writing creates missing parent directories.
///
/// lowdb's `writeFile` throws `ENOENT` here. Creating them keeps
/// `json_file_preset("data/db.json", ..)` working on a fresh checkout, and the
/// write stays atomic — the staging file is created *after* the directory is.
#[test]
fn writing_creates_missing_parent_directories() {
    let dir = TempDir::new().unwrap();
    let nested = dir.path().join("a").join("b").join("c").join("db.json");

    JSONFileSync::<i64>::new(&nested)
        .write(&7)
        .expect("write should create the missing parents");

    assert_eq!(JSONFileSync::<i64>::new(&nested).read().unwrap(), Some(7));
    // Only the database file is left behind; staging files are transient.
    let leftovers: Vec<_> = std::fs::read_dir(nested.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(leftovers, ["db.json"], "staging file was left behind");
}

/// Object keys are written in sorted order, not insertion order.
///
/// This is the divergence most exposed to silent drift: any crate anywhere in
/// the dependency graph can turn on `serde_json/preserve_order`, and because
/// features unify, that would flip this behaviour with every other test still
/// green. It would also quietly redefine `Map::remove` as a *swap*-remove,
/// scrambling the survivors on every merge-patch deletion — which is the whole
/// reason the feature is deliberately not enabled.
#[test]
fn object_keys_are_written_in_sorted_order() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("order.json");

    let value: serde_json::Value =
        serde_json::from_str(r#"{"zebra":1,"apple":2,"mango":3,"10":"x","2":"y"}"#).unwrap();
    JSONFileSync::<serde_json::Value>::new(&path)
        .write(&value)
        .unwrap();

    let text = std::fs::read_to_string(&path).unwrap();
    let order: Vec<&str> = text
        .lines()
        .filter_map(|line| line.trim().split('"').nth(1))
        .collect();
    // Byte order, so "10" sorts before "2". V8 would give 2, 10, zebra, apple,
    // mango — integer-like keys first in numeric order, then insertion order.
    assert_eq!(order, ["10", "2", "apple", "mango", "zebra"]);
}
