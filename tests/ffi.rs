//! The C API, called the way C calls it.

use std::ffi::{CStr, CString};
use std::ptr::{null, null_mut};
use std::thread;

use rufdb::ffi::*;
use tempfile::{TempDir, tempdir};

fn c(text: &str) -> CString {
    CString::new(text).unwrap()
}

fn last_error() -> Option<String> {
    let error = rufdb_last_error();
    (!error.is_null()).then(|| unsafe { CStr::from_ptr(error) }.to_str().unwrap().into())
}

/// A database in a temporary directory, closed at the end.
struct Handle {
    db: *mut Db,
    path: CString,
    _directory: TempDir,
}

impl Handle {
    fn open(default: &str) -> Self {
        let directory = tempdir().unwrap();
        let path = c(directory.path().join("db.json").to_str().unwrap());
        let db = unsafe { rufdb_open(path.as_ptr(), c(default).as_ptr()) };
        assert!(!db.is_null(), "{:?}", last_error());
        Self {
            db,
            path,
            _directory: directory,
        }
    }

    fn data(&self) -> String {
        unsafe {
            let json = rufdb_get_data(self.db);
            let text = CStr::from_ptr(json).to_str().unwrap().to_owned();
            rufdb_free_string(json);
            text.split_whitespace().collect()
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { rufdb_close(self.db) };
    }
}

const OK: Status = Status::Ok;

#[test]
fn numbers_keep_every_digit() {
    let json = r#"{"id":99999999999999999999999,"price":1.10}"#;
    assert_eq!(Handle::open(json).data(), json);
}

#[test]
fn a_whole_session() {
    let handle = Handle::open(r#"{"b":1,"a":"é"}"#);
    assert_eq!(handle.data(), r#"{"b":1,"a":"é"}"#);
    unsafe {
        assert_eq!(rufdb_set_data(handle.db, c(r#"{"n":1}"#).as_ptr()), OK);
        assert_eq!(rufdb_write(handle.db), OK);
        assert_eq!(rufdb_set_data(handle.db, c("[]").as_ptr()), OK);
        assert_eq!(rufdb_read(handle.db), OK);
        assert_eq!(handle.data(), r#"{"n":1}"#);

        let other = rufdb_open(handle.path.as_ptr(), c("0").as_ptr());
        assert_eq!(rufdb_patch(other, c(r#"{"n":null,"m":2}"#).as_ptr()), OK);
        rufdb_close(other);
        // A patch starts from the file, not from this handle's older data.
        assert_eq!(rufdb_patch(handle.db, c(r#"{"k":3}"#).as_ptr()), OK);
    }
    assert_eq!(handle.data(), r#"{"m":2,"k":3}"#);
}

#[test]
fn bad_arguments_are_reported() {
    let handle = Handle::open("{}");
    let one = c("1");
    let check = |result: Status, status: Status, message: &str| {
        assert_eq!(result, status, "{message}");
        let error = last_error().unwrap();
        assert!(error.starts_with(message), "{error}");
    };
    unsafe {
        check(rufdb_read(null_mut()), Status::NullArgument, "db is NULL");
        check(rufdb_write(null()), Status::NullArgument, "db is NULL");
        check(
            rufdb_set_data(null_mut(), one.as_ptr()),
            Status::NullArgument,
            "db is NULL",
        );
        check(
            rufdb_patch(null_mut(), one.as_ptr()),
            Status::NullArgument,
            "db is NULL",
        );
        check(
            rufdb_set_data(handle.db, null()),
            Status::NullArgument,
            "json is NULL",
        );
        check(
            rufdb_patch(handle.db, null()),
            Status::NullArgument,
            "patch_json is NULL",
        );
        check(
            rufdb_set_data(handle.db, c"\xff".as_ptr()),
            Status::InvalidUtf8,
            "json is not UTF-8",
        );
        check(
            rufdb_patch(handle.db, c("{").as_ptr()),
            Status::InvalidJson,
            "invalid JSON: EOF",
        );
        check(
            rufdb_set_data(handle.db, c(&"[".repeat(100_000)).as_ptr()),
            Status::InvalidJson,
            "JSON nested deeper than 127 levels",
        );

        assert!(rufdb_open(null(), one.as_ptr()).is_null());
        assert_eq!(last_error().unwrap(), "path is NULL");
        assert!(rufdb_open(handle.path.as_ptr(), c("nope").as_ptr()).is_null());
        assert!(rufdb_get_data(null()).is_null());
        assert_eq!(last_error().unwrap(), "db is NULL");
        rufdb_free_string(null_mut());
        rufdb_close(null_mut());
    }
    assert_eq!(handle.data(), "{}");
}

#[test]
fn a_failed_write_leaves_the_data_alone_and_success_clears_the_error() {
    let handle = Handle::open(r#"{"a":1}"#);
    std::fs::create_dir(handle.path.to_str().unwrap()).unwrap();
    let patch = c(r#"{"a":2}"#);
    unsafe {
        assert_eq!(rufdb_write(handle.db), Status::Io);
        assert!(last_error().unwrap().contains("db.json"));
        assert_eq!(rufdb_patch(handle.db, patch.as_ptr()), Status::Io);
    }
    assert_eq!(handle.data(), r#"{"a":1}"#);
    assert_eq!(last_error(), None);
}

#[test]
fn errors_belong_to_a_thread() {
    unsafe { rufdb_read(null_mut()) };
    assert!(last_error().is_some());
    thread::spawn(|| assert_eq!(last_error(), None))
        .join()
        .unwrap();
    assert!(last_error().is_some());
}

/// The nesting limit exists for callers like this one, whose thread has the
/// 128 KiB stack that is the default with musl.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "needs the smaller stack frames of --release"
)]
fn the_deepest_document_fits_on_a_small_stack() {
    let nested = "[".repeat(127) + &"]".repeat(127);
    thread::Builder::new()
        .stack_size(128 * 1024)
        .spawn(move || assert_eq!(Handle::open(&nested).data(), nested))
        .unwrap()
        .join()
        .unwrap();
}

/// `include/rufdb.h` is written by hand. This does not compare signatures.
#[test]
fn the_header_names_what_the_library_exports() {
    fn functions(text: &str, is_declaration: impl Fn(&str) -> bool) -> Vec<&str> {
        let mut names: Vec<_> = text
            .lines()
            .filter(|line| is_declaration(line))
            .filter_map(|line| line.split_once('(')?.0.rsplit([' ', '*']).next())
            .collect();
        names.sort_unstable();
        names
    }
    let header = include_str!("../include/rufdb.h");
    let declared = functions(header, |line| {
        line.ends_with(");") && line.contains(" *rufdb_") | line.contains(" rufdb_")
    });
    let exported = functions(include_str!("../src/ffi.rs"), |line| {
        line.contains("extern \"C\" fn")
    });
    assert_eq!(declared, exported);

    for (name, status) in [
        ("RUFDB_OK", Status::Ok),
        ("RUFDB_NULL_ARGUMENT", Status::NullArgument),
        ("RUFDB_INVALID_UTF8", Status::InvalidUtf8),
        ("RUFDB_INVALID_JSON", Status::InvalidJson),
        ("RUFDB_IO", Status::Io),
    ] {
        let line = format!("{name} = {}", status as i32);
        assert!(header.contains(&line), "{line}");
    }
}
