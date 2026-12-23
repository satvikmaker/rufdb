//! The native half of the `rufdb` npm package: files, and nothing else.
//!
//! `index.js` builds the public API on top. JSON is left to V8, which builds
//! JavaScript values without a native call for each.

mod hot;

use std::io::{self, ErrorKind};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use napi::JsValue;
use napi::bindgen_prelude::{Env, Error, Object, PromiseRaw, Result, ToNapiValue};
use napi_derive::napi;
use rufdb::adapters;
use rufdb::journal;
use rufdb::{Adapter, LockGuard, SyncAdapter};

/// System errors that have no `ErrorKind`, or share one that Node tells apart.
#[cfg(unix)]
const SYSTEM_CODES: [(i32, &str); 4] = [
    (libc::EPERM, "EPERM"),
    (libc::ELOOP, "ELOOP"),
    (libc::EMFILE, "EMFILE"),
    (libc::ENFILE, "ENFILE"),
];
/// Too many open files, access denied, and two kinds of "in use".
#[cfg(windows)]
const SYSTEM_CODES: [(i32, &str); 4] = [(4, "EMFILE"), (5, "EPERM"), (32, "EBUSY"), (33, "EBUSY")];

/// The `code` that `node:fs` gives this error, or `EIO` for a kind not listed.
fn code(error: &io::Error) -> &'static str {
    let system = SYSTEM_CODES
        .iter()
        .find(|(number, _)| error.raw_os_error() == Some(*number));
    if let Some((_, code)) = system {
        return code;
    }
    match error.kind() {
        ErrorKind::NotFound => "ENOENT",
        ErrorKind::PermissionDenied => "EACCES",
        ErrorKind::IsADirectory => "EISDIR",
        ErrorKind::NotADirectory => "ENOTDIR",
        ErrorKind::InvalidFilename => "ENAMETOOLONG",
        ErrorKind::StorageFull => "ENOSPC",
        ErrorKind::QuotaExceeded => "EDQUOT",
        ErrorKind::ReadOnlyFilesystem => "EROFS",
        ErrorKind::AlreadyExists => "EEXIST",
        ErrorKind::ResourceBusy => "EBUSY",
        ErrorKind::InvalidInput => "ERR_INVALID_ARG_VALUE",
        ErrorKind::InvalidData => "ERR_ENCODING_INVALID_ENCODED_DATA",
        _ => "EIO",
    }
}

/// Give the error the `code` and `path` that Node's own `fs` errors have.
fn js_error(env: &Env, error: &rufdb::Error) -> Error {
    let code = match error {
        rufdb::Error::Io { source, .. } => code(source),
        _ => "EIO",
    };
    let build = || {
        let mut object = env.create_error(Error::from_reason(error.to_string()))?;
        object.set("code", code)?;
        object.set("path", error.path().and_then(|path| path.to_str()))?;
        Ok(Error::from(object.to_unknown()))
    };
    // Should that fail, the message is still the one that matters.
    build().unwrap_or_else(|_: Error| Error::from_reason(error.to_string()))
}

fn promise<'env, T: Send + ToNapiValue + 'static>(
    env: &'env Env,
    work: impl Future<Output = std::result::Result<T, rufdb::Error>> + Send + 'static,
) -> Result<PromiseRaw<'env, T>> {
    env.spawn_future_with_callback(async { Ok(work.await) }, |env, result| {
        result.map_err(|e| js_error(env, &e))
    })
}

/// A held lock. Released when JavaScript says so, or drops it.
#[napi]
pub struct Lock(Option<LockGuard>);

#[napi]
impl Lock {
    #[napi]
    pub fn release(&mut self) {
        self.0 = None;
    }
}

#[napi]
pub struct TextFileSync(adapters::TextFileSync);

#[napi]
impl TextFileSync {
    #[napi(constructor)]
    pub fn new(path: String, durable: bool) -> Self {
        let file = adapters::TextFileSync::new(path);
        Self(if durable { file.durable() } else { file })
    }

    #[napi]
    pub fn read(&self, env: &Env) -> Result<Option<String>> {
        self.0.read().map_err(|e| js_error(env, &e))
    }

    #[napi]
    pub fn write(&self, env: &Env, text: String) -> Result<()> {
        self.0.write(&text).map_err(|e| js_error(env, &e))
    }

    /// Write JSON that has no layout yet.
    #[napi]
    pub fn write_json(&self, env: &Env, json: String) -> Result<()> {
        journal::lay_out(&json)
            .and_then(|text| self.0.write(&text))
            .map_err(|e| js_error(env, &e))
    }

    #[napi]
    pub fn lock(&self, env: &Env) -> Result<Lock> {
        let guard = self.0.lock().map_err(|e| js_error(env, &e))?;
        Ok(Lock(Some(guard)))
    }
}

#[napi]
pub struct TextFile(adapters::TextFile);

#[napi]
impl TextFile {
    #[napi(constructor)]
    pub fn new(path: String, durable: bool) -> Self {
        let file = adapters::TextFile::new(path);
        Self(if durable { file.durable() } else { file })
    }

    #[napi]
    pub fn read<'env>(&self, env: &'env Env) -> Result<PromiseRaw<'env, Option<String>>> {
        let file = self.0.clone();
        promise(env, async move { file.read().await })
    }

    #[napi]
    pub fn write<'env>(&self, env: &'env Env, text: String) -> Result<PromiseRaw<'env, ()>> {
        promise(env, self.0.write_owned(text))
    }

    /// Write JSON that has no layout yet.
    #[napi]
    pub fn write_json<'env>(&self, env: &'env Env, json: String) -> Result<PromiseRaw<'env, ()>> {
        promise(env, self.0.write_json_owned(json))
    }

    #[napi]
    pub fn lock<'env>(&self, env: &'env Env) -> Result<PromiseRaw<'env, Lock>> {
        let file = self.0.clone();
        promise(env, async move { Ok(Lock(Some(file.lock().await?))) })
    }
}

/// Run blocking work on the thread pool.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> std::result::Result<T, rufdb::Error> + Send + 'static,
) -> std::result::Result<T, rufdb::Error> {
    let result = napi::tokio::task::spawn_blocking(work).await;
    result.unwrap_or_else(|e| Err(rufdb::Error::custom(e)))
}

fn read(journal: &mut journal::Journal) -> std::result::Result<Option<Vec<String>>, rufdb::Error> {
    let read = journal.read()?;
    Ok(read.map(|(text, changes)| vec![text, changes]))
}

/// See `rufdb::journal`. `index.js` takes care that only one operation at a time
/// uses it.
#[napi]
pub struct Journal {
    journal: Arc<Mutex<journal::Journal>>,
    path: PathBuf,
    durable: bool,
}

impl Journal {
    fn get(&self) -> MutexGuard<'_, journal::Journal> {
        self.journal.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[napi]
impl Journal {
    #[napi(constructor)]
    pub fn new(env: &Env, path: String, durable: bool) -> Result<Self> {
        let path = PathBuf::from(path);
        let journal = journal::Journal::new(&path, durable).map_err(|e| js_error(env, &e))?;
        Ok(Self {
            path: journal.path().to_owned(),
            journal: Arc::new(Mutex::new(journal)),
            durable,
        })
    }

    #[napi(getter)]
    pub fn path(&self) -> String {
        self.path.to_string_lossy().into_owned()
    }

    #[napi(getter)]
    pub fn durable(&self) -> bool {
        self.durable
    }

    /// The text of the file, and the changes that are not in it yet.
    #[napi]
    pub fn read_sync(&self, env: &Env) -> Result<Option<Vec<String>>> {
        read(&mut self.get()).map_err(|e| js_error(env, &e))
    }

    #[napi]
    pub fn read<'env>(&self, env: &'env Env) -> Result<PromiseRaw<'env, Option<Vec<String>>>> {
        let journal = Arc::clone(&self.journal);
        promise(
            env,
            blocking(move || read(&mut journal.lock().unwrap_or_else(|e| e.into_inner()))),
        )
    }

    /// `begin` and `append`: see the `hot` module.
    #[napi]
    pub fn hot<'env>(&self, env: &'env Env) -> Result<Object<'env>> {
        let mut functions = Object::new(env)?;
        functions.set("begin", hot::function(env, &self.journal, hot::begin)?)?;
        functions.set("append", hot::function(env, &self.journal, hot::append)?)?;
        Ok(functions)
    }

    #[napi]
    pub fn wait_for_lock_sync(&self, env: &Env) -> Result<()> {
        let lock = journal::Journal::wait_for_lock(&self.path).map_err(|e| js_error(env, &e))?;
        self.get().locked_with(lock);
        Ok(())
    }

    #[napi]
    pub fn wait_for_lock<'env>(&self, env: &'env Env) -> Result<PromiseRaw<'env, ()>> {
        let (journal, path) = (Arc::clone(&self.journal), self.path.clone());
        let (sender, receiver) = napi::tokio::sync::oneshot::channel();
        // Not on the pool: see `wait_for_lock` in the `rufdb` crate.
        std::thread::spawn(move || {
            let lock = journal::Journal::wait_for_lock(&path);
            let _ = sender.send(lock.map(|lock| {
                let mut journal = journal.lock().unwrap_or_else(|e| e.into_inner());
                journal.locked_with(lock);
            }));
        });
        promise(env, async {
            receiver.await.expect("the thread always sends")
        })
    }

    #[napi]
    pub fn replace(&self, env: &Env, json: String) -> Result<()> {
        let mut journal = self.get();
        journal::lay_out(&json)
            .and_then(|text| journal.replace(&text))
            .and_then(|()| journal.unlock())
            .map_err(|e| js_error(env, &e))
    }

    #[napi]
    pub fn unlock(&self, env: &Env) -> Result<()> {
        self.get().unlock().map_err(|e| js_error(env, &e))
    }

    #[napi]
    pub fn forget(&self) {
        self.get().forget();
    }

    /// Make sure that what was appended survives a power cut.
    #[napi]
    pub fn flush<'env>(&self, env: &'env Env) -> Result<PromiseRaw<'env, ()>> {
        let flush = self.get().flush();
        promise(env, blocking(flush))
    }

    #[napi]
    pub fn close_sync(&self, env: &Env) -> Result<()> {
        let close = self.get().close();
        close
            .and_then(|close| close())
            .map_err(|e| js_error(env, &e))
    }

    #[napi]
    pub fn close<'env>(&self, env: &'env Env) -> Result<PromiseRaw<'env, ()>> {
        let close = self.get().close();
        promise(env, blocking(move || close?()))
    }
}

/// Put the changes that are only in journals in their JSON files.
#[napi]
pub fn fold_all() {
    journal::fold_all();
}
