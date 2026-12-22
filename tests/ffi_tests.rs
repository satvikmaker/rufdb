//! Tests for the C FFI layer.
//!
//! This is the crate's riskiest code — raw pointers, `Box::into_raw` /
//! `from_raw` ownership transfer, and `CString::into_raw` handing an allocation
//! to the caller — and it is off by default, so a plain `cargo test` does not
//! even type-check it. Run with `--features ffi` (or `--all-features`).
#![cfg(feature = "ffi")]

use rufdb::ffi::{DbHandle, RufDbStatus, *};
use serde_json::Value;
use std::ffi::{CStr, CString};
use std::os::raw::c_char;

/// Take ownership of a string the FFI handed back, then free it the way a C
/// caller would.
fn take_string(s: *mut c_char) -> Option<String> {
    if s.is_null() {
        return None;
    }
    let owned = unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned();
    unsafe { rufdb_free_string(s) };
    Some(owned)
}

fn cstr(s: &str) -> CString {
    CString::new(s).unwrap()
}

/// Open a handle, run `body`, and always close it.
fn with_db(path: &str, default_json: &str, body: impl FnOnce(*mut DbHandle)) {
    let path_c = cstr(path);
    let default_c = cstr(default_json);
    let db = unsafe { rufdb_open(path_c.as_ptr(), default_c.as_ptr()) };
    assert!(!db.is_null(), "rufdb_open returned null");
    body(db);
    unsafe { rufdb_close(db) };
}

#[test]
fn full_lifecycle_open_write_read_close() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("ffi.json");
    let path_str = path.to_str().unwrap();

    with_db(path_str, r#"{"posts":[]}"#, |db| {
        // Default data is visible before anything is on disk.
        let data = take_string(unsafe { rufdb_get_data(db) }).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&data).unwrap(),
            serde_json::json!({"posts": []})
        );

        assert_eq!(
            unsafe { rufdb_set_data(db, cstr(r#"{"posts":[{"id":1}]}"#).as_ptr()) },
            0
        );
        assert_eq!(unsafe { rufdb_write(db) }, 0);
    });

    // A fresh handle sees what the first one persisted.
    with_db(path_str, "{}", |db| {
        assert_eq!(unsafe { rufdb_read(db) }, 0);
        let data = take_string(unsafe { rufdb_get_data(db) }).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&data).unwrap(),
            serde_json::json!({"posts": [{"id": 1}]})
        );
    });
}

#[test]
fn update_applies_a_merge_patch_and_persists() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("patch.json");
    let path_str = path.to_str().unwrap();

    with_db(path_str, r#"{"keep":1,"drop":2}"#, |db| {
        // null deletes a key; a nested object is created on the way down.
        let patch = cstr(r#"{"drop":null,"nested":{"a":{"b":3}}}"#);
        assert_eq!(unsafe { rufdb_update(db, patch.as_ptr()) }, 0);
    });

    let on_disk: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        on_disk,
        serde_json::json!({"keep": 1, "nested": {"a": {"b": 3}}})
    );
}

#[test]
fn null_pointers_are_rejected_without_crashing() {
    let null_db: *mut DbHandle = std::ptr::null_mut();

    // Every entry point tolerates a null handle.
    assert!(unsafe { rufdb_open(std::ptr::null(), cstr("{}").as_ptr()) }.is_null());
    assert!(unsafe { rufdb_open(cstr("/tmp/x.json").as_ptr(), std::ptr::null()) }.is_null());
    assert_eq!(unsafe { rufdb_read(null_db) }, -1);
    assert_eq!(unsafe { rufdb_write(null_db) }, -1);
    assert!(unsafe { rufdb_get_data(null_db) }.is_null());
    assert_eq!(unsafe { rufdb_set_data(null_db, cstr("{}").as_ptr()) }, -1);
    assert_eq!(unsafe { rufdb_update(null_db, cstr("{}").as_ptr()) }, -1);

    // And freeing/closing null is a no-op rather than a crash.
    unsafe { rufdb_free_string(std::ptr::null_mut()) };
    unsafe { rufdb_close(null_db) };
}

#[test]
fn invalid_json_is_rejected() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("invalid.json");
    let path_str = path.to_str().unwrap();

    // Bad default data means no handle at all.
    let handle = unsafe { rufdb_open(cstr(path_str).as_ptr(), cstr("{not json").as_ptr()) };
    assert!(handle.is_null());

    with_db(path_str, "{}", |db| {
        // Malformed JSON is distinguishable from a null argument: a C caller
        // can tell "your input was bad" from "the disk refused", instead of
        // getting -1 for both.
        const INVALID_JSON: i32 = RufDbStatus::InvalidJson as i32;
        const NULL_ARG: i32 = RufDbStatus::NullArgument as i32;

        assert_eq!(
            unsafe { rufdb_set_data(db, cstr("{not json").as_ptr()) },
            INVALID_JSON
        );
        assert_eq!(
            unsafe { rufdb_update(db, cstr("{not json").as_ptr()) },
            INVALID_JSON
        );
        assert_eq!(unsafe { rufdb_set_data(db, std::ptr::null()) }, NULL_ARG);
        assert_eq!(unsafe { rufdb_update(db, std::ptr::null()) }, NULL_ARG);
    });
}

#[test]
fn reading_a_corrupt_file_reports_failure() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("corrupt.json");
    std::fs::write(&path, "{definitely not json").unwrap();

    with_db(path.to_str().unwrap(), "{}", |db| {
        assert_eq!(
            unsafe { rufdb_read(db) },
            RufDbStatus::InvalidJson as i32,
            "a corrupt file is bad data, not an I/O failure"
        );
    });
}

#[test]
fn unicode_survives_the_cstring_round_trip() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("unicode.json");

    with_db(path.to_str().unwrap(), "{}", |db| {
        let payload = r#"{"greeting":"héllo 世界 🦀","escaped":"line\nbreak\ttab"}"#;
        assert_eq!(unsafe { rufdb_set_data(db, cstr(payload).as_ptr()) }, 0);

        let data = take_string(unsafe { rufdb_get_data(db) }).unwrap();
        let parsed: Value = serde_json::from_str(&data).unwrap();
        assert_eq!(parsed["greeting"], "héllo 世界 🦀");
        assert_eq!(parsed["escaped"], "line\nbreak\ttab");
    });
}

/// Whatever `rufdb_get_data` emits, `rufdb_set_data` must accept.
///
/// The storage layer parses without `serde_json`'s 128-level cap, so the FFI
/// has to as well — otherwise it rejects documents the same database just
/// handed out, and a C caller cannot round-trip its own data.
#[test]
fn deeply_nested_json_survives_the_c_boundary() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("deep.json");

    let depth = 118;
    let mut deep = String::new();
    for _ in 0..depth {
        deep.push_str(r#"{"a":"#);
    }
    deep.push('1');
    for _ in 0..depth {
        deep.push('}');
    }

    with_db(path.to_str().unwrap(), "{}", |db| {
        assert_eq!(
            unsafe { rufdb_set_data(db, cstr(&deep).as_ptr()) },
            0,
            "the C API rejected a {depth}-deep document"
        );
        assert_eq!(unsafe { rufdb_write(db) }, 0);

        // And it survives a full write / read / emit / re-ingest cycle.
        assert_eq!(unsafe { rufdb_read(db) }, 0);
        let emitted = take_string(unsafe { rufdb_get_data(db) }).unwrap();
        assert_eq!(
            unsafe { rufdb_set_data(db, cstr(&emitted).as_ptr()) },
            0,
            "the C API would not re-ingest its own output"
        );
    });
}

/// Repeated open/close exercises the `Box::into_raw`/`from_raw` handoff. Run
/// under Miri or ASan to make this meaningful about leaks and use-after-free.
#[test]
fn repeated_open_and_close_is_balanced() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("churn.json");
    let path_str = path.to_str().unwrap();

    for i in 0..100 {
        with_db(path_str, "{}", |db| {
            let payload = cstr(&format!(r#"{{"i":{i}}}"#));
            assert_eq!(unsafe { rufdb_set_data(db, payload.as_ptr()) }, 0);
            assert_eq!(unsafe { rufdb_write(db) }, 0);
            // Take and free a string on every iteration too.
            assert!(take_string(unsafe { rufdb_get_data(db) }).is_some());
        });
    }
}

/// The point of the status codes: a C caller can act on the failure. All of
/// these used to be an undifferentiated `-1`.
#[test]
fn failures_are_distinguishable_and_explained() {
    let dir = tempfile::TempDir::new().unwrap();

    // An I/O failure — the target is a directory.
    let occupied = dir.path().join("occupied");
    std::fs::create_dir(&occupied).unwrap();
    with_db(occupied.to_str().unwrap(), "{}", |db| {
        assert_eq!(unsafe { rufdb_write(db) }, RufDbStatus::Io as i32);
        let detail = unsafe { CStr::from_ptr(rufdb_last_error()) }
            .to_string_lossy()
            .into_owned();
        assert!(
            detail.contains(occupied.to_str().unwrap()),
            "last_error should name the file: {detail}"
        );
    });

    // Bad data — a different code entirely.
    let fine = dir.path().join("fine.json");
    with_db(fine.to_str().unwrap(), "{}", |db| {
        assert_eq!(
            unsafe { rufdb_set_data(db, cstr("{nope").as_ptr()) },
            RufDbStatus::InvalidJson as i32
        );
        // Success clears the record, so a stale message cannot be mistaken for
        // a fresh failure.
        assert_eq!(unsafe { rufdb_write(db) }, RufDbStatus::Ok as i32);
        assert!(unsafe { rufdb_last_error() }.is_null());
    });

    // Every code renders, including one that is not a known variant.
    for code in [0, -1, -2, -3, -4, -5, -6, -99] {
        let text = unsafe { CStr::from_ptr(rufdb_status_str(code)) };
        assert!(!text.to_bytes().is_empty(), "status {code} has no text");
    }
}

/// `rufdb_last_error` follows the `errno` convention: the void entry points do
/// not touch it, so its documented contract is about the last *fallible* call.
#[test]
fn last_error_is_scoped_to_fallible_calls() {
    let dir = tempfile::TempDir::new().unwrap();
    let occupied = dir.path().join("occupied");
    std::fs::create_dir(&occupied).unwrap();

    with_db(occupied.to_str().unwrap(), "{}", |db| {
        assert_ne!(unsafe { rufdb_write(db) }, RufDbStatus::Ok as i32);
        assert!(
            !unsafe { rufdb_last_error() }.is_null(),
            "failure must record"
        );

        // A void call leaves the record alone — that is the documented model.
        unsafe { rufdb_free_string(std::ptr::null_mut()) };
        assert!(
            !unsafe { rufdb_last_error() }.is_null(),
            "a void call must not silently clear the record"
        );

        // A later fallible call replaces the record with its own outcome.
        assert_eq!(
            unsafe { rufdb_read(db) },
            RufDbStatus::Io as i32,
            "reading a directory is an I/O failure"
        );
    });

    // And a fallible call that succeeds clears it.
    let fresh = dir.path().join("fresh.json");
    with_db(fresh.to_str().unwrap(), "{}", |db| {
        assert_eq!(unsafe { rufdb_write(db) }, RufDbStatus::Ok as i32);
        assert!(
            unsafe { rufdb_last_error() }.is_null(),
            "success must clear the record"
        );
    });
}
