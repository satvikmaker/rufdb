use std::path::Path;

use crate::core::adapter::SyncAdapter;
use crate::error::RufDbError;

use super::text_file::TextFileSync;

#[cfg(feature = "async")]
use super::text_file::TextFile;
#[cfg(feature = "async")]
use crate::core::adapter::{Adapter, AdapterFuture};

type ParseFn<T> = Box<dyn Fn(&str) -> Result<T, RufDbError> + Send + Sync>;
type StringifyFn<T> = Box<dyn Fn(&T) -> Result<String, RufDbError> + Send + Sync>;

/// Async data file adapter — equivalent to lowdb's `DataFile<T>`.
///
/// Composes a `TextFile` with custom `parse` and `stringify` functions.
/// This is the extensibility layer: use it to support YAML, TOML,
/// MessagePack, encrypted JSON, or any custom format.
///
/// # Example
///
/// One integer per line, instead of JSON:
/// ```
/// use rufdb::RufDbError;
/// use rufdb::adapters::DataFile;
///
/// let adapter = DataFile::new(
///     "counts.txt",
///     |text: &str| {
///         text.lines()
///             .map(|line| line.parse::<u32>().map_err(|e| RufDbError::Custom(e.to_string())))
///             .collect::<Result<Vec<u32>, _>>()
///     },
///     |counts: &Vec<u32>| {
///         Ok(counts.iter().map(u32::to_string).collect::<Vec<_>>().join("\n"))
///     },
/// );
/// ```
#[cfg(feature = "async")]
pub struct DataFile<T>
where
    T: Send + Sync,
{
    text_adapter: TextFile,
    parse: ParseFn<T>,
    stringify: StringifyFn<T>,
}

#[cfg(feature = "async")]
impl<T> DataFile<T>
where
    T: Send + Sync,
{
    pub fn new<P, PFn, SFn>(filename: P, parse: PFn, stringify: SFn) -> Self
    where
        P: AsRef<Path>,
        PFn: Fn(&str) -> Result<T, RufDbError> + Send + Sync + 'static,
        SFn: Fn(&T) -> Result<String, RufDbError> + Send + Sync + 'static,
    {
        Self {
            text_adapter: TextFile::new(filename),
            parse: Box::new(parse),
            stringify: Box::new(stringify),
        }
    }
}

#[cfg(feature = "async")]
impl<T> Adapter<T> for DataFile<T>
where
    T: Send + Sync,
{
    fn read(&self) -> AdapterFuture<'_, Option<T>> {
        Box::pin(async {
            let text = self.text_adapter.read().await?;
            match text {
                None => Ok(None),
                Some(s) => {
                    let parsed = (self.parse)(&s)?;
                    Ok(Some(parsed))
                }
            }
        })
    }

    fn write(&self, data: &T) -> AdapterFuture<'_, ()> {
        let serialized = (self.stringify)(data);
        Box::pin(async {
            let s = serialized?;
            self.text_adapter.write(&s).await
        })
    }
}

/// Synchronous data file adapter — equivalent to lowdb's `DataFileSync<T>`.
///
/// Composes a `TextFileSync` with custom `parse` and `stringify` functions.
pub struct DataFileSync<T> {
    text_adapter: TextFileSync,
    parse: ParseFn<T>,
    stringify: StringifyFn<T>,
}

impl<T> DataFileSync<T> {
    pub fn new<P, PFn, SFn>(filename: P, parse: PFn, stringify: SFn) -> Self
    where
        P: AsRef<Path>,
        PFn: Fn(&str) -> Result<T, RufDbError> + Send + Sync + 'static,
        SFn: Fn(&T) -> Result<String, RufDbError> + Send + Sync + 'static,
    {
        Self {
            text_adapter: TextFileSync::new(filename),
            parse: Box::new(parse),
            stringify: Box::new(stringify),
        }
    }
}

impl<T> SyncAdapter<T> for DataFileSync<T> {
    fn read(&self) -> Result<Option<T>, RufDbError> {
        let text = self.text_adapter.read()?;
        match text {
            None => Ok(None),
            Some(s) => {
                let parsed = (self.parse)(&s)?;
                Ok(Some(parsed))
            }
        }
    }

    fn write(&self, data: &T) -> Result<(), RufDbError> {
        let s = (self.stringify)(data)?;
        self.text_adapter.write(&s)
    }
}
