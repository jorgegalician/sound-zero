//! Narrow `extern "C"` FFI bridge between the Rust core (`sz-model`) and the native macOS
//! `SwiftUI` app (`app/`).
//! Thread: Main thread only.

use core::ffi::{CStr, c_char};
use std::ffi::CString;
use sz_model::AppState;
use sz_model::reducer::{Event, reduce};
use sz_model::storage::serialize_state;

/// Opaque handle owned by the `SwiftUI` host on the Main thread.
#[derive(Debug)]
pub struct SzHandle {
    state: AppState,
}

#[unsafe(no_mangle)]
pub extern "C" fn sz_handle_new() -> *mut SzHandle {
    Box::into_raw(Box::new(SzHandle {
        state: AppState::initial(),
    }))
}

/// # Safety
/// `handle` must be a valid pointer returned by `sz_handle_new` and not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sz_handle_free(handle: *mut SzHandle) {
    if !handle.is_null() {
        // SAFETY: pointer originated from `Box::into_raw` in `sz_handle_new`.
        let _ = unsafe { Box::from_raw(handle) };
    }
}

/// Returns a newly allocated UTF-8 JSON snapshot string. Caller frees via `sz_string_free`.
/// # Safety
/// `handle` must be a valid non-null pointer from `sz_handle_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sz_state_snapshot_json(handle: *const SzHandle) -> *mut c_char {
    let Some(h) = (unsafe { handle.as_ref() }) else {
        return core::ptr::null_mut();
    };
    let Ok(json) = serialize_state(&h.state) else {
        return core::ptr::null_mut();
    };
    CString::new(json).map_or(core::ptr::null_mut(), CString::into_raw)
}

/// Dispatches a JSON-encoded `Event`. Returns `0` on success, non-zero on validation/parse error.
/// # Safety
/// `handle` and `event_json` must be valid non-null pointers (`event_json` NUL-terminated UTF-8).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sz_dispatch_event_json(
    handle: *mut SzHandle,
    event_json: *const c_char,
) -> i32 {
    let (Some(h), false) = (unsafe { handle.as_mut() }, event_json.is_null()) else {
        return -1;
    };
    let Ok(raw) = (unsafe { CStr::from_ptr(event_json) }).to_str() else {
        return -2;
    };
    let Ok(event) = serde_json::from_str::<Event>(raw) else {
        return -3;
    };
    match reduce(&h.state, event) {
        Ok((next, _effects)) => {
            h.state = next;
            0
        }
        Err(_) => -4,
    }
}

/// Frees a C string returned by `sz_state_snapshot_json`.
/// # Safety
/// `ptr` must be null or a pointer returned by `sz_state_snapshot_json`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sz_string_free(ptr: *mut c_char) {
    if !ptr.is_null() {
        // SAFETY: pointer originated from `CString::into_raw`.
        let _ = unsafe { CString::from_raw(ptr) };
    }
}
