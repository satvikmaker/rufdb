//! The native half of the `rufdb` Python package: files, and nothing else.
//!
//! `python/rufdb/__init__.py` builds the public API on top. JSON is left to
//! Python's own `json` module.

use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::Mutex;

use pyo3::exceptions::{PyOSError, PyValueError};
use pyo3::prelude::*;
use rufdb::adapters::TextFileSync;
use rufdb::{Error, LockGuard, SyncAdapter};

/// An `OSError` with its `errno` and `filename`, from which Python picks the
/// subclass, such as `PermissionError`.
fn py_error(error: Error) -> PyErr {
    if let Error::Io { source, path, .. } = &error
        && let Some(errno) = source.raw_os_error()
    {
        let message = source.to_string();
        let reason = message.trim_end_matches(&format!(" (os error {errno})"));
        // Windows has its own error numbers. Python translates the last argument
        // there, and ignores it elsewhere.
        let path = path.clone().into_os_string();
        return PyOSError::new_err((errno, reason.to_owned(), path, errno));
    }
    PyValueError::new_err(error.to_string())
}

#[pyfunction]
fn read_text(py: Python<'_>, path: PathBuf) -> PyResult<Option<String>> {
    py.detach(|| TextFileSync::new(path).read())
        .map_err(py_error)
}

#[pyfunction]
fn write_text(py: Python<'_>, path: PathBuf, text: String, durable: bool) -> PyResult<()> {
    let file = TextFileSync::new(path);
    let file = if durable { file.durable() } else { file };
    py.detach(|| file.write(&text)).map_err(py_error)
}

/// `with Lock(path):` holds the transaction lock of a file.
#[pyclass]
struct Lock {
    path: PathBuf,
    held: Mutex<Option<LockGuard>>,
}

#[pymethods]
impl Lock {
    #[new]
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            held: Mutex::new(None),
        }
    }

    fn __enter__(&self, py: Python<'_>) -> PyResult<()> {
        let guard = loop {
            let result = py.detach(|| TextFileSync::new(&self.path).lock());
            match result {
                // A signal came. As Python's own calls do, run its handler and
                // go on waiting, unless the handler raises.
                Err(e) if e.io_kind() == Some(ErrorKind::Interrupted) => py.check_signals()?,
                result => break result.map_err(py_error)?,
            }
        };
        *self.held.lock().expect("nothing panics while holding it") = Some(guard);
        Ok(())
    }

    fn __exit__(
        &self,
        _type: &Bound<'_, PyAny>,
        _value: &Bound<'_, PyAny>,
        _traceback: &Bound<'_, PyAny>,
    ) {
        *self.held.lock().expect("nothing panics while holding it") = None;
    }
}

#[pymodule]
mod _native {
    #[pymodule_export]
    use super::{Lock, read_text, write_text};
}
