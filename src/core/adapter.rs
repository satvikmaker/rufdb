use std::future::Future;
use std::pin::Pin;

use crate::error::RufDbError;

/// The boxed future every async adapter method returns.
///
/// `Adapter` cannot use `async fn` and stay object-safe, so both methods hand
/// back a boxed future explicitly. This names that shape once. Implementors
/// still build it with `Box::pin(async { .. })`.
pub type AdapterFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, RufDbError>> + Send + 'a>>;

/// Async adapter trait — equivalent to lowdb's `Adapter<T>` interface.
///
/// `read()` returns `Ok(None)` when no data exists yet (e.g., file not found).
/// `write()` persists the full data object.
pub trait Adapter<T>: Send + Sync
where
    T: Send + Sync,
{
    fn read(&self) -> AdapterFuture<'_, Option<T>>;
    fn write(&self, data: &T) -> AdapterFuture<'_, ()>;
}

/// Blanket impl: `Box<dyn Adapter<T>>` is itself an `Adapter<T>`.
/// This enables type-erased adapters (needed for the `_auto` preset variants).
impl<T> Adapter<T> for Box<dyn Adapter<T>>
where
    T: Send + Sync,
{
    fn read(&self) -> AdapterFuture<'_, Option<T>> {
        (**self).read()
    }

    fn write(&self, data: &T) -> AdapterFuture<'_, ()> {
        (**self).write(data)
    }
}

/// Synchronous adapter trait — equivalent to lowdb's `SyncAdapter<T>` interface.
///
/// `read()` returns `Ok(None)` when no data exists yet.
/// `write()` persists the full data object.
pub trait SyncAdapter<T>: Send + Sync {
    fn read(&self) -> Result<Option<T>, RufDbError>;
    fn write(&self, data: &T) -> Result<(), RufDbError>;
}

/// Blanket impl: `Box<dyn SyncAdapter<T>>` is itself a `SyncAdapter<T>`.
impl<T> SyncAdapter<T> for Box<dyn SyncAdapter<T>> {
    fn read(&self) -> Result<Option<T>, RufDbError> {
        (**self).read()
    }

    fn write(&self, data: &T) -> Result<(), RufDbError> {
        (**self).write(data)
    }
}
