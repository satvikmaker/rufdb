use std::fmt;

use crate::error::Error;

/// Holds an adapter's lock until dropped.
#[must_use = "dropping the guard releases the lock"]
pub struct LockGuard {
    _held: Box<dyn Send>,
}

impl fmt::Debug for LockGuard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LockGuard").finish_non_exhaustive()
    }
}

impl LockGuard {
    /// Hold a lock by keeping `held`, whose `Drop` releases it, such as a
    /// locked [`File`](std::fs::File). Pass `()` if there is nothing to lock.
    pub fn new(held: impl Send + 'static) -> Self {
        Self {
            _held: Box::new(held),
        }
    }
}

/// Loads and stores the data of a [`RufDBSync`](crate::RufDBSync).
///
/// Implement it to keep a database anywhere you like. See
/// [`DataFileSync`](crate::adapters::DataFileSync) first if all you need is
/// another file format.
pub trait SyncAdapter<T> {
    /// Load the data, or `None` if nothing is stored yet.
    fn read(&self) -> Result<Option<T>, Error>;

    /// Store the data, replacing what was there.
    fn write(&self, data: &T) -> Result<(), Error>;

    /// Keep other writers' [transactions](crate::RufDBSync::transaction) out
    /// until the guard is dropped.
    ///
    /// The default locks nothing, which is right for storage nobody else can
    /// reach.
    fn lock(&self) -> Result<LockGuard, Error> {
        Ok(LockGuard::new(()))
    }
}

impl<T, A: SyncAdapter<T> + ?Sized> SyncAdapter<T> for Box<A> {
    fn read(&self) -> Result<Option<T>, Error> {
        (**self).read()
    }

    fn write(&self, data: &T) -> Result<(), Error> {
        (**self).write(data)
    }

    fn lock(&self) -> Result<LockGuard, Error> {
        (**self).lock()
    }
}

/// Loads and stores the data of a [`RufDB`](crate::RufDB).
///
/// The async counterpart of [`SyncAdapter`]. Implement the methods as plain
/// `async fn`s.
pub trait Adapter<T> {
    /// Load the data, or `None` if nothing is stored yet.
    fn read(&self) -> impl Future<Output = Result<Option<T>, Error>> + Send;

    /// Store the data, replacing what was there.
    fn write(&self, data: &T) -> impl Future<Output = Result<(), Error>> + Send;

    /// Keep other writers' [transactions](crate::RufDB::transaction) out until
    /// the guard is dropped. The default locks nothing.
    fn lock(&self) -> impl Future<Output = Result<LockGuard, Error>> + Send {
        std::future::ready(Ok(LockGuard::new(())))
    }
}
