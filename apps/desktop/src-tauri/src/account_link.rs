//! One unlock opens every account of this device, as 1Password does for the accounts of one
//! person. A random link secret, kept in memory only while an account is open, is stored on disk
//! once per account, encrypted with a key only that unlocked account can derive. Each account's
//! master password is stored encrypted with the link secret. Opening any account therefore
//! recovers the secret, then the other passwords, and opens the other accounts.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use vault_core::Store;
use zeroize::Zeroizing;

use crate::settings::primary_db_path;
use crate::{AppState, bind_account_store, resolve_account_path, ui, with_account_store};

static LINK_SECRET: Mutex<Option<Zeroizing<[u8; 32]>>> = Mutex::new(None);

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

fn any_wrap_exists() -> bool {
    let Some(dir) = links_dir() else {
        return false;
    };
    std::fs::read_dir(dir)
        .map(|entries| {
            entries.flatten().any(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("key-")
            })
        })
        .unwrap_or(false)
}

fn unwrap_secret(account_id: &str, key: &[u8; 32]) -> Option<Zeroizing<[u8; 32]>> {
    let sealed = std::fs::read(file_for("key", account_id)?).ok()?;
    let plain = Zeroizing::new(vault_core::open_local(key, &wrap_context(account_id), &sealed).ok()?);
    let secret: [u8; 32] = plain.as_slice().try_into().ok()?;
    Some(Zeroizing::new(secret))
}

fn wrap_secret(account_id: &str, key: &[u8; 32], secret: &[u8; 32]) -> Result<(), String> {
    let path = file_for("key", account_id).ok_or("compte inconnu")?;
    let sealed = ui(vault_core::seal_local(key, &wrap_context(account_id), secret))?;
    write_link_file(&path, &sealed)
}

/// After an account opened with its master password (typed or released by Touch ID): keeps
/// what lets the next unlock of any account of this device open this one too.
pub(crate) fn remember(state: &AppState, account_id: &str, password: &str) -> Result<(), String> {
    let key = with_account_store(state, account_id, |store| ui(store.account_link_key()))?;
    let secret = match current_secret() {
        Some(secret) => Some(secret),
        None => match unwrap_secret(account_id, &key) {
            Some(secret) => Some(secret),
            // The first account linked on this device creates the secret. When other accounts
            // already hold one, this account gets it the next time one of them opens.
            None if !any_wrap_exists() => {
                Some(Zeroizing::new(ui(vault_core::random_secret())?))
            }
            None => None,
        },
    };
    let Some(secret) = secret else {
        return Ok(());
    };
    *LINK_SECRET.lock().unwrap_or_else(|err| err.into_inner()) = Some(secret.clone());
    if unwrap_secret(account_id, &key).is_none() {
        wrap_secret(account_id, &key, &secret)?;
    }
    let path = file_for("password", account_id).ok_or("compte inconnu")?;
    let sealed = ui(vault_core::seal_local(
        &secret,
        &password_context(account_id),
        password.as_bytes(),
    ))?;
    write_link_file(&path, &sealed)?;
    // Accounts opened earlier, before the secret existed in memory, learn it too.
    for other in crate::ordered_unlocked_account_ids(state) {
        if other == account_id {
            continue;
        }
        if let Ok(other_key) = with_account_store(state, &other, |store| ui(store.account_link_key()))
            && unwrap_secret(&other, &other_key).is_none()
        {
            let _ = wrap_secret(&other, &other_key, &secret);
        }
    }
    Ok(())
}

/// Opens the other accounts of this device whose password the link secret protects. An account
/// that needs its two-factor code on this device, or whose password changed elsewhere, stays
/// locked: the person unlocks it on its own once, which links it again.
pub(crate) async fn open_others(state: &AppState) {
    let Some(secret) = current_secret() else {
        return;
    };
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
        let store = match Store::open(&db_path, password) {
            Ok(store) => store,
            Err(vault_core::Error::BadPassword) => {
                let _ = std::fs::remove_file(&path);
                continue;
            }
            Err(_) => continue,
        };
        let _ = bind_account_store(state, &account_id, store, &db_path, false, true, None).await;
    }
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
