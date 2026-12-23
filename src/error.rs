use std::error::Error as StdError;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The deepest nesting rufdb reads or writes.
///
/// Parsing is recursive, and overflowing the stack aborts the process, which
/// no caller can catch. This is `serde_json`'s own limit. Optimized, it takes
/// less than 96 KiB of stack, so it is safe even on musl's 128 KiB threads.
pub const MAX_DEPTH: usize = 127;

/// Everything that can go wrong in rufdb.
///
/// `Clone`, because one failed write can be reported to several callers: the
/// async file adapters fold waiting writes into one. That is why the sources
/// are behind `Arc`.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum Error {
    /// A filesystem operation failed.
    Io {
        op: Operation,
        /// What it was attempted on. Not always the database itself: it can be
        /// its directory, its lock file or the file a write is prepared in.
        path: PathBuf,
        source: Arc<io::Error>,
    },
    /// The text is not valid JSON or does not match the type being loaded, or
    /// the data cannot be written as JSON.
    Json {
        /// The file the text came from, when it came from one.
        path: Option<PathBuf>,
        source: Arc<serde_json::Error>,
    },
    /// The document nests deeper than [`MAX_DEPTH`].
    DepthLimit {
        /// The file the document came from, when it came from one.
        path: Option<PathBuf>,
    },
    /// An error from your own adapter or closure; build it with [`Error::custom`].
    Custom(Arc<dyn StdError + Send + Sync>),
}

/// What rufdb was doing to a file when an [`Error::Io`] stopped it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Operation {
    Read,
    Write,
    /// Creating the directory of a database, or the file a write is prepared in.
    Create,
    /// Making a [durable](crate::adapters::JsonFileSync::durable) write's
    /// directory entry reach the device. The new contents may already be there.
    Flush,
    /// Taking the lock that keeps other writers out, for a write or a
    /// [transaction](crate::RufDBSync::transaction).
    Lock,
}

impl fmt::Display for Operation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Create => "create",
            Self::Flush => "flush",
            Self::Lock => "lock",
        })
    }
}

impl Error {
    /// Wrap a message, or any error type, from an adapter or closure of yours.
    ///
    /// ```
    /// use rufdb::Error;
    ///
    /// assert_eq!(Error::custom("out of stock").to_string(), "out of stock");
    /// ```
    pub fn custom(source: impl Into<Box<dyn StdError + Send + Sync>>) -> Self {
        Self::Custom(Arc::from(source.into()))
    }

    pub(crate) fn io(op: Operation, path: &Path, source: io::Error) -> Self {
        Self::Io {
            op,
            path: path.to_owned(),
            source: Arc::new(source),
        }
    }

    pub(crate) fn json(source: serde_json::Error) -> Self {
        Self::Json {
            path: None,
            source: Arc::new(source),
        }
    }

    /// Name the file a parse error came from.
    pub(crate) fn in_file(mut self, file: &Path) -> Self {
        if let Self::Json { path, .. } | Self::DepthLimit { path } = &mut self {
            path.get_or_insert_with(|| file.to_owned());
        }
        self
    }

    /// The file the error names, if it names one.
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::Io { path, .. } => Some(path),
            Self::Json { path, .. } | Self::DepthLimit { path } => path.as_deref(),
            Self::Custom(_) => None,
        }
    }

    /// The kind of I/O failure, to branch on `PermissionDenied` and the like.
    pub fn io_kind(&self) -> Option<io::ErrorKind> {
        match self {
            Self::Io { source, .. } => Some(source.kind()),
            _ => None,
        }
    }
}

/// The message includes the cause: the C API and the command line have no other
/// text to show.
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { op, path, source } => {
                write!(f, "failed to {op} {}: {source}", path.display())
            }
            Self::Json {
                path: Some(path),
                source,
            } => write!(f, "invalid JSON in {}: {source}", path.display()),
            Self::Json { path: None, source } => write!(f, "invalid JSON: {source}"),
            Self::DepthLimit { path } => {
                write!(f, "JSON nested deeper than {MAX_DEPTH} levels")?;
                match path {
                    Some(path) => write!(f, " in {}", path.display()),
                    None => Ok(()),
                }
            }
            Self::Custom(source) => source.fmt(f),
        }
    }
}

impl StdError for Error {
    /// The concrete error, so `downcast_ref::<std::io::Error>()` works.
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Self::Io { source, .. } => Some(&**source),
            Self::Json { source, .. } => Some(&**source),
            Self::DepthLimit { .. } => None,
            Self::Custom(source) => source.source(),
        }
    }
}
