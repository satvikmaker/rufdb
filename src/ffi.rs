//! The C API: a JSON-in, JSON-out interface to an untyped database.
//!
//! `include/rufdb.h` declares and documents it for C callers. Build the library
//! with:
//!
//! ```sh
//! cargo rustc --release --lib --features ffi --crate-type cdylib --crate-type staticlib
//! ```
//!
//! # Safety
//!
//! Every pointer argument must be null or valid. Strings must be
//! NUL-terminated. A `db` must come from [`rufdb_open`], must not have been
//! closed, and must not be in use on another thread.

use std::cell::RefCell;
use std::ffi::{CStr, CString, c_char};
use std::ptr;

use serde_json::Value;

use crate::{Error, RufDBSync, json, json_merge_patch};

/// What a `rufdb_db *` points to.
pub type Db = RufDBSync<Value>;

/// What the functions that return an `int32_t` return.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Ok = 0,
    NullArgument = -1,
    InvalidUtf8 = -2,
    InvalidJson = -3,
    Io = -4,
}

struct Failure {
    status: Status,
    message: String,
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        let status = match error {
            Error::Io { .. } => Status::Io,
            // A `Db` has no custom code, so what is left is about the JSON.
            Error::Json { .. } | Error::DepthLimit { .. } | Error::Custom(_) => Status::InvalidJson,
        };
        Self {
            status,
            message: error.to_string(),
        }
    }
}

thread_local! {
    static LAST_ERROR: RefCell<Option<CString>> = const { RefCell::new(None) };
}

/// Run a fallible call, recording its outcome for [`rufdb_last_error`].
fn record<R>(call: impl FnOnce() -> Result<R, Failure>) -> Result<R, Status> {
    let (result, message) = match call() {
        Ok(value) => (Ok(value), None),
        Err(Failure { status, message }) => {
            let message = CString::new(message).expect("file names and parse errors have no NUL");
            (Err(status), Some(message))
        }
    };
    LAST_ERROR.set(message);
    result
}

fn status(result: Result<(), Status>) -> Status {
    result.err().unwrap_or(Status::Ok)
}

fn null_argument(name: &str) -> Failure {
    Failure {
        status: Status::NullArgument,
        message: format!("{name} is NULL"),
    }
}

unsafe fn text<'a>(pointer: *const c_char, name: &str) -> Result<&'a str, Failure> {
    if pointer.is_null() {
        return Err(null_argument(name));
    }
    unsafe { CStr::from_ptr(pointer) }
        .to_str()
        .map_err(|e| Failure {
            status: Status::InvalidUtf8,
            message: format!("{name} is not UTF-8: {e}"),
        })
}

unsafe fn value(pointer: *const c_char, name: &str) -> Result<Value, Failure> {
    let text = unsafe { text(pointer, name) }?;
    Ok(json::parse(text)?)
}

/// Load the JSON file at `path`, or start from `default_json` if there is none.
/// Returns null on failure.
///
/// # Safety
///
/// See the [module](self) documentation.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rufdb_open(path: *const c_char, default_json: *const c_char) -> *mut Db {
    record(|| {
        let path = unsafe { text(path, "path") }?;
        let default_data = unsafe { value(default_json, "default_json") }?;
        Ok(Box::new(crate::open(path, default_data)?))
    })
    .map_or(ptr::null_mut(), Box::into_raw)
}

/// Load the file again, dropping changes that were not written. If there is no
/// file yet, the data stays as it is.
///
/// # Safety
///
/// See the [module](self) documentation.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rufdb_read(db: *mut Db) -> Status {
    status(record(|| {
        let db = unsafe { db.as_mut() }.ok_or_else(|| null_argument("db"))?;
        Ok(db.read()?)
    }))
}

/// Write the data to the file.
///
/// # Safety
///
/// See the [module](self) documentation.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rufdb_write(db: *const Db) -> Status {
    status(record(|| {
        let db = unsafe { db.as_ref() }.ok_or_else(|| null_argument("db"))?;
        Ok(db.write()?)
    }))
}

/// The data as JSON, to be released with [`rufdb_free_string`]. Returns null on
/// failure.
///
/// # Safety
///
/// See the [module](self) documentation.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rufdb_get_data(db: *const Db) -> *mut c_char {
    record(|| {
        let db = unsafe { db.as_ref() }.ok_or_else(|| null_argument("db"))?;
        Ok(CString::new(json::to_pretty(&db.data)?).expect("JSON text escapes NUL"))
    })
    .map_or(ptr::null_mut(), CString::into_raw)
}

/// Replace the data in memory. Call [`rufdb_write`] to store it.
///
/// # Safety
///
/// See the [module](self) documentation.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rufdb_set_data(db: *mut Db, json: *const c_char) -> Status {
    status(record(|| {
        let db = unsafe { db.as_mut() }.ok_or_else(|| null_argument("db"))?;
        db.data = unsafe { value(json, "json") }?;
        Ok(())
    }))
}

/// Apply a JSON Merge Patch to the file as one transaction: load it, patch it,
/// write it. On failure neither the file nor the data in memory changes.
///
/// # Safety
///
/// See the [module](self) documentation.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rufdb_patch(db: *mut Db, patch_json: *const c_char) -> Status {
    status(record(|| {
        let db = unsafe { db.as_mut() }.ok_or_else(|| null_argument("db"))?;
        let patch = unsafe { value(patch_json, "patch_json") }?;
        Ok(db.transaction(|data| {
            json_merge_patch(data, &patch);
            Ok(())
        })?)
    }))
}

/// Release a string from [`rufdb_get_data`]. Null is ignored.
///
/// # Safety
///
/// `string` must be null or an unreleased string from [`rufdb_get_data`], with
/// its length unchanged.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rufdb_free_string(string: *mut c_char) {
    if !string.is_null() {
        drop(unsafe { CString::from_raw(string) });
    }
}

/// Release a database. Null is ignored. Changes that were not written are lost.
///
/// # Safety
///
/// See the [module](self) documentation.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rufdb_close(db: *mut Db) {
    if !db.is_null() {
        drop(unsafe { Box::from_raw(db) });
    }
}

/// Why the last call on this thread failed, or null if it succeeded. Calls that
/// cannot fail, [`rufdb_close`] and [`rufdb_free_string`], do not count.
///
/// The string belongs to rufdb and is valid until the next call on this thread
/// that counts.
#[unsafe(no_mangle)]
pub extern "C" fn rufdb_last_error() -> *const c_char {
    LAST_ERROR.with_borrow(|error| error.as_ref().map_or(ptr::null(), |text| text.as_ptr()))
}
