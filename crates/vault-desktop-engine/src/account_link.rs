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

/// The accounts are being opened again by the new version, right after an update restart.
static RESUMING: AtomicBool = AtomicBool::new(false);

/// Keychain entry holding the link secret across an update restart, and for how long it counts.
const RESUME_ENTRY: &str = "update-resume";
const RESUME_TTL_SECS: u64 = 180;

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
pub(crate) fn remember(state: &AppState, account_id: &str, password: &str, generation: u64) -> Result<(), String> {
    if cfg!(feature = "gpui-unlock") {
        return Ok(());
    }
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
    if generation != state.generation() {
        return Err("coffre verrouillé".into());
    }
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
pub fn will_open_others() {
    OPENING_OTHERS.store(true, Ordering::SeqCst);
}

/// The opening announced by [`will_open_others`] did not happen, or is over.
pub fn done_opening_others() {
    OPENING_OTHERS.store(false, Ordering::SeqCst);
}

/// Returns whether any account was opened.
pub(crate) async fn open_others(state: &AppState, generation: u64) -> bool {
    OPENING_OTHERS.store(true, Ordering::SeqCst);
    let opened_any = open_others_now(state, None, generation).await;
    OPENING_OTHERS.store(false, Ordering::SeqCst);
    opened_any
}

/// `only`: open these accounts and no other (the ones open before an update restart).
async fn open_others_now(state: &AppState, only: Option<&[String]>, generation: u64) -> bool {
    if cfg!(feature = "gpui-unlock") || generation != state.generation() {
        return false;
    }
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
        .filter(|id| only.is_none_or(|ids| ids.contains(id)))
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
        if current_secret().is_none() || generation != state.generation() {
            break;
        }
        OPENING_LINKED
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .push(account_id.clone());
        let opening = crate::VaultOpening { create: false, via_master_password: false, ensure_personal: true, totp_code: None };
        if bind_account_store(state, &account_id, store, &db_path, opening, generation)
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

/// This account is being opened again after an update restart, for the activity log.
pub(crate) fn is_resuming() -> bool {
    RESUMING.load(Ordering::SeqCst)
}

/// Before an update restarts the app: keeps the link secret and the open accounts in the macOS
/// Keychain, readable by LocalVault alone, for a few minutes, so the new version opens them again
/// and the browser extension stays usable. Nothing is kept when no account is open, and nothing on
/// Windows, whose credential store any program of the session can read, nor on Linux: the app
/// then starts locked, as before.
pub fn hand_over_for_update(state: &AppState) {
    if cfg!(feature = "gpui-unlock") || !cfg!(target_os = "macos") {
        return;
    }
    let open = crate::ordered_unlocked_account_ids(state);
    let Some(secret) = current_secret() else {
        return;
    };
    if open.is_empty() || !crate::agent_open::keychain::AVAILABLE || !state.persist_settings {
        return;
    }
    let expires = crate::now_epoch_secs() + RESUME_TTL_SECS;
    let secret_hex = Zeroizing::new(hex::encode(secret.as_ref()));
    let entry = Zeroizing::new(format!("v1:{expires}:{}:{}", secret_hex.as_str(), open.join(",")));
    let _ = crate::agent_open::keychain::set(RESUME_ENTRY, &entry);
}

/// The update did not restart the app after all: nothing stays in the keychain.
pub fn drop_hand_over() {
    if !cfg!(feature = "gpui-unlock") {
        crate::agent_open::keychain::delete(RESUME_ENTRY);
    }
}

/// Reads the secret an update left in the keychain, erasing it at once: it is used once, and
/// only within a few minutes of the restart.
fn take_hand_over() -> Option<(Zeroizing<[u8; 32]>, Vec<String>)> {
    let entry = crate::agent_open::keychain::get(RESUME_ENTRY).ok()?;
    crate::agent_open::keychain::delete(RESUME_ENTRY);
    parse_hand_over(&entry, crate::now_epoch_secs())
}

fn parse_hand_over(entry: &str, now: u64) -> Option<(Zeroizing<[u8; 32]>, Vec<String>)> {
    let mut parts = entry.splitn(4, ':');
    if parts.next()? != "v1" {
        return None;
    }
    let expires: u64 = parts.next()?.parse().ok()?;
    if now > expires || expires > now + RESUME_TTL_SECS {
        return None;
    }
    let bytes = Zeroizing::new(hex::decode(parts.next()?).ok()?);
    let mut secret = Zeroizing::new([0u8; 32]);
    if bytes.len() != secret.len() {
        return None;
    }
    secret.copy_from_slice(&bytes);
    let accounts: Vec<String> = parts
        .next()?
        .split(',')
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .collect();
    Some((secret, accounts))
}

/// At launch after an update: opens again the accounts that were open before the restart.
/// Returns whether any account was opened.
pub async fn resume_after_update(state: &AppState) -> bool {
    let generation = state.generation();
    if cfg!(feature = "gpui-unlock") || !cfg!(target_os = "macos") || !state.persist_settings {
        return false;
    }
    let Some((secret, accounts)) = take_hand_over() else {
        return false;
    };
    *LINK_SECRET.lock().unwrap_or_else(|err| err.into_inner()) = Some(secret);
    OPENING_OTHERS.store(true, Ordering::SeqCst);
    RESUMING.store(true, Ordering::SeqCst);
    let opened_any = open_others_now(state, Some(&accounts), generation).await;
    RESUMING.store(false, Ordering::SeqCst);
    OPENING_OTHERS.store(false, Ordering::SeqCst);
    if !opened_any {
        forget_secret();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_update_hand_over_counts_once_and_only_for_a_few_minutes() {
        let secret = hex::encode([7u8; 32]);
        let entry = format!("v1:1000:{secret}:acc-1,acc-2");
        let (read, accounts) = parse_hand_over(&entry, 900).expect("fresh hand over");
        assert_eq!(*read, [7u8; 32]);
        assert_eq!(accounts, vec!["acc-1".to_string(), "acc-2".to_string()]);
        assert!(parse_hand_over(&entry, 1001).is_none(), "expired");
        assert!(parse_hand_over(&entry, 1000 - RESUME_TTL_SECS - 1).is_none(), "too far ahead");
        assert!(parse_hand_over(&format!("v2:1000:{secret}:acc-1"), 900).is_none());
        assert!(parse_hand_over("v1:1000:abcd:acc-1", 900).is_none(), "short secret");
    }
}
