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
        fn lv_autofill_acknowledge_pending(json: *const c_char);
        fn lv_autofill_open_settings() -> i32;
        fn lv_autofill_is_enabled() -> i32;
        fn lv_autofill_request_enable() -> i32;
    }

    /// `Some(true)` when LocalVault is an active AutoFill provider, `None` without an answer.
    pub fn is_enabled() -> Option<bool> {
        // SAFETY: no arguments; the bridge only reads the AutoFill state from macOS.
        match unsafe { lv_autofill_is_enabled() } {
            1 => Some(true),
            0 => Some(false),
            _ => None,
        }
    }

    /// Shows macOS's own prompt to turn LocalVault on (macOS 15+). Blocks until the person
    /// answers. `Ok(None)` before macOS 15, where only System Settings can do it.
    pub fn request_enable() -> Result<Option<bool>, String> {
        // SAFETY: no arguments; the bridge only asks macOS to show its prompt.
        match unsafe { lv_autofill_request_enable() } {
            1 => Ok(Some(true)),
            0 => Ok(Some(false)),
            2 => Ok(None),
            _ => Err("macOS n'a pas répondu à la demande d'activation.".into()),
        }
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

    pub fn acknowledge_pending(keys: &str) {
        if let Ok(json) = CString::new(keys) {
            // SAFETY: the JSON is NUL-terminated and lives for the synchronous call.
            unsafe { lv_autofill_acknowledge_pending(json.as_ptr()) }
        }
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

    pub fn acknowledge_pending(_keys: &str) {}

    pub fn open_settings() -> Result<(), String> {
        Err(UNAVAILABLE.into())
    }

    pub fn is_enabled() -> Option<bool> {
        None
    }

    pub fn request_enable() -> Result<Option<bool>, String> {
        Err(UNAVAILABLE.into())
    }
}

pub use imp::{acknowledge_pending, is_enabled, open_settings, peek_pending, request_enable, sync};

/// System services through Apple's APIs (ServiceManagement, NSWorkspace, IOKit, security-scoped
/// bookmarks), usable inside the App Sandbox of the Mac App Store edition.
#[cfg(target_os = "macos")]
pub mod system {
    use std::ffi::{CString, c_char};
    use std::path::Path;

    unsafe extern "C" {
        fn lv_open_url(url: *const c_char) -> i32;
        fn lv_open_path(path: *const c_char, reveal: i32) -> i32;
        fn lv_login_item_set(enabled: i32) -> i32;
        fn lv_keep_awake_begin() -> u32;
        fn lv_keep_awake_end(assertion: u32);
        fn lv_folder_access_remember(path: *const c_char) -> i32;
        fn lv_folder_access_restore_all() -> i32;
    }

    fn c_path(path: &Path) -> Result<CString, String> {
        CString::new(path.to_string_lossy().as_bytes()).map_err(|_| "chemin invalide".to_string())
    }

    pub fn open_url(url: &str) -> Result<(), String> {
        let url = CString::new(url).map_err(|_| "adresse invalide".to_string())?;
        // SAFETY: `url` is a valid NUL-terminated string that outlives the call.
        match unsafe { lv_open_url(url.as_ptr()) } {
            0 => Ok(()),
            1 => Err("adresse invalide".into()),
            _ => Err("macOS n'a pas pu ouvrir l'adresse".into()),
        }
    }

    pub fn open_path(path: &Path, reveal: bool) -> Result<(), String> {
        let path = c_path(path)?;
        // SAFETY: `path` is a valid NUL-terminated string that outlives the call.
        match unsafe { lv_open_path(path.as_ptr(), i32::from(reveal)) } {
            0 => Ok(()),
            _ => Err("ouverture dans le Finder impossible".into()),
        }
    }

    pub fn set_login_item(enabled: bool) -> Result<(), String> {
        // SAFETY: plain integer argument; the bridge only calls SMAppService.
        match unsafe { lv_login_item_set(i32::from(enabled)) } {
            0 => Ok(()),
            1 => Err("demande macOS 13 ou plus récent".into()),
            _ => Err("refusée par macOS (Réglages Système > Ouverture)".into()),
        }
    }

    pub fn keep_awake_begin() -> Option<u32> {
        // SAFETY: no arguments; returns an IOPM assertion id or 0.
        let assertion = unsafe { lv_keep_awake_begin() };
        (assertion != 0).then_some(assertion)
    }

    pub fn keep_awake_end(assertion: u32) {
        // SAFETY: releases an assertion id previously returned by `keep_awake_begin`.
        unsafe { lv_keep_awake_end(assertion) }
    }

    pub fn remember_folder_access(path: &Path) -> Result<(), String> {
        let path = c_path(path)?;
        // SAFETY: `path` is a valid NUL-terminated string that outlives the call.
        match unsafe { lv_folder_access_remember(path.as_ptr()) } {
            0 => Ok(()),
            _ => Err("macOS n'a pas accordé l'accès durable à ce dossier".into()),
        }
    }

    /// Reopens every folder the person picked earlier. Folders that moved or were deleted
    /// stay closed: the sync then reports them as unreachable.
    pub fn restore_folder_access() {
        // SAFETY: no arguments; the bridge reads its own preferences.
        let failed = unsafe { lv_folder_access_restore_all() };
        if failed > 0 {
            eprintln!("LocalVault: {failed} dossier(s) autorisé(s) introuvable(s).");
        }
    }
}
