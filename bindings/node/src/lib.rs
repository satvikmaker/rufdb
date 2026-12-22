//! The native half of the `rufdb` npm package: files, and nothing else.
//!
//! `index.js` builds the public API on top. JSON is left to V8, which builds
//! JavaScript values without a native call for each.

use std::io::{self, ErrorKind};

use napi::JsValue;
use napi::bindgen_prelude::{Env, Error, PromiseRaw, Result, ToNapiValue};
use napi_derive::napi;
use rufdb::adapters;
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

    #[napi]
    pub fn lock<'env>(&self, env: &'env Env) -> Result<PromiseRaw<'env, Lock>> {
        let file = self.0.clone();
        promise(env, async move { Ok(Lock(Some(file.lock().await?))) })
    }
}
