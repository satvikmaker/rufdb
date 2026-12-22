use std::path::{Path, PathBuf};
use std::sync::Arc;

/// All errors that can occur in rufdb.
///
/// Cloneable, because the async write coalescer has to hand one failure to
/// several waiting writers. The payloads sit behind `Arc` for that reason:
/// neither `std::io::Error` nor `serde_json::Error` is `Clone` on its own.
#[derive(Debug, Clone)]
pub enum RufDbError {
    /// A filesystem operation failed.
    ///
    /// The path is part of the error because "No such file or directory" on
    /// its own is not actionable — and on the write path it is ambiguous
    /// between the parent directory, the staging file, and the target.
    Io {
        /// What was being attempted, e.g. `"read"` or `"create directory for"`.
        op: &'static str,
        path: PathBuf,
        source: Arc<std::io::Error>,
    },

    Json(Arc<serde_json::Error>),

    Lock,

    /// A document nested deeper than [`crate::adapters::MAX_DEPTH`].
    ///
    /// Its own variant rather than a [`Self::Custom`] string: this is malformed
    /// input, and callers branching on the error kind — the C FFI's status
    /// codes, the bindings' exception types — need to say so without matching
    /// on message text.
    DepthLimit {
        depth: usize,
        max: usize,
    },

    /// Raised by adapters the caller supplies — see [`crate::adapters::DataFileSync`],
    /// whose `parse` and `stringify` functions return this type.
    Custom(String),
}

/// `Display` deliberately includes the cause. The C FFI layer and both language
/// bindings surface errors with `to_string()` alone, so a message that stopped
/// at "failed to read /db.json" would drop the reason for most users.
impl std::fmt::Display for RufDbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io { op, path, source } => {
                write!(f, "failed to {op} {}: {source}", path.display())
            }
            Self::Json(e) => write!(f, "JSON error: {e}"),
            Self::Lock => f.write_str("lock poisoned: another thread panicked while holding it"),
            Self::DepthLimit { depth, max } => {
                write!(
                    f,
                    "JSON nested {depth} levels deep exceeds the {max}-level limit"
                )
            }
            Self::Custom(message) => f.write_str(message),
        }
    }
}

/// Written by hand rather than derived.
///
/// The payloads are `Arc`-wrapped so the enum can be `Clone`, and a derived
/// `source()` hands back the `&Arc<E>`. That makes the usual recovery pattern —
/// `err.source().and_then(|s| s.downcast_ref::<std::io::Error>())` — return
/// `None`, and puts `serde_json::Error::line()`/`column()` out of reach.
/// Dereferencing through the `Arc` yields the concrete error instead.
impl std::error::Error for RufDbError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(&**source),
            Self::Json(e) => Some(&**e),
            Self::Lock | Self::DepthLimit { .. } | Self::Custom(_) => None,
        }
    }
}

impl RufDbError {
    /// Build an [`RufDbError::Io`] naming the operation and the file involved.
    pub fn io(op: &'static str, path: impl AsRef<Path>, source: std::io::Error) -> Self {
        Self::Io {
            op,
            path: path.as_ref().to_path_buf(),
            source: Arc::new(source),
        }
    }

    /// The file this error is about, when it is about one.
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::Io { path, .. } => Some(path),
            _ => None,
        }
    }

    /// The underlying [`std::io::ErrorKind`], so callers can branch on
    /// `NotFound` or `PermissionDenied` without parsing the message.
    pub fn io_kind(&self) -> Option<std::io::ErrorKind> {
        match self {
            Self::Io { source, .. } => Some(source.kind()),
            _ => None,
        }
    }
}

impl From<serde_json::Error> for RufDbError {
    fn from(e: serde_json::Error) -> Self {
        Self::Json(Arc::new(e))
    }
}
