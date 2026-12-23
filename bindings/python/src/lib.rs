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
use rufdb::journal::lay_out;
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

/// Do something that may wait for a lock. When a signal comes, run its handler and
/// go on waiting, unless the handler raises: as Python's own calls do.
fn waiting<T: Send>(
    py: Python<'_>,
    work: impl Fn() -> Result<T, Error> + Send + Sync,
) -> PyResult<T> {
    loop {
        match py.detach(&work) {
            Err(e) if e.io_kind() == Some(ErrorKind::Interrupted) => py.check_signals()?,
            result => return result.map_err(py_error),
        }
    }
}

/// A JSON file. `with file:` holds its transaction lock, and what is written
/// through the same object meanwhile is a part of the transaction.
#[pyclass(frozen)]
struct File {
    file: TextFileSync,
    held: Mutex<Option<LockGuard>>,
}

impl File {
    fn hold(&self, guard: Option<LockGuard>) {
        *self.held.lock().expect("nothing panics while holding it") = guard;
    }
}

#[pymethods]
impl File {
    #[new]
    fn new(path: PathBuf, durable: bool) -> Self {
        let file = TextFileSync::new(path);
        Self {
            file: if durable { file.durable() } else { file },
            held: Mutex::new(None),
        }
    }

    fn read(&self, py: Python<'_>) -> PyResult<Option<String>> {
        py.detach(|| self.file.read()).map_err(py_error)
    }

    /// Replace the file with the same JSON, indented by two spaces.
    fn write(&self, py: Python<'_>, json: String) -> PyResult<()> {
        let text = py.detach(|| lay_out(&json)).map_err(py_error)?;
        waiting(py, || self.file.write(&text))
    }

    fn __enter__(&self, py: Python<'_>) -> PyResult<()> {
        self.hold(Some(waiting(py, || self.file.lock())?));
        Ok(())
    }

    fn __exit__(
        &self,
        _type: &Bound<'_, PyAny>,
        _value: &Bound<'_, PyAny>,
        _traceback: &Bound<'_, PyAny>,
    ) {
        self.hold(None);
    }
}

#[pymodule]
mod _native {
    #[pymodule_export]
    use super::File;
}
