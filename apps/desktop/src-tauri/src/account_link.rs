//! One unlock opens every account of this device, as 1Password does for the accounts of one
//! person. A random link secret, kept in memory only while an account is open, is stored on disk
//! once per account, encrypted with a key only that unlocked account can derive. Each account's
//! master password is stored encrypted with the link secret. Opening any account therefore
//! recovers the secret, then the other passwords, and opens the other accounts.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use vault_core::Store;
use zeroize::Zeroizing;

use crate::settings::primary_db_path;
use crate::{AppState, bind_account_store, resolve_account_path, ui, with_account_store};

static LINK_SECRET: Mutex<Option<Zeroizing<[u8; 32]>>> = Mutex::new(None);

/// Accounts being opened right now by another account's unlock, for the activity log.
static OPENING_LINKED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// This account is being opened by the unlock of another account of this device.
pub(crate) fn is_opening_linked(account_id: &str) -> bool {
    OPENING_LINKED
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .iter()
        .any(|id| id == account_id)
}

fn links_dir() -> Option<PathBuf> {
    primary_db_path()
        .parent()
        .map(|parent| parent.join("account-links"))
}

/// Account ids become file names: anything but letters, digits and dashes is refused.
fn file_for(kind: &str, account_id: &str) -> Option<PathBuf> {
    if account_id.is_empty()
        || !account_id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
    {
        return None;
    }
    links_dir().map(|dir| dir.join(format!("{kind}-{account_id}.bin")))
}

fn wrap_context(account_id: &str) -> Vec<u8> {
    format!("localvault-account-link-v1|secret|{account_id}").into_bytes()
}

fn password_context(account_id: &str) -> Vec<u8> {
    format!("localvault-account-link-v1|password|{account_id}").into_bytes()
}

fn write_link_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(dir).map_err(|err| err.to_string())?;
    }
    crate::write_private_file(path, bytes)
}

fn current_secret() -> Option<Zeroizing<[u8; 32]>> {
    LINK_SECRET
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clone()
}

/// Another account of this device already keeps the link secret (this account's own file, maybe
/// left over from an identity that no longer exists, does not count).
fn another_wrap_exists(account_id: &str) -> bool {
    let Some(dir) = links_dir() else {
        return false;
    };
    let own = format!("key-{account_id}.bin");
    std::fs::read_dir(dir)
        .map(|entries| {
            entries.flatten().any(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                name.starts_with("key-") && name != own
            })
        })
        .unwrap_or(false)
}

fn unwrap_secret(account_id: &str, key: &[u8; 32]) -> Option<Zeroizing<[u8; 32]>> {
    let sealed = std::fs::read(file_for("key", account_id)?).ok()?;
    let plain = Zeroizing::new(vault_core::open_local(key, &wrap_context(account_id), &sealed).ok()?);
    if plain.len() != 32 {
        return None;
    }
    let mut secret = Zeroizing::new([0u8; 32]);
    secret.copy_from_slice(&plain);
    Some(secret)
}

fn wrap_secret(account_id: &str, key: &[u8; 32], secret: &[u8; 32]) -> Result<(), String> {
    let path = file_for("key", account_id).ok_or("compte inconnu")?;
    let sealed = ui(vault_core::seal_local(key, &wrap_context(account_id), secret))?;
    write_link_file(&path, &sealed)
}

/// Makes this account's file hold the given secret, replacing a stale or different one.
fn ensure_wrapped(account_id: &str, key: &[u8; 32], secret: &[u8; 32]) -> Result<(), String> {
    match unwrap_secret(account_id, key) {
        Some(held) if *held == *secret => Ok(()),
        _ => wrap_secret(account_id, key, secret),
    }
}

/// After an account opened with its master password (typed or released by Touch ID): keeps
/// what lets the next unlock of any account of this device open this one too.
pub(crate) fn remember(state: &AppState, account_id: &str, password: &str) -> Result<(), String> {
    let key = with_account_store(state, account_id, |store| ui(store.account_link_key()))?;
    let other_keys: Vec<(String, Zeroizing<[u8; 32]>)> = crate::ordered_unlocked_account_ids(state)
        .into_iter()
        .filter(|other| other != account_id)
        .filter_map(|other| {
            let other_key = with_account_store(state, &other, |store| ui(store.account_link_key())).ok()?;
            Some((other, other_key))
        })
        .collect();
    // One unlock at a time decides the secret, so two accounts opening together never pick two.
    let mut held = LINK_SECRET.lock().unwrap_or_else(|err| err.into_inner());
    if held.is_none() {
        *held = unwrap_secret(account_id, &key);
    }
    if held.is_none() {
        for (other, other_key) in &other_keys {
            if let Some(secret) = unwrap_secret(other, other_key) {
                *held = Some(secret);
                break;
            }
        }
    }
    // The first account linked on this device creates the secret. When a locked account already
    // keeps one, this account gets it the next time that account opens.
    if held.is_none() && !another_wrap_exists(account_id) {
        *held = Some(ui(vault_core::random_secret())?);
    }
    let Some(secret) = held.clone() else {
        return Ok(());
    };
    drop(held);
    ensure_wrapped(account_id, &key, &secret)?;
    let path = file_for("password", account_id).ok_or("compte inconnu")?;
    let sealed = ui(vault_core::seal_local(
        &secret,
        &password_context(account_id),
        password.as_bytes(),
    ))?;
    write_link_file(&path, &sealed)?;
    for (other, other_key) in &other_keys {
        let _ = ensure_wrapped(other, other_key, &secret);
    }
    Ok(())
}

/// Opens the other accounts of this device whose password the link secret protects. An account
/// that needs its two-factor code on this device, or whose password changed elsewhere, stays
/// locked: the person unlocks it on its own once, which links it again.
/// The other accounts are being opened after an unlock, behind it.
static OPENING_OTHERS: AtomicBool = AtomicBool::new(false);

/// Accounts of this device are still opening after an unlock: the extension waits for them
/// instead of saying they are locked.
pub(crate) fn is_opening_others() -> bool {
    OPENING_OTHERS.load(Ordering::SeqCst)
}

/// Marks the opening as begun before its task starts, so the extension never asks in between.
pub(crate) fn will_open_others() {
    OPENING_OTHERS.store(true, Ordering::SeqCst);
}

/// Returns whether any account was opened.
pub(crate) async fn open_others(state: &AppState) -> bool {
    OPENING_OTHERS.store(true, Ordering::SeqCst);
    let opened_any = open_others_now(state).await;
    OPENING_OTHERS.store(false, Ordering::SeqCst);
    opened_any
}

async fn open_others_now(state: &AppState) -> bool {
    let Some(secret) = current_secret() else {
        return false;
    };
    let mut opened_any = false;
    let unlocked = crate::ordered_unlocked_account_ids(state);
    let accounts: Vec<String> = state
        .settings
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .accounts
        .iter()
        .map(|account| account.id.clone())
        .filter(|id| !unlocked.contains(id))
        .collect();
    for account_id in accounts {
        let Some(path) = file_for("password", &account_id) else {
            continue;
        };
        let Ok(sealed) = std::fs::read(&path) else {
            continue;
        };
        let Ok(plain) = vault_core::open_local(&secret, &password_context(&account_id), &sealed) else {
            continue;
        };
        let plain = Zeroizing::new(plain);
        let Ok(password) = std::str::from_utf8(&plain) else {
            continue;
        };
        let db_path = resolve_account_path(state, &account_id, None);
        // The key derivation is slow on purpose: it runs off the threads that answer the app
        // and the browser extension.
        let open_path = db_path.clone();
        let open_password = Zeroizing::new(password.to_string());
        let opened =
            tokio::task::spawn_blocking(move || Store::open(&open_path, open_password.as_str()))
                .await;
        let store = match opened {
            Ok(Ok(store)) => store,
            Ok(Err(vault_core::Error::BadPassword)) => {
                let _ = std::fs::remove_file(&path);
                continue;
            }
            Ok(Err(_)) | Err(_) => continue,
        };
        // Everything was locked while this account was being opened: it stays locked.
        if current_secret().is_none() {
            continue;
        }
        OPENING_LINKED
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .push(account_id.clone());
        if bind_account_store(state, &account_id, store, &db_path, false, true, None)
            .await
            .is_ok()
        {
            opened_any = true;
        }
        OPENING_LINKED
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .retain(|id| id != &account_id);
    }
    opened_any
}

/// Every account is locked: the link secret leaves memory.
pub(crate) fn forget_secret() {
    *LINK_SECRET.lock().unwrap_or_else(|err| err.into_inner()) = None;
}

/// An account removed from this device: nothing of it stays linked.
pub(crate) fn forget_account(account_id: &str) {
    for kind in ["key", "password"] {
        if let Some(path) = file_for(kind, account_id) {
            let _ = std::fs::remove_file(path);
        }
    }
}
