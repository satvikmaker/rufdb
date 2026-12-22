//! C-compatible FFI layer for using rufdb from Node.js, Python, Ruby, etc.
//!
//! This module exposes a JSON-in/JSON-out C API that any language with FFI
//! support can call. The database stores arbitrary JSON (via `serde_json::Value`).
//!
//! # Usage from C / shared library consumers
//!
//! ```c
//! void* db = rufdb_open("db.json", "{\"posts\":[]}");
//! rufdb_read(db);
//! char* json = rufdb_get_data(db);
//! rufdb_set_data(db, "{\"posts\":[{\"title\":\"hello\"}]}");
//! rufdb_write(db);
//! rufdb_free_string(json);
//! rufdb_close(db);
//! ```
//!
//! # Building
//!
//! The crate ships as a plain Rust `lib` so that ordinary `cargo` consumers do
//! not pay for linking a shared object they will never load. Ask for the C
//! artifacts explicitly:
//!
//! ```sh
//! cargo rustc --release --lib --features ffi \
//!     --crate-type cdylib --crate-type staticlib
//! ```
//!
//! which produces, under `target/release/`:
//! - `librufdb.dylib` (macOS) / `librufdb.so` (Linux) / `rufdb.dll` (Windows)
//! - `librufdb.a` (static)
//!
//! # Errors
//!
//! Fallible calls return [`RufDbStatus`] as an `i32`: `0` on success, negative
//! on failure. [`rufdb_last_error`] gives a message for the most recent failure
//! on the calling thread (the `errno` convention), and [`rufdb_status_str`]
//! renders a code without one. The two *fallible* pointer-returning functions,
//! [`rufdb_open`] and [`rufdb_get_data`], return null on failure and rely on
//! [`rufdb_last_error`] entirely. ([`rufdb_last_error`] and
//! [`rufdb_status_str`] also return pointers, but never fail.)
//!
//! # Safety
//!
//! Every function that dereferences a caller-supplied pointer is `unsafe`,
//! because Rust cannot check one. Each tolerates a null pointer by returning an
//! error code (or null), but callers must still guarantee that any non-null
//! handle came from [`rufdb_open`], has not been passed to [`rufdb_close`], and
//! is not in use by another thread. [`rufdb_status_str`] is the exception: it
//! takes an `i32` and is safe to call from safe Rust.
//!
//! A panic would cross an `extern "C"` boundary, which Rust turns into an
//! immediate abort rather than unwinding. Nothing here is known to panic.
//!
//! Parsing recurses, so nesting is capped at [`crate::adapters::MAX_DEPTH`] on
//! both read and write. The cap is sized for a small thread stack — see that
//! constant — because a C caller's thread is not rufdb's to choose.

use std::cell::RefCell;
use std::ffi::{CStr, CString};
use std::os::raw::c_char;

use crate::adapters::JSONFileSync;
use crate::adapters::parse_json;
use crate::core::low::LowSync;
use crate::json_merge_patch;

/// Opaque handle to a database instance.
///
/// Public because every function below takes or returns one: a private alias
/// would leave Rust callers unable to name the type in those signatures.
pub type DbHandle = crate::JsonDb;

/// Status codes returned by the fallible entry points.
///
/// `RUFDB_OK == 0` and every failure is negative, so a caller written against
/// the old `0`/`-1` contract keeps working — `NullArgument` is still `-1`.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RufDbStatus {
    Ok = 0,
    /// A required pointer argument was null.
    NullArgument = -1,
    /// A C string argument was not valid UTF-8.
    InvalidUtf8 = -2,
    /// A JSON argument, or the file's contents, could not be parsed.
    InvalidJson = -3,
    /// The filesystem refused the operation.
    Io = -4,
    /// A lock was poisoned by a panicking thread.
    ///
    /// Reserved: only the in-memory adapters can poison a lock, and a
    /// [`DbHandle`] is always file-backed, so this does not currently occur
    /// through the C API.
    Lock = -5,
    /// Anything else; see [`rufdb_last_error`].
    Other = -6,
}

thread_local! {
    /// Detail for the most recent failure on this thread, following the
    /// `errno`/`sqlite3_errmsg` convention: valid until the next rufdb call.
    static LAST_ERROR: RefCell<Option<CString>> = const { RefCell::new(None) };
}

fn set_last_error(message: impl Into<Vec<u8>>) {
    // A message containing an interior NUL cannot round-trip through C; keep
    // the status code and drop the text rather than losing the failure.
    let text = CString::new(message).ok();
    LAST_ERROR.with(|slot| *slot.borrow_mut() = text);
}

fn clear_last_error() {
    LAST_ERROR.with(|slot| *slot.borrow_mut() = None);
}

/// Record `e` and return the matching status code.
fn fail(e: &crate::RufDbError) -> i32 {
    use crate::RufDbError as E;
    set_last_error(e.to_string());
    let status = match e {
        E::Io { .. } => RufDbStatus::Io,
        E::Json(_) => RufDbStatus::InvalidJson,
        E::Lock => RufDbStatus::Lock,
        // Over-deep input is malformed JSON, and a caller branching on
        // `InvalidJson` to mean "your document was bad" is right to expect it
        // here rather than under the catch-all.
        E::DepthLimit { .. } => RufDbStatus::InvalidJson,
        E::Custom(_) => RufDbStatus::Other,
    };
    status as i32
}

/// Record a message and return `status`.
fn fail_with(status: RufDbStatus, message: &str) -> i32 {
    set_last_error(message);
    status as i32
}

/// Human-readable detail for the most recent failure on the calling thread, or
/// null if the most recent *fallible* call succeeded.
///
/// Follows the `errno` convention: only the fallible entry points set or clear
/// it. The two void functions, [`rufdb_free_string`] and [`rufdb_close`], leave
/// it untouched, so a message can outlive them — read it before calling
/// anything else.
///
/// The pointer is owned by rufdb and is invalidated by the next rufdb call on
/// this thread. Copy it if you need to keep it; do **not** pass it to
/// [`rufdb_free_string`].
///
/// # Safety
///
/// The returned pointer must not be used after any subsequent rufdb call on
/// the same thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rufdb_last_error() -> *const c_char {
    LAST_ERROR.with(|slot| match &*slot.borrow() {
        Some(text) => text.as_ptr(),
        None => std::ptr::null(),
    })
}

/// Static description of a [`RufDbStatus`], in the style of
/// `curl_easy_strerror`. Useful when [`rufdb_last_error`] is null.
///
/// The returned pointer is static and must not be freed.
#[unsafe(no_mangle)]
pub extern "C" fn rufdb_status_str(status: i32) -> *const c_char {
    let text: &'static [u8] = match status {
        0 => b"ok\0",
        -1 => b"null argument\0",
        -2 => b"argument was not valid UTF-8\0",
        -3 => b"invalid JSON\0",
        -4 => b"I/O error\0",
        -5 => b"lock poisoned\0",
        -6 => b"other error\0",
        _ => b"unknown error\0",
    };
    text.as_ptr().cast()
}

/// Open a database. Returns an opaque pointer.
///
/// - `path`: null-terminated UTF-8 path to the JSON file
/// - `default_data_json`: null-terminated UTF-8 JSON string for default data
///
/// Returns null on error; call [`rufdb_last_error`] for the reason.
///
/// # Safety
///
/// `path` and `default_data_json` must each be null, or a valid pointer to a
/// null-terminated C string that stays live for the duration of the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rufdb_open(
    path: *const c_char,
    default_data_json: *const c_char,
) -> *mut DbHandle {
    if path.is_null() || default_data_json.is_null() {
        set_last_error("rufdb_open: null argument");
        return std::ptr::null_mut();
    }
    clear_last_error();
    let path = match unsafe { CStr::from_ptr(path) }.to_str() {
        Ok(s) => s,
        Err(e) => {
            set_last_error(format!("rufdb_open: path is not valid UTF-8: {e}"));
            return std::ptr::null_mut();
        }
    };
    let default_json = match unsafe { CStr::from_ptr(default_data_json) }.to_str() {
        Ok(s) => s,
        Err(e) => {
            set_last_error(format!("rufdb_open: default data is not valid UTF-8: {e}"));
            return std::ptr::null_mut();
        }
    };
    let default_data: serde_json::Value = match parse_json(default_json) {
        Ok(v) => v,
        Err(e) => {
            set_last_error(e.to_string());
            return std::ptr::null_mut();
        }
    };

    let adapter = JSONFileSync::new(path);
    let db = LowSync::new(adapter, default_data);
    Box::into_raw(Box::new(db))
}

/// Read data from disk into the database.
///
/// A missing file is **not** an error: this reports success and leaves the
/// default data in place, matching lowdb. No status distinguishes "loaded from
/// disk" from "nothing there yet".
/// Returns [`RufDbStatus::Ok`], or a negative status code on failure.
///
/// # Safety
///
/// `db` must be null, or a pointer returned by [`rufdb_open`] that has not yet
/// been passed to [`rufdb_close`]. No other thread may use `db` concurrently.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rufdb_read(db: *mut DbHandle) -> i32 {
    if db.is_null() {
        return fail_with(RufDbStatus::NullArgument, "rufdb_read: db handle was null");
    }
    clear_last_error();
    let db = unsafe { &mut *db };
    match db.read() {
        Ok(()) => RufDbStatus::Ok as i32,
        Err(e) => fail(&e),
    }
}

/// Write current data to disk.
/// Returns [`RufDbStatus::Ok`], or a negative status code on failure.
///
/// # Safety
///
/// `db` must be null, or a pointer returned by [`rufdb_open`] that has not yet
/// been passed to [`rufdb_close`]. No other thread may mutate `db` concurrently.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rufdb_write(db: *mut DbHandle) -> i32 {
    if db.is_null() {
        return fail_with(RufDbStatus::NullArgument, "rufdb_write: db handle was null");
    }
    clear_last_error();
    let db = unsafe { &*db };
    match db.write() {
        Ok(()) => RufDbStatus::Ok as i32,
        Err(e) => fail(&e),
    }
}

/// Get the current data as a JSON string.
///
/// The returned pointer must be freed with [`rufdb_free_string`], and must
/// reach it **unmodified** — see that function's contract.
/// Returns null on error; call [`rufdb_last_error`] for the reason.
///
/// # Safety
///
/// `db` must be null, or a pointer returned by [`rufdb_open`] that has not yet
/// been passed to [`rufdb_close`]. No other thread may mutate `db` concurrently.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rufdb_get_data(db: *const DbHandle) -> *mut c_char {
    if db.is_null() {
        set_last_error("rufdb_get_data: db handle was null");
        return std::ptr::null_mut();
    }
    clear_last_error();
    let db = unsafe { &*db };
    match serde_json::to_string_pretty(&db.data) {
        Ok(s) => match CString::new(s) {
            Ok(cs) => cs.into_raw(),
            Err(e) => {
                set_last_error(format!(
                    "rufdb_get_data: data contains an interior NUL: {e}"
                ));
                std::ptr::null_mut()
            }
        },
        Err(e) => {
            set_last_error(format!("rufdb_get_data: serialization failed: {e}"));
            std::ptr::null_mut()
        }
    }
}

/// Set the database data from a JSON string.
/// Returns [`RufDbStatus::Ok`], or a negative status code on failure.
///
/// # Safety
///
/// `db` must be null, or a pointer returned by [`rufdb_open`] that has not yet
/// been passed to [`rufdb_close`]. `json` must be null, or a valid pointer to a
/// null-terminated C string. No other thread may use `db` concurrently.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rufdb_set_data(db: *mut DbHandle, json: *const c_char) -> i32 {
    if db.is_null() || json.is_null() {
        return fail_with(RufDbStatus::NullArgument, "rufdb_set_data: null argument");
    }
    clear_last_error();
    let db = unsafe { &mut *db };
    let json_str = match unsafe { CStr::from_ptr(json) }.to_str() {
        Ok(s) => s,
        Err(e) => {
            return fail_with(
                RufDbStatus::InvalidUtf8,
                &format!("rufdb_set_data: not valid UTF-8: {e}"),
            );
        }
    };
    match parse_json(json_str) {
        Ok(v) => {
            db.data = v;
            RufDbStatus::Ok as i32
        }
        Err(e) => fail(&e),
    }
}

/// Update data using a JSON Merge Patch (RFC 7396).
///
/// Merges the given JSON into the existing data, then writes to disk.
/// Returns [`RufDbStatus::Ok`], or a negative status code on failure.
///
/// The merge happens in memory first. If the write then fails, the merged data
/// **stays applied** — a later successful [`rufdb_write`] will persist it. Call
/// [`rufdb_read`] to discard it.
///
/// # Safety
///
/// `db` must be null, or a pointer returned by [`rufdb_open`] that has not yet
/// been passed to [`rufdb_close`]. `patch_json` must be null, or a valid pointer
/// to a null-terminated C string. No other thread may use `db` concurrently.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rufdb_update(db: *mut DbHandle, patch_json: *const c_char) -> i32 {
    if db.is_null() || patch_json.is_null() {
        return fail_with(RufDbStatus::NullArgument, "rufdb_update: null argument");
    }
    clear_last_error();
    let db = unsafe { &mut *db };
    let patch_str = match unsafe { CStr::from_ptr(patch_json) }.to_str() {
        Ok(s) => s,
        Err(e) => {
            return fail_with(
                RufDbStatus::InvalidUtf8,
                &format!("rufdb_update: patch is not valid UTF-8: {e}"),
            );
        }
    };
    let patch: serde_json::Value = match parse_json(patch_str) {
        Ok(v) => v,
        Err(e) => return fail(&e),
    };

    json_merge_patch(&mut db.data, &patch);

    match db.write() {
        Ok(()) => RufDbStatus::Ok as i32,
        Err(e) => fail(&e),
    }
}

/// Free a string returned by `rufdb_get_data`.
///
/// # Safety
///
/// `s` must be null, or a pointer returned by [`rufdb_get_data`] that has not
/// already been freed. It must not be used after this call.
///
/// It must also come back **exactly as it was handed out, terminating NUL
/// included**. The buffer is freed by reconstructing a `CString`, which
/// recomputes the length with `strlen` — so shortening the string in place (an
/// ordinary thing to do in C, and one the `*mut` return type of
/// [`rufdb_get_data`] invites) frees it with the wrong layout, and clobbering
/// the terminator reads past the end of the allocation. Copy it before editing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rufdb_free_string(s: *mut c_char) {
    if !s.is_null() {
        unsafe {
            let _ = CString::from_raw(s);
        }
    }
}

/// Close and free the database handle.
///
/// # Safety
///
/// `db` must be null, or a pointer returned by [`rufdb_open`] that has not
/// already been closed. It must not be used after this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rufdb_close(db: *mut DbHandle) {
    if !db.is_null() {
        unsafe {
            let _ = Box::from_raw(db);
        }
    }
}
