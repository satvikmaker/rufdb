use std::future::Future;

use crate::error::Error;

/// Holds an adapter's lock until dropped.
pub type LockGuard = Box<dyn Send>;

/// Loads and stores the data of a [`LowSync`](crate::LowSync).
///
/// Implement it to keep a database anywhere you like. See
/// [`DataFileSync`](crate::adapters::DataFileSync) first if all you need is
/// another file format.
pub trait SyncAdapter<T> {
    /// Load the data, or `None` if nothing is stored yet.
    fn read(&self) -> Result<Option<T>, Error>;

    /// Store the data, replacing what was there.
    fn write(&self, data: &T) -> Result<(), Error>;

    /// Keep other writers' [transactions](crate::LowSync::transaction) out
    /// until the guard is dropped.
    ///
    /// The default locks nothing, which is right for storage nobody else can
    /// reach.
    fn lock(&self) -> Result<LockGuard, Error> {
        Ok(Box::new(()))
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

/// Loads and stores the data of a [`Low`](crate::Low).
///
/// The async counterpart of [`SyncAdapter`]. Implement the methods as plain
/// `async fn`s.
pub trait Adapter<T> {
    /// Load the data, or `None` if nothing is stored yet.
    fn read(&self) -> impl Future<Output = Result<Option<T>, Error>> + Send;

    /// Store the data, replacing what was there.
    fn write(&self, data: &T) -> impl Future<Output = Result<(), Error>> + Send;

    /// Keep other writers' [transactions](crate::Low::transaction) out until
    /// the guard is dropped. The default locks nothing.
    fn lock(&self) -> impl Future<Output = Result<LockGuard, Error>> + Send {
        std::future::ready(Ok(Box::new(()) as LockGuard))
    }
}
