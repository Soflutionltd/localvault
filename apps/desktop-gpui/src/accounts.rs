//! The accounts of this computer, as the shipped app keeps them, and how one of them is opened.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use vault_core::{AppKind, Store};
#[cfg(target_os = "macos")]
use zeroize::Zeroizing;

use crate::device::{device_name, this_device_id};
use crate::unlock_policy::{DeviceUnlockPolicy, evaluate_device_unlock};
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

/// Why an account did not open.
#[derive(Debug, PartialEq, Eq)]
pub enum OpenError {
    /// The account has a two-factor code this computer was never shown: it is asked for, then
    /// the opening is tried again with it.
    NeedsTotp,
    Refused(String),
}

impl From<String> for OpenError {
    fn from(message: String) -> Self {
        Self::Refused(message)
    }
}

/// How the person proved the account is theirs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Proof {
    Password,
    TouchId,
}

const TOTP_GUARD_MAX_ATTEMPTS: usize = 3;
const TOTP_GUARD_WINDOW: Duration = Duration::from_secs(60);

/// The wrong two-factor codes of the last minute, by account: three, and the next waits.
fn totp_failures() -> &'static Mutex<HashMap<String, Vec<Instant>>> {
    static FAILURES: OnceLock<Mutex<HashMap<String, Vec<Instant>>>> = OnceLock::new();
    FAILURES.get_or_init(Mutex::default)
}

fn text(err: vault_core::Error) -> String {
    err.to_string()
}

/// Opens an account the way the shipped app does: the vault learns which app and which computer
/// hold it, a computer it never saw gives the two-factor code first, the bin drops what is older
/// than 30 days, the opening is written in the activity log.
pub fn open(account: &Account, password: &str, proof: Proof, totp_code: Option<&str>) -> Result<Store, OpenError> {
    if shipped_app_running() {
        return Err(OpenError::Refused("LocalVault est ouvert : quittez-le pour ouvrir ce compte ici.".into()));
    }
    open_unheld(account, password, proof, totp_code)
}

/// The opening itself, once nothing else holds the vault.
fn open_unheld(account: &Account, password: &str, proof: Proof, totp_code: Option<&str>) -> Result<Store, OpenError> {
    let mut store = Store::open(&account.db_path, password).map_err(|err| match err {
        vault_core::Error::BadPassword => "Mot de passe incorrect.".to_string(),
        other => other.to_string(),
    })?;
    store.set_app(AppKind::Desktop);
    store.set_device_id(&this_device_id()?).map_err(text)?;
    if store.needs_totp_on_this_device().map_err(text)? {
        let code = totp_code.map(str::trim).filter(|code| !code.is_empty()).ok_or(OpenError::NeedsTotp)?;
        let now = Instant::now();
        let mut failures = totp_failures().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let recent = failures.entry(account.id.clone()).or_default();
        recent.retain(|at| now.saturating_duration_since(*at) < TOTP_GUARD_WINDOW);
        if recent.len() >= TOTP_GUARD_MAX_ATTEMPTS {
            return Err(OpenError::Refused(
                "Trop de tentatives de code 2FA. Patientez une minute avant de réessayer.".into(),
            ));
        }
        if !store.confirm_device_with_totp(code).map_err(text)? {
            recent.push(now);
            return Err(OpenError::Refused("Code 2FA incorrect ou déjà utilisé.".into()));
        }
        recent.clear();
        store
            .record_activity(
                "device_confirmed",
                "Nouvel appareil confirmé",
                &format!("{} confirmé avec le code 2FA du compte", device_name()),
                None,
                None,
            )
            .map_err(text)?;
    }
    store.purge_expired_trash(30 * 86_400).map_err(text)?;
    let method = match proof {
        Proof::Password => "Mot de passe",
        Proof::TouchId => "Touch ID",
    };
    store.record_activity("unlock", "Coffre déverrouillé", method, None, None).map_err(text)?;
    if proof == Proof::Password {
        // The periodic check of the password counts from here, as in the shipped app.
        let mut settings = Settings::load();
        settings.last_master_unlock_epoch = now_epoch_secs();
        settings.save()?;
    }
    Ok(store)
}

fn now_epoch_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs())
}

/// Whether Touch ID may open this account now, by the rule of the shipped app: a password was
/// remembered for it, the settings allow it, and the periodic check of the password is not due.
pub fn touch_policy(account: &Account, password_given_this_run: bool) -> DeviceUnlockPolicy {
    evaluate_device_unlock(&Settings::load(), touch::marker(&account.id).exists(), password_given_this_run, now_epoch_secs())
}

/// The password the shipped app remembered for Touch ID. Read only once the finger is recognised.
#[cfg(target_os = "macos")]
pub fn touch_password(account: &Account) -> Result<Zeroizing<String>, String> {
    touch::read(&account.id)
}

/// Where the shipped app keeps what Touch ID needs: this window reads it and never rewrites it,
/// so the entry of the Keychain stays the one the shipped app made.
mod touch {
    use std::path::PathBuf;

    use vault_native_host::localvault_dir;

    use crate::settings::PRIMARY_ACCOUNT_ID;

    /// Present once a password is remembered for this account.
    pub fn marker(account_id: &str) -> PathBuf {
        if account_id.is_empty() || account_id == PRIMARY_ACCOUNT_ID {
            localvault_dir().join("touchid.enabled")
        } else {
            localvault_dir().join(format!("touchid.{account_id}.enabled"))
        }
    }

    #[cfg(target_os = "macos")]
    pub fn read(account_id: &str) -> Result<zeroize::Zeroizing<String>, String> {
        use security_framework::passwords::get_generic_password;
        use zeroize::Zeroize as _;

        const SERVICE: &str = "com.localvault.desktop";
        const ACCOUNT: &str = "master-password";
        const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;
        let key = if account_id.is_empty() || account_id == PRIMARY_ACCOUNT_ID {
            ACCOUNT.to_string()
        } else {
            format!("{ACCOUNT}-{account_id}")
        };
        let mut bytes = match get_generic_password(SERVICE, &key) {
            Ok(bytes) => bytes,
            Err(err) if err.code() == ERR_SEC_ITEM_NOT_FOUND => {
                return Err(
                    "Aucun mot de passe enregistré pour Touch ID. Déverrouillez une fois avec votre mot de passe."
                        .into(),
                );
            }
            Err(err) => {
                return Err(format!(
                    "Impossible de lire le Trousseau ({}) : {err}. Saisissez votre mot de passe.",
                    err.code()
                ));
            }
        };
        let text = String::from_utf8(bytes.clone()).map_err(|_| "Mot de passe Touch ID illisible.".to_string());
        bytes.zeroize();
        text.map(zeroize::Zeroizing::new)
    }
}

#[cfg(test)]
mod tests {
    use vault_core::KdfParams;

    use super::*;

    fn account(name: &str) -> Account {
        let dir = std::env::temp_dir().join(format!("localvault-gpui-accounts-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("vault.db");
        let _ = std::fs::remove_file(&db_path);
        Account { id: format!("acc-{name}"), name: name.into(), db_path }
    }

    #[test]
    fn an_account_opens_with_its_password_and_says_so_in_its_log() {
        let account = account("plain");
        drop(Store::create(&account.db_path, "correct-horse", &KdfParams::default()).unwrap());

        assert_eq!(
            open_unheld(&account, "wrong-battery", Proof::Password, None).err(),
            Some(OpenError::Refused("Mot de passe incorrect.".into()))
        );
        let store = open_unheld(&account, "correct-horse", Proof::TouchId, None).unwrap();
        let last = store.list_activity(1).unwrap().remove(0);
        assert_eq!((last.kind.as_str(), last.detail.as_str()), ("unlock", "Touch ID"));
    }

    #[test]
    fn a_computer_the_account_never_saw_gives_the_code_first_and_three_wrong_ones_wait() {
        let account = account("guarded");
        {
            let mut store = Store::create(&account.db_path, "correct-horse", &KdfParams::default()).unwrap();
            store.set_device_id("another-computer").unwrap();
            let secret = vault_core::generate_totp_secret().unwrap();
            let code = vault_core::totp_now(&secret).unwrap().code;
            store.enable_account_totp("correct-horse", &secret, &code).unwrap();
        }
        assert_eq!(open_unheld(&account, "correct-horse", Proof::Password, None).err(), Some(OpenError::NeedsTotp));
        assert_eq!(open_unheld(&account, "correct-horse", Proof::Password, Some("  ")).err(), Some(OpenError::NeedsTotp));
        for _ in 0..TOTP_GUARD_MAX_ATTEMPTS {
            assert_eq!(
                open_unheld(&account, "correct-horse", Proof::Password, Some("12")).err(),
                Some(OpenError::Refused("Code 2FA incorrect ou déjà utilisé.".into()))
            );
        }
        assert_eq!(
            open_unheld(&account, "correct-horse", Proof::Password, Some("12")).err(),
            Some(OpenError::Refused("Trop de tentatives de code 2FA. Patientez une minute avant de réessayer.".into()))
        );
    }
}
