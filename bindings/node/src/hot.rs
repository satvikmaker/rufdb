//! The two functions that every update calls. The rest of an update takes so
//! little time that what `#[napi]` generates for them, about ten calls into Node,
//! would be a quarter of it. These make two or three.

use std::ffi::c_void;
use std::ptr;
use std::sync::{Arc, Mutex};

use napi::bindgen_prelude::*;
use napi::sys;
use rufdb::Error;
use rufdb::journal::{Journal, Since};

use crate::js_error;

/// A JavaScript function that has the journal, for as long as it exists.
pub fn function<'env>(
    env: &'env Env,
    journal: &Arc<Mutex<Journal>>,
    call: unsafe extern "C" fn(sys::napi_env, sys::napi_callback_info) -> sys::napi_value,
) -> Result<Unknown<'env>> {
    unsafe extern "C" fn drop_journal(_: sys::napi_env, journal: *mut c_void, _: *mut c_void) {
        // SAFETY: it is from the `into_raw` below, and this is called once.
        drop(unsafe { Arc::from_raw(journal.cast::<Mutex<Journal>>()) });
    }

    let journal = Arc::into_raw(Arc::clone(journal)).cast_mut().cast();
    let mut function = ptr::null_mut();
    // SAFETY: `env` is valid during the call. The journal stays valid until the
    // function is collected.
    unsafe {
        check_status!(sys::napi_create_function(
            env.raw(),
            ptr::null(),
            0,
            Some(call),
            journal,
            &mut function,
        ))?;
        check_status!(sys::napi_add_finalizer(
            env.raw(),
            function,
            journal,
            Some(drop_journal),
            ptr::null_mut(),
            ptr::null_mut(),
        ))?;
        Unknown::from_napi_value(env.raw(), function)
    }
}

/// Throws the error, or returns what `to_value` makes of the result.
///
/// # Safety
///
/// `env` is from Node, for the call in progress.
unsafe fn finish<T>(
    env: sys::napi_env,
    result: std::result::Result<T, Error>,
    to_value: impl FnOnce(T) -> Result<sys::napi_value>,
) -> sys::napi_value {
    let result = result
        .map_err(|e| js_error(&Env::from_raw(env), &e))
        .and_then(to_value);
    result.unwrap_or_else(|e| {
        // SAFETY: as above.
        unsafe { JsError::from(e).throw_into(env) };
        ptr::null_mut()
    })
}

/// Take the lock, if this does not have it yet, and find out what others did to
/// the file. Returns one word if somebody else has the lock, or the file is not
/// there or has to be read again. Otherwise the changes, or `undefined`.
pub unsafe extern "C" fn begin(
    env: sys::napi_env,
    info: sys::napi_callback_info,
) -> sys::napi_value {
    let mut journal = ptr::null_mut();
    // SAFETY: Node calls this with what belongs to the call. The rest is not
    // wanted.
    unsafe {
        let (count, values, this) = (ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
        sys::napi_get_cb_info(env, info, count, values, this, &mut journal);
    }
    // SAFETY: `function` gave it a journal, which is alive as long as itself.
    let journal = unsafe { &*journal.cast::<Mutex<Journal>>() };
    let mut journal = journal.lock().unwrap_or_else(|e| e.into_inner());

    let since = match journal.try_lock() {
        Ok(true) => journal.since().map(|since| match since {
            Since::Unchanged => None,
            Since::Changes(changes) => Some(changes),
            Since::Replaced => Some("replaced".into()),
            Since::Missing => Some("missing".into()),
        }),
        Ok(false) => Ok(Some("busy".into())),
        Err(e) => Err(e),
    };
    // SAFETY: `env` is from Node.
    unsafe {
        finish(env, since, |news| match news {
            None => Ok(ptr::null_mut()),
            Some(news) => String::to_napi_value(env, news),
        })
    }
}

/// Add a change, and let go of the lock. With a second argument, the change is
/// flushed.
pub unsafe extern "C" fn append(
    env: sys::napi_env,
    info: sys::napi_callback_info,
) -> sys::napi_value {
    let mut journal = ptr::null_mut();
    let mut count = 2;
    let mut values = [ptr::null_mut(); 2];
    // SAFETY: Node calls this with what belongs to the call, and there is room
    // for as many values as `count` says.
    unsafe {
        let (values, this) = (values.as_mut_ptr(), ptr::null_mut());
        sys::napi_get_cb_info(env, info, &mut count, values, this, &mut journal);
    }
    // SAFETY: `function` gave it a journal, which is alive as long as itself.
    let journal = unsafe { &*journal.cast::<Mutex<Journal>>() };
    let mut journal = journal.lock().unwrap_or_else(|e| e.into_inner());

    // Nearly all are shorter than this. Then there is no need to ask how long it
    // is.
    let mut short = [0_u8; 1024];
    let mut length = 0;
    // SAFETY: there is room for as many bytes as it says.
    let status = unsafe {
        let buffer = short.as_mut_ptr().cast();
        sys::napi_get_value_string_utf8(env, values[0], buffer, short.len(), &mut length)
    };
    // A character that has no room any more is left out.
    let long;
    let patch = if status == sys::Status::napi_ok && length + 4 < short.len() {
        str::from_utf8(&short[..length]).map_err(Error::custom)
    } else {
        // SAFETY: the value is an argument of this call.
        long = unsafe { String::from_napi_value(env, values[0]) }.map_err(Error::custom);
        long.as_deref().map_err(|e| Error::custom(e.to_string()))
    };
    let result = patch
        .and_then(|patch| journal.append(patch, count > 1))
        .and_then(|()| journal.unlock());
    // SAFETY: `env` is from Node.
    unsafe { finish(env, result, |()| Ok(ptr::null_mut())) }
}
