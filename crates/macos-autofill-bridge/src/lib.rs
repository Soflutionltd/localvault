//! Safe wrappers around the Swift AutoFill store. Every call runs inside the LocalVault process,
//! so it uses the app's own keychain group and app group. Each function may block for a few
//! seconds while macOS answers: call them off the main thread.

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::{CStr, CString, c_char};

    unsafe extern "C" {
        fn lv_autofill_sync(json: *const c_char) -> i32;
        fn lv_autofill_peek_pending() -> *mut c_char;
        fn lv_autofill_free(pointer: *mut c_char);
        fn lv_autofill_clear_pending();
        fn lv_autofill_open_settings() -> i32;
    }

    pub fn sync(payload_json: &str) -> Result<(), String> {
        let json =
            CString::new(payload_json).map_err(|_| "données AutoFill invalides".to_string())?;
        // SAFETY: `json` is a valid NUL-terminated string that outlives the call.
        match unsafe { lv_autofill_sync(json.as_ptr()) } {
            0 => Ok(()),
            1 => Err("données AutoFill invalides".into()),
            _ => Err("macOS n'a pas répondu à temps".into()),
        }
    }

    pub fn peek_pending() -> Option<String> {
        // SAFETY: the bridge returns NULL or a strdup'd string that we free exactly once below.
        unsafe {
            let pointer = lv_autofill_peek_pending();
            if pointer.is_null() {
                return None;
            }
            let text = CStr::from_ptr(pointer).to_string_lossy().into_owned();
            lv_autofill_free(pointer);
            Some(text)
        }
    }

    pub fn clear_pending() {
        // SAFETY: no arguments; the bridge only touches its own files.
        unsafe { lv_autofill_clear_pending() }
    }

    pub fn open_settings() -> Result<(), String> {
        // SAFETY: no arguments; the bridge only asks macOS to open System Settings.
        match unsafe { lv_autofill_open_settings() } {
            0 => Ok(()),
            _ => Err("Le remplissage automatique demande macOS 14 ou plus récent.".into()),
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    const UNAVAILABLE: &str = "Le remplissage automatique macOS n'existe que sur Mac.";

    pub fn sync(_payload_json: &str) -> Result<(), String> {
        Err(UNAVAILABLE.into())
    }

    pub fn peek_pending() -> Option<String> {
        None
    }

    pub fn clear_pending() {}

    pub fn open_settings() -> Result<(), String> {
        Err(UNAVAILABLE.into())
    }
}

pub use imp::{clear_pending, open_settings, peek_pending, sync};
