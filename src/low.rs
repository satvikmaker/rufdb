use crate::adapter::{Adapter, SyncAdapter};
use crate::error::Error;

/// A database: your data in memory, and an adapter that loads and stores it.
///
/// ```
/// use rufdb::LowSync;
/// use rufdb::adapters::MemorySync;
///
/// # fn main() -> Result<(), rufdb::Error> {
/// let mut db = LowSync::new(MemorySync::new(), vec!["a"]);
/// db.data.push("b");
/// db.write()?;
/// db.update(|items| items.push("c"))?;
/// assert_eq!(db.data, ["a", "b", "c"]);
/// # Ok(())
/// # }
/// ```
pub struct LowSync<T, A> {
    pub adapter: A,
    pub data: T,
}

impl<T, A: SyncAdapter<T>> LowSync<T, A> {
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

/// The async counterpart of [`LowSync`].
///
/// ```
/// use rufdb::Low;
/// use rufdb::adapters::Memory;
///
/// # async fn example() -> Result<(), rufdb::Error> {
/// let mut db = Low::new(Memory::new(), 0);
/// db.update(|n| *n += 1).await?;
/// # Ok(())
/// # }
/// ```
pub struct Low<T, A> {
    pub adapter: A,
    pub data: T,
}

impl<T, A: Adapter<T>> Low<T, A> {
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

    /// Read, change and store as one step. See [`LowSync::transaction`].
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
