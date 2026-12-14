//! The accounts of this computer, as the shipped app keeps them, and how one of them is opened.

use std::path::PathBuf;

use vault_core::{AppKind, Store};

use crate::device::this_device_id;
use crate::settings::{PRIMARY_ACCOUNT_ID, Settings, primary_db_path};

/// One account of this computer: its own vault file, unlocked with its own password.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub id: String,
    pub name: String,
    pub db_path: PathBuf,
}

/// The accounts whose vault file exists, the one last used first. Empty on a computer where
/// LocalVault was never set up.
pub fn accounts() -> Vec<Account> {
    let settings = Settings::load();
    let mut found: Vec<Account> = settings
        .accounts
        .iter()
        .map(|record| {
            let (name, _, _) = settings.account_identity(&record.id);
            Account { id: record.id.clone(), name, db_path: PathBuf::from(&record.db_path) }
        })
        .collect();
    if !found.iter().any(|account| account.id == PRIMARY_ACCOUNT_ID) {
        let (name, _, _) = settings.account_identity(PRIMARY_ACCOUNT_ID);
        found.insert(0, Account { id: PRIMARY_ACCOUNT_ID.into(), name, db_path: primary_db_path() });
    }
    found.retain(|account| account.db_path.is_file());
    found.sort_by_key(|account| account.id != settings.active_account_id);
    found
}

/// True while the shipped app answers on this computer. Two windows writing one vault file would
/// each keep their own picture of it: the Rust window leaves the vault to the app that holds it.
pub fn shipped_app_running() -> bool {
    #[cfg(unix)]
    {
        std::os::unix::net::UnixStream::connect(vault_native_host::socket_path()).is_ok()
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// Opens an account with its password, the way the shipped app does: the vault learns which app
/// and which computer hold it, the bin drops what is older than 30 days, the opening is written
/// in the activity log.
pub fn open(account: &Account, password: &str) -> Result<Store, String> {
    if shipped_app_running() {
        return Err("LocalVault est ouvert : quittez-le pour ouvrir ce compte ici.".into());
    }
    let mut store = Store::open(&account.db_path, password).map_err(|err| match err {
        vault_core::Error::BadPassword => "Mot de passe incorrect.".to_string(),
        other => other.to_string(),
    })?;
    store.set_app(AppKind::Desktop);
    store.set_device_id(&this_device_id()?).map_err(|err| err.to_string())?;
    if store.needs_totp_on_this_device().map_err(|err| err.to_string())? {
        return Err("Nouvel appareil : ouvrez d'abord ce compte dans LocalVault avec son code 2FA.".into());
    }
    store.purge_expired_trash(30 * 86_400).map_err(|err| err.to_string())?;
    store
        .record_activity("unlock", "Coffre déverrouillé", "Mot de passe", None, None)
        .map_err(|err| err.to_string())?;
    Ok(store)
}
