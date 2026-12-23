use crate::adapter::{Adapter, SyncAdapter};
#[cfg(feature = "async")]
use crate::adapters::JsonFile;
use crate::adapters::JsonFileSync;
use crate::error::Error;

/// A database: your data in memory, and an adapter that loads and stores it.
///
/// ```
/// use rufdb::RufDBSync;
/// use rufdb::adapters::MemorySync;
///
/// # fn main() -> Result<(), rufdb::Error> {
/// let mut db = RufDBSync::new(MemorySync::new(), vec!["a"]);
/// db.data.push("b");
/// db.write()?;
/// db.update(|items| items.push("c"))?;
/// assert_eq!(db.data, ["a", "b", "c"]);
/// # Ok(())
/// # }
/// ```
///
/// The adapter is a JSON file unless the type names another, so what
/// [`open`](crate::open) returns is a `RufDBSync<T>`:
///
/// ```no_run
/// struct App {
///     visits: rufdb::RufDBSync<u64>,
/// }
///
/// # fn main() -> Result<(), rufdb::Error> {
/// let app = App { visits: rufdb::open("visits.json", 0)? };
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct RufDBSync<T, A = JsonFileSync<T>> {
    pub adapter: A,
    pub data: T,
}

impl<T, A: SyncAdapter<T>> RufDBSync<T, A> {
    /// Pair an adapter with the data to use until something is stored.
    /// Touches no storage; call [`read`](Self::read) to load.
    pub fn new(adapter: A, default_data: T) -> Self {
        Self {
            adapter,
            data: default_data,
        }
    }

    /// Load the stored data. Keeps the current data if nothing is stored yet.
    pub fn read(&mut self) -> Result<(), Error> {
        if let Some(data) = self.adapter.read()? {
            self.data = data;
        }
        Ok(())
    }

    /// Store the current data.
    pub fn write(&self) -> Result<(), Error> {
        self.adapter.write(&self.data)
    }

    /// Change the data, then store it.
    ///
    /// If storing fails, the change stays in `data`. Use
    /// [`transaction`](Self::transaction) for all-or-nothing.
    pub fn update(&mut self, change: impl FnOnce(&mut T)) -> Result<(), Error> {
        change(&mut self.data);
        self.write()
    }

    /// Read, change and store as one step. The adapter's
    /// [`lock`](SyncAdapter::lock) keeps other transactions out, in this process
    /// or another. Of the adapters in this crate, only the file ones lock.
    ///
    /// The closure gets the data as it is stored now, without the changes to
    /// `data` that were not stored. If nothing is stored yet, it gets a copy of
    /// `data`. If it returns an error, or storing fails, neither the storage nor
    /// `data` changes.
    ///
    /// A transaction inside another one on the same file waits for it forever.
    ///
    /// ```no_run
    /// # fn main() -> Result<(), rufdb::Error> {
    /// let mut db = rufdb::open("stock.json", 10_u32)?;
    ///
    /// let left = db.transaction(|stock| {
    ///     *stock = stock.checked_sub(1).ok_or_else(|| rufdb::Error::custom("sold out"))?;
    ///     Ok(*stock)
    /// })?;
    /// println!("{left} left");
    /// # Ok(())
    /// # }
    /// ```
    pub fn transaction<R>(
        &mut self,
        change: impl FnOnce(&mut T) -> Result<R, Error>,
    ) -> Result<R, Error>
    where
        T: Clone,
    {
        let _lock = self.adapter.lock()?;
        let mut next = self.adapter.read()?.unwrap_or_else(|| self.data.clone());
        let result = change(&mut next)?;
        self.adapter.write(&next)?;
        self.data = next;
        Ok(result)
    }
}

/// The async counterpart of [`RufDBSync`]. A `RufDB<T>` is what
/// [`open_async`](crate::open_async) returns.
///
/// ```
/// use rufdb::RufDB;
/// use rufdb::adapters::Memory;
///
/// # async fn example() -> Result<(), rufdb::Error> {
/// let mut db = RufDB::new(Memory::new(), 0);
/// db.update(|n| *n += 1).await?;
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct RufDB<T, #[cfg(feature = "async")] A = JsonFile<T>, #[cfg(not(feature = "async"))] A> {
    pub adapter: A,
    pub data: T,
}

impl<T, A: Adapter<T>> RufDB<T, A> {
    /// Pair an adapter with the data to use until something is stored.
    /// Touches no storage; call [`read`](Self::read) to load.
    pub fn new(adapter: A, default_data: T) -> Self {
        Self {
            adapter,
            data: default_data,
        }
    }

    /// Load the stored data. Keeps the current data if nothing is stored yet.
    pub async fn read(&mut self) -> Result<(), Error> {
        if let Some(data) = self.adapter.read().await? {
            self.data = data;
        }
        Ok(())
    }

    /// Store the current data.
    pub async fn write(&self) -> Result<(), Error> {
        self.adapter.write(&self.data).await
    }

    /// Change the data, then store it.
    ///
    /// If storing fails, the change stays in `data`. Use
    /// [`transaction`](Self::transaction) for all-or-nothing.
    pub async fn update(&mut self, change: impl FnOnce(&mut T)) -> Result<(), Error> {
        change(&mut self.data);
        self.write().await
    }

    /// Read, change and store as one step. See [`RufDBSync::transaction`].
    pub async fn transaction<R>(
        &mut self,
        change: impl FnOnce(&mut T) -> Result<R, Error>,
    ) -> Result<R, Error>
    where
        T: Clone,
    {
        let _lock = self.adapter.lock().await?;
        let stored = self.adapter.read().await?;
        let mut next = stored.unwrap_or_else(|| self.data.clone());
        let result = change(&mut next)?;
        self.adapter.write(&next).await?;
        self.data = next;
        Ok(result)
    }
}

/// Another name for [`RufDBSync`], from lowdb, and the only one before 3.0.
pub type LowSync<T, A = JsonFileSync<T>> = RufDBSync<T, A>;

/// Another name for [`RufDB`], from lowdb, and the only one before 3.0.
#[cfg(feature = "async")]
pub type Low<T, A = JsonFile<T>> = RufDB<T, A>;

/// Another name for [`RufDB`], from lowdb, and the only one before 3.0.
#[cfg(not(feature = "async"))]
pub type Low<T, A> = RufDB<T, A>;
