use std::fmt;
use std::path::{Path, PathBuf};
#[cfg(feature = "async")]
use std::sync::Arc;

use super::text::TextFileSync;
use crate::adapter::{LockGuard, SyncAdapter};
use crate::error::Error;

#[cfg(feature = "async")]
use super::queue::{TextFile, blocking};
#[cfg(feature = "async")]
use crate::adapter::Adapter;

type Parse<T> = dyn Fn(&str) -> Result<T, Error> + Send + Sync;
type Stringify<T> = dyn Fn(&T) -> Result<String, Error> + Send + Sync;

/// How to turn the text of a file into data, and back.
struct Format<T> {
    parse: Box<Parse<T>>,
    stringify: Box<Stringify<T>>,
}

impl<T> fmt::Debug for Format<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Format").finish_non_exhaustive()
    }
}

impl<T> Format<T> {
    fn parse_from(&self, path: &Path, text: Option<String>) -> Result<Option<T>, Error> {
        text.map(|text| (self.parse)(&text))
            .transpose()
            .map_err(|e| e.in_file(path))
    }
}

/// Keeps data in a file in any text format, given functions that parse and
/// write it.
///
/// ```no_run
/// use rufdb::RufDBSync;
/// use rufdb::adapters::DataFileSync;
///
/// # fn main() -> Result<(), rufdb::Error> {
/// // One item per line.
/// let file = DataFileSync::new(
///     "todo.txt",
///     |text| Ok(text.lines().map(str::to_owned).collect()),
///     |items: &Vec<String>| Ok(items.join("\n")),
/// );
/// let mut db = RufDBSync::new(file, vec![]);
/// db.read()?;
/// db.update(|items| items.push("buy milk".into()))?;
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct DataFileSync<T> {
    file: TextFileSync,
    format: Format<T>,
}

impl<T> DataFileSync<T> {
    pub fn new(
        path: impl Into<PathBuf>,
        parse: impl Fn(&str) -> Result<T, Error> + Send + Sync + 'static,
        stringify: impl Fn(&T) -> Result<String, Error> + Send + Sync + 'static,
    ) -> Self {
        Self {
            file: TextFileSync::new(path),
            format: Format {
                parse: Box::new(parse),
                stringify: Box::new(stringify),
            },
        }
    }

    /// See [`TextFileSync::durable`].
    pub fn durable(mut self) -> Self {
        self.file = self.file.durable();
        self
    }

    pub fn path(&self) -> &Path {
        self.file.path()
    }
}

impl<T> SyncAdapter<T> for DataFileSync<T> {
    fn read(&self) -> Result<Option<T>, Error> {
        self.format.parse_from(self.path(), self.file.read()?)
    }

    fn write(&self, data: &T) -> Result<(), Error> {
        self.file.write(&(self.format.stringify)(data)?)
    }

    fn lock(&self) -> Result<LockGuard, Error> {
        self.file.lock()
    }
}

/// The async counterpart of [`DataFileSync`]. Writes follow the rules of
/// [`TextFile`].
///
/// Files are read and parsed on Tokio's blocking thread pool. `stringify` runs
/// on the caller's task, because it borrows the data.
#[cfg(feature = "async")]
#[derive(Debug)]
pub struct DataFile<T> {
    file: TextFile,
    format: Arc<Format<T>>,
}

#[cfg(feature = "async")]
impl<T> DataFile<T> {
    pub fn new(
        path: impl Into<PathBuf>,
        parse: impl Fn(&str) -> Result<T, Error> + Send + Sync + 'static,
        stringify: impl Fn(&T) -> Result<String, Error> + Send + Sync + 'static,
    ) -> Self {
        Self {
            file: TextFile::new(path),
            format: Arc::new(Format {
                parse: Box::new(parse),
                stringify: Box::new(stringify),
            }),
        }
    }

    /// See [`TextFile::durable`].
    pub fn durable(mut self) -> Self {
        self.file = self.file.durable();
        self
    }

    pub fn path(&self) -> &Path {
        self.file.path()
    }
}

#[cfg(feature = "async")]
impl<T: Send + 'static> Adapter<T> for DataFile<T> {
    async fn read(&self) -> Result<Option<T>, Error> {
        let path = self.path().to_owned();
        let format = Arc::clone(&self.format);
        blocking(move || format.parse_from(&path, crate::journal::read(&path)?)).await
    }

    fn write(&self, data: &T) -> impl Future<Output = Result<(), Error>> + Send {
        let write = (self.format.stringify)(data).map(|text| self.file.write_owned(text));
        async move { write?.await }
    }

    fn lock(&self) -> impl Future<Output = Result<LockGuard, Error>> + Send {
        self.file.lock()
    }
}
