//! Python bindings for rufdb via PyO3.
//!
//! Exposes a Pythonic API:
//!
//! ```python
//! from rufdb_py import RufDb
//!
//! db = RufDb("db.json", {"posts": [], "users": []})
//! db.read()
//! data = db.get_data()
//! data["posts"].append({"id": 1, "title": "Hello"})
//! db.set_data(data)
//! db.write()
//! ```

use pyo3::prelude::*;
use pyo3::types::{PyAny, PyDict, PyFloat, PyInt, PyList, PyString, PyTuple};
use std::sync::RwLock;

use ::rufdb::LowSync;
use ::rufdb::SyncAdapter;
use ::rufdb::adapters::{JSONFileSync, MAX_DEPTH};
use ::rufdb::json_merge_patch;

/// Convert a Python object to serde_json::Value.
///
/// `seen` holds the identity of every container currently being converted, so a
/// structure that contains itself is rejected instead of recursing until the
/// stack dies. `json.dumps` does the same and raises `ValueError`.
fn py_to_json(obj: &Bound<'_, PyAny>) -> PyResult<serde_json::Value> {
    py_to_json_inner(obj, &mut Vec::new(), 0)
}

fn py_to_json_inner(
    obj: &Bound<'_, PyAny>,
    seen: &mut Vec<usize>,
    depth: usize,
) -> PyResult<serde_json::Value> {
    // Cycles are caught by `seen`, but an acyclic structure can still be deeper
    // than the stack. Recursion here is Rust's, so `sys.setrecursionlimit` does
    // not bound it — a 50,000-deep list was a SIGSEGV, killing the interpreter
    // with no traceback. The write-time depth check cannot help: it runs on the
    // serialized text, which this has to produce first.
    if depth > MAX_DEPTH {
        return Err(pyo3::exceptions::PyValueError::new_err(format!(
            "JSON nested deeper than the {MAX_DEPTH}-level limit"
        )));
    }
    /// Pushes a container's identity for the duration of its conversion.
    struct Cycle<'a>(&'a mut Vec<usize>);
    impl Drop for Cycle<'_> {
        fn drop(&mut self) {
            self.0.pop();
        }
    }

    fn enter<'a>(seen: &'a mut Vec<usize>, obj: &Bound<'_, PyAny>) -> PyResult<Cycle<'a>> {
        let id = obj.as_ptr() as usize;
        if seen.contains(&id) {
            return Err(pyo3::exceptions::PyValueError::new_err(
                "Circular reference detected",
            ));
        }
        seen.push(id);
        Ok(Cycle(seen))
    }

    if obj.is_none() {
        Ok(serde_json::Value::Null)
    } else if let Ok(b) = obj.extract::<bool>() {
        // Before the int arm: in Python `bool` is a subclass of `int`.
        Ok(serde_json::Value::Bool(b))
    } else if obj.is_instance_of::<PyInt>() {
        if let Ok(i) = obj.extract::<i64>() {
            Ok(serde_json::json!(i))
        } else if let Ok(u) = obj.extract::<u64>() {
            // Above `i64::MAX` but still exact. Without this arm these fell
            // through to `f64` and were rounded.
            Ok(serde_json::json!(u))
        } else {
            // Beyond 64 bits. serde_json has no bignum, and an `f64` would
            // round silently — `2**63 + 1` became `2**63` and reported success.
            Err(pyo3::exceptions::PyOverflowError::new_err(format!(
                "Integer {obj} is too large for JSON (exceeds 64 bits)"
            )))
        }
    } else if obj.is_instance_of::<PyFloat>() {
        let f = obj.extract::<f64>()?;
        // JSON has no NaN or Infinity, and `json!` maps them to `null` — which
        // would store nonsense and report success. Refuse, as `json.dumps`
        // does with `allow_nan=False`.
        serde_json::Number::from_f64(f)
            .map(serde_json::Value::Number)
            .ok_or_else(|| {
                pyo3::exceptions::PyValueError::new_err(format!(
                    "Out of range float values are not JSON compliant: {f}"
                ))
            })
    } else if obj.is_instance_of::<PyString>() {
        // Cast first, extract second. Extracting straight to `String` fails on
        // a lone surrogate — which `os.fsdecode` produces for a non-UTF-8
        // filename — and the failure used to fall through to the catch-all,
        // reporting "Object of type str is not JSON serializable".
        obj.extract::<String>()
            .map(serde_json::Value::String)
            .map_err(|_| {
                // Not `UnicodeEncodeError`: its constructor demands five
                // arguments (encoding, object, start, end, reason) that
                // pyo3's `new_err` cannot supply.
                pyo3::exceptions::PyValueError::new_err(
                    "str contains unpaired surrogates and cannot be encoded as JSON",
                )
            })
    } else if let Ok(list) = obj.cast::<PyList>() {
        let guard = enter(seen, obj)?;
        let mut arr = Vec::new();
        for item in list.iter() {
            arr.push(py_to_json_inner(&item, guard.0, depth + 1)?);
        }
        Ok(serde_json::Value::Array(arr))
    } else if let Ok(tuple) = obj.cast::<PyTuple>() {
        // `json.dumps` renders a tuple as an array.
        let guard = enter(seen, obj)?;
        let mut arr = Vec::new();
        for item in tuple.iter() {
            arr.push(py_to_json_inner(&item, guard.0, depth + 1)?);
        }
        Ok(serde_json::Value::Array(arr))
    } else if let Ok(dict) = obj.cast::<PyDict>() {
        let guard = enter(seen, obj)?;
        let mut map = serde_json::Map::new();
        for (key, value) in dict.iter() {
            let k: String = key.extract().map_err(|_| {
                pyo3::exceptions::PyTypeError::new_err(format!(
                    "keys must be str, not {}",
                    key.get_type()
                        .name()
                        .map_or_else(|_| "?".to_string(), |n| n.to_string())
                ))
            })?;
            let v = py_to_json_inner(&value, guard.0, depth + 1)?;
            map.insert(k, v);
        }
        Ok(serde_json::Value::Object(map))
    } else {
        // Not JSON. Stringifying it would store `"{1, 2, 3}"` for a set and
        // report success, leaving the caller to discover it on read-back.
        // `json.dumps` raises TypeError here, and so do we. `Decimal` and
        // `Fraction` land here too: the numeric arms above gate on the exact
        // type, so neither is silently rounded to a float any more.
        Err(pyo3::exceptions::PyTypeError::new_err(format!(
            "Object of type {} is not JSON serializable",
            obj.get_type().name()?
        )))
    }
}

/// Convert a serde_json::Value to a Python object.
fn json_to_py(py: Python<'_>, value: &serde_json::Value) -> PyResult<Py<PyAny>> {
    match value {
        serde_json::Value::Null => Ok(py.None()),
        serde_json::Value::Bool(b) => Ok(b.into_pyobject(py)?.to_owned().into_any().unbind()),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(i.into_pyobject(py)?.to_owned().into_any().unbind())
            } else if let Some(u) = n.as_u64() {
                // Above `i64::MAX`: still an integer, not a float.
                Ok(u.into_pyobject(py)?.to_owned().into_any().unbind())
            } else if let Some(f) = n.as_f64() {
                Ok(f.into_pyobject(py)?.to_owned().into_any().unbind())
            } else {
                // Unreachable without serde_json's `arbitrary_precision`; an
                // error beats silently yielding `None` if that ever changes.
                Err(pyo3::exceptions::PyValueError::new_err(format!(
                    "number {n} cannot be represented in Python"
                )))
            }
        }
        serde_json::Value::String(s) => Ok(s.into_pyobject(py)?.to_owned().into_any().unbind()),
        serde_json::Value::Array(arr) => {
            let list = PyList::empty(py);
            for item in arr {
                list.append(json_to_py(py, item)?)?;
            }
            Ok(list.into_any().unbind())
        }
        serde_json::Value::Object(map) => {
            let dict = PyDict::new(py);
            for (k, v) in map {
                dict.set_item(k, json_to_py(py, v)?)?;
            }
            Ok(dict.into_any().unbind())
        }
    }
}

/// Map a `RufDbError` onto the Python exception a caller would expect.
fn map_rufdb_err(e: ::rufdb::RufDbError) -> PyErr {
    use ::rufdb::RufDbError as E;
    use std::io::ErrorKind;

    let message = e.to_string();
    match e {
        // Both refinements are `OSError` subclasses, so `except IOError:`
        // still catches them.
        E::Io { .. } => match e.io_kind() {
            Some(ErrorKind::NotFound) => pyo3::exceptions::PyFileNotFoundError::new_err(message),
            Some(ErrorKind::PermissionDenied) => {
                pyo3::exceptions::PyPermissionError::new_err(message)
            }
            _ => pyo3::exceptions::PyIOError::new_err(message),
        },
        // A malformed document is bad data, not a failed syscall — and an
        // over-deep one is malformed for the same reason, so it raises the
        // same type rather than a bare `RuntimeError`.
        E::Json(_) | E::DepthLimit { .. } => pyo3::exceptions::PyValueError::new_err(message),
        E::Lock | E::Custom(_) => pyo3::exceptions::PyRuntimeError::new_err(message),
    }
}

/// A poisoned lock means another thread panicked mid-operation.
fn map_poisoned<T>(e: std::sync::PoisonError<T>) -> PyErr {
    pyo3::exceptions::PyRuntimeError::new_err(e.to_string())
}

/// A synchronous JSON file database.
#[pyclass]
struct RufDb {
    inner: RwLock<rufdb::JsonDb>,
}

#[pymethods]
impl RufDb {
    #[new]
    fn new(path: String, default_data: &Bound<'_, PyAny>) -> PyResult<Self> {
        let data = py_to_json(default_data)?;
        let adapter = JSONFileSync::new(&path);
        let db = LowSync::new(adapter, data);
        Ok(Self {
            inner: RwLock::new(db),
        })
    }

    fn read(&self, py: Python<'_>) -> PyResult<()> {
        // Release the GIL: this blocks on disk and holds no Python objects.
        py.detach(|| {
            self.inner
                .write()
                .map_err(map_poisoned)?
                .read()
                .map_err(map_rufdb_err)
        })
    }

    fn write(&self, py: Python<'_>) -> PyResult<()> {
        // Exclusive, not shared: a shared lock would let several threads run
        // the disk-write path concurrently for no benefit. The GIL is released
        // for the duration so other Python threads keep running.
        py.detach(|| {
            self.inner
                .write()
                .map_err(map_poisoned)?
                .write()
                .map_err(map_rufdb_err)
        })
    }

    fn get_data(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        // Take the lock with the GIL released, then clone and drop it before
        // building any Python objects. Blocking on the lock while holding the
        // GIL stalled every other thread in the interpreter — a `get_data`
        // concurrent with a 137 ms write blocked 228 ms and cut an unrelated
        // pure-Python thread to half speed. Holding the read guard across
        // `json_to_py` is its own hazard: that allocates GC-tracked containers,
        // so a finalizer could re-enter and deadlock on the non-reentrant lock.
        let snapshot = py.detach(|| {
            self.inner
                .read()
                .map(|guard| guard.data.clone())
                .map_err(map_poisoned)
        })?;
        json_to_py(py, &snapshot)
    }

    fn set_data(&self, py: Python<'_>, data: &Bound<'_, PyAny>) -> PyResult<()> {
        // Convert first (needs the GIL), then release it to take the lock.
        let json_data = py_to_json(data)?;
        py.detach(|| {
            self.inner.write().map_err(map_poisoned)?.data = json_data;
            Ok(())
        })
    }

    fn update(&self, py: Python<'_>, patch: &Bound<'_, PyAny>) -> PyResult<()> {
        // Convert while holding the GIL, then release it for the disk write.
        let patch_json = py_to_json(patch)?;
        py.detach(|| {
            let mut inner = self.inner.write().map_err(map_poisoned)?;
            // Merge into a copy first. Applying in place left the patch in
            // memory when the write failed, so every later `write()` retried
            // it — and if the patch was what made the write fail, the database
            // was wedged for good, with no way to undo it since `data` is not
            // exposed.
            let mut candidate = inner.data.clone();
            json_merge_patch(&mut candidate, &patch_json);
            let previous = std::mem::replace(&mut inner.data, candidate);
            match inner.write() {
                Ok(()) => Ok(()),
                Err(e) => {
                    inner.data = previous;
                    Err(map_rufdb_err(e))
                }
            }
        })
    }
}

#[pyfunction]
fn read_db(py: Python<'_>, path: String, default_data: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let data = py_to_json(default_data)?;
    let db = py.detach(|| {
        let mut db = LowSync::new(JSONFileSync::<serde_json::Value>::new(&path), data);
        db.read().map_err(map_rufdb_err)?;
        Ok::<_, PyErr>(db)
    })?;
    json_to_py(py, &db.data)
}

#[pyfunction]
fn write_db(py: Python<'_>, path: String, data: &Bound<'_, PyAny>) -> PyResult<()> {
    let json_data = py_to_json(data)?;
    py.detach(|| {
        JSONFileSync::<serde_json::Value>::new(&path)
            .write(&json_data)
            .map_err(map_rufdb_err)
    })
}

/// A fast, file-system based JSON database, backed by Rust.
///
/// Use `RufDb` to hold a database open, or `read_db`/`write_db` for one-shot
/// access. This is a port of the JavaScript library lowdb; see DIFFERENCES.md
/// in the source repository for where the two deliberately diverge.
//
// Note for maintainers: a `///` on this function becomes the module's
// `__doc__`, which is what `help(rufdb_py)` prints — so everything below is a
// plain comment.
//
// `gil_used = true` is pinned deliberately. PyO3 0.28 defaults it to `false`,
// which declares the module free-thread-safe on 3.13t/3.14t. All state here
// lives behind the `RwLock`, so that is probably true — but no free-threaded
// interpreter has exercised it. Drop the attribute once a 3.14t job proves it
// under contention.
#[pymodule(gil_used = true)]
fn rufdb_py(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<RufDb>()?;
    m.add_function(wrap_pyfunction!(read_db, m)?)?;
    m.add_function(wrap_pyfunction!(write_db, m)?)?;
    Ok(())
}
