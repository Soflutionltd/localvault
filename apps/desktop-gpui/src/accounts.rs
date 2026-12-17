//! The accounts of this computer, as the shipped app keeps them, and how one of them is opened.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use vault_core::{AppKind, Store};
use zeroize::Zeroizing;

use crate::device::{device_name, this_device_id};
use crate::unlock_policy::{DeviceUnlockPolicy, evaluate_device_unlock};
use crate::settings::{PRIMARY_ACCOUNT_ID, Settings, primary_db_path};

/// Read the local avatar choice once when the authorization request arrives.
pub struct AccountPicture(crate::avatar::Avatar);

impl AccountPicture {
    pub fn load(id: &str) -> Self {
        Self(crate::avatar::Avatar::load(id))
    }

    pub fn draw(&self, side: f32) -> gpui_kit::Div {
        self.0.draw(side)
    }
}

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
    let mut found = menu_accounts(&settings);
    found.sort_by_key(|account| account.id != settings.active_account_id);
    found
}

/// Keep the order of registration independent of the last session opened.
pub fn menu_accounts(settings: &Settings) -> Vec<Account> {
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
    found.sort_by_key(|account| account.id != PRIMARY_ACCOUNT_ID);
    found
}

/// True while the shipped app answers on this computer. Two windows writing one vault file would
/// each keep their own picture of it: the Rust window leaves the vault to the app that holds it.
pub fn shipped_app_running() -> bool {
    match &*SERVING.lock().unwrap_or_else(|err| err.into_inner()) {
        // This window answers the browser extension itself: another LocalVault took over when
        // the socket is no longer the one this window made.
        Some(Serving::Bound(mine)) => socket_mark().is_some_and(|now| now != *mine),
        Some(Serving::Starting) => false,
        None => socket_answers(),
    }
}

/// How this window stands as the one that answers the browser extension.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Serving {
    /// The socket is being made: whatever answers meanwhile is this window.
    Starting,
    /// The socket this window made, as [`socket_mark`] tells it apart.
    Bound(String),
}

static SERVING: Mutex<Option<Serving>> = Mutex::new(None);

/// Says how this window answers the browser extension, or that it stopped.
pub fn set_serving(serving: Option<Serving>) {
    *SERVING.lock().unwrap_or_else(|err| err.into_inner()) = serving;
}

/// True when a LocalVault answers on the extension's socket.
pub fn socket_answers() -> bool {
    #[cfg(unix)]
    {
        std::os::unix::net::UnixStream::connect(vault_native_host::socket_path()).is_ok()
    }
    #[cfg(not(unix))]
    {
        std::fs::read_to_string(vault_native_host::socket_path())
            .ok()
            .and_then(|address| address.trim().parse::<std::net::SocketAddr>().ok())
            .is_some_and(|address| std::net::TcpStream::connect_timeout(&address, Duration::from_millis(300)).is_ok())
    }
}

/// What tells one socket from the next one made at the same path: a program that starts
/// answering the extension removes the socket it finds and makes its own.
pub fn socket_mark() -> Option<String> {
    let path = vault_native_host::socket_path();
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        std::fs::symlink_metadata(path).ok().map(|meta| meta.ino().to_string())
    }
    #[cfg(not(unix))]
    {
        std::fs::read_to_string(path).ok()
    }
}

/// Takes for this window an account the backend opened by itself, at the browser's request.
pub fn hold_opened(account: &Account) -> Result<Hold, String> {
    hold(account)
}

/// A setup code is only valid for a vault without an existing authenticator.
pub enum SecondFactor {
    Code(String),
    Enroll { secret: Zeroizing<String>, code: String },
}

/// Why an account did not open.
#[derive(Debug, PartialEq, Eq)]
pub enum OpenError {
    /// The account has a two-factor code this computer was never shown: it is asked for, then
    /// the opening is tried again with it.
    NeedsTotp,
    NeedsEnrollment,
    NeedsPassword,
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
pub fn open(account: &Account, password: &str, proof: Proof, factor: Option<&SecondFactor>) -> Result<(Store, Hold), OpenError> {
    let hold = hold(account)?;
    let store = open_unheld(account, password, proof, factor)?;
    Ok((store, hold))
}

/// Proof that this window alone holds an account: kept for as long as the account stays open
/// here, it makes a second Rust window refuse the same account.
pub struct Hold {
    _lock: std::fs::File,
}

/// Takes the account for this window, or says who has it: the shipped app, or another window.
fn hold(account: &Account) -> Result<Hold, String> {
    if shipped_app_running() {
        return Err("LocalVault est ouvert : quittez-le pour ouvrir ce compte ici.".into());
    }
    let path = account.db_path.with_file_name("rust-window.lock");
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(|err| format!("Verrou du compte illisible : {err}"))?;
    match file.try_lock() {
        Ok(()) => Ok(Hold { _lock: file }),
        Err(std::fs::TryLockError::WouldBlock) => Err("Ce compte est déjà ouvert dans une autre fenêtre.".into()),
        Err(std::fs::TryLockError::Error(err)) => Err(format!("Verrou du compte illisible : {err}")),
    }
}

/// Minutes without a gesture after which an open account locks itself; `None` when the settings
/// say never.
pub fn auto_lock_after() -> Option<Duration> {
    let minutes = Settings::load().auto_lock_minutes;
    (minutes > 0).then(|| Duration::from_secs(minutes.saturating_mul(60)))
}

/// Whether an open account locks when the computer sleeps or its screen locks (the default).
pub fn locks_with_the_screen() -> bool {
    Settings::load().lock_on_sleep_or_screen_lock
}

/// True while the session's screen is locked. Always false off macOS, where sleep is still
/// seen by the clock (`slept_since`).
#[cfg(target_os = "macos")]
pub fn screen_locked() -> bool {
    let Some(session) = objc2_core_graphics::CGSessionCopyCurrentDictionary() else {
        return false;
    };
    let description = format!("{session:?}");
    description.contains("CGSSessionScreenIsLocked = 1") || description.contains("CGSSessionScreenIsLocked = true")
}

#[cfg(not(target_os = "macos"))]
pub fn screen_locked() -> bool {
    false
}

/// A watch that runs every couple of seconds and finds far more time gone by: the computer
/// slept in between. Same threshold as the shipped app.
pub fn slept_since(last_look: std::time::SystemTime, now: std::time::SystemTime) -> bool {
    now.duration_since(last_look).is_ok_and(|gone| gone > Duration::from_secs(12))
}

/// Remember password proof only for this desktop, even when both share one vault.
fn stamp_password_opening() -> Result<(), String> {
    if cfg!(test) {
        return Ok(());
    }
    let mut settings = Settings::load();
    settings.last_master_unlock_epoch = now_epoch_secs();
    settings.save_unlock()
}

/// The opening itself, once nothing else holds the vault.
fn open_unheld(account: &Account, password: &str, proof: Proof, factor: Option<&SecondFactor>) -> Result<Store, OpenError> {
    open_with_clock(account, password, proof, factor, Instant::now)
}

// Failed attempts are held in memory until this exact account can encrypt them.
fn failed_unlocks() -> &'static Mutex<HashMap<PathBuf, Vec<u64>>> {
    static ATTEMPTS: OnceLock<Mutex<HashMap<PathBuf, Vec<u64>>>> = OnceLock::new();
    ATTEMPTS.get_or_init(Mutex::default)
}

fn failed_attempt(account: &Account) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
    let mut pending = failed_unlocks().lock().unwrap_or_else(|e| e.into_inner());
    let times = pending.entry(account.db_path.clone()).or_default();
    if times.len() == 32 { times.remove(0); }
    times.push(now);
}

fn open_with_clock(
    account: &Account,
    password: &str,
    proof: Proof,
    factor: Option<&SecondFactor>,
    clock: impl FnOnce() -> Instant,
) -> Result<Store, OpenError> {
    let mut store = Store::open(&account.db_path, password).map_err(|err| match err {
        vault_core::Error::ShortPassword | vault_core::Error::BadPassword => {
            failed_attempt(account);
            "Mot de passe incorrect".to_string()
        }
        other => other.to_string(),
    })?;
    store.set_app(AppKind::Desktop);
    store.set_device_id(&this_device_id()?).map_err(text)?;
    let enrolled = store.has_account_totp().map_err(text)?.is_some();
    let first = !enrolled || !crate::device::login_seen(&account.db_path)
        || store.needs_totp_on_this_device().map_err(text)?;
    if first && proof != Proof::Password {
        return Err(OpenError::NeedsPassword);
    }
    if first || factor.is_some() {
        let code = match (enrolled, factor) {
            (false, Some(SecondFactor::Enroll { code, .. })) => code.trim(),
            (false, _) => return Err(OpenError::NeedsEnrollment),
            (true, Some(SecondFactor::Code(code))) if !code.trim().is_empty() => code.trim(),
            (true, Some(SecondFactor::Enroll { .. })) => {
                return Err(OpenError::Refused("Double authentification déjà activée. Annulez puis reconnectez-vous.".into()));
            }
            (true, _) => return Err(OpenError::NeedsTotp),
        };
        let mut failures = totp_failures().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let now = clock();
        let recent = failures.entry(account.id.clone()).or_default();
        recent.retain(|at| now.saturating_duration_since(*at) < TOTP_GUARD_WINDOW);
        if recent.len() >= TOTP_GUARD_MAX_ATTEMPTS {
            return Err(OpenError::Refused(
                "Trop de tentatives de code 2FA. Patientez une minute avant de réessayer.".into(),
            ));
        }
        let verified = match factor {
            Some(SecondFactor::Enroll { secret, .. }) => {
                match store.enable_account_totp(password, secret, code) {
                    Ok(_) => true,
                    Err(vault_core::Error::Totp(_)) => false,
                    Err(err) => return Err(OpenError::Refused(text(err))),
                }
            }
            _ => store.confirm_device_with_totp(code).map_err(text)?,
        };
        if !verified {
            failed_attempt(account);
            recent.push(now);
            return Err(OpenError::Refused("Code 2FA incorrect ou déjà utilisé.".into()));
        }
        recent.clear();
        drop(failures);
        crate::device::remember_login(&account.db_path);
        // As in the shipped app, the log and the bin never keep an account closed: a line that
        // cannot be written is reported and the opening goes on.
        if let Err(err) = store.record_activity(
            "device_confirmed",
            "Connexion confirmée",
            &format!("{} confirmé avec le code 2FA du compte", device_name()),
            None,
            None,
        ) {
            eprintln!("[localvault] device confirmation not logged: {err}");
        }
    }
    if let Err(err) = store.purge_expired_trash(30 * 86_400) {
        eprintln!("[localvault] expired bin not emptied: {err}");
    }
    let pending = failed_unlocks().lock().unwrap_or_else(|e| e.into_inner()).remove(&account.db_path);
    for at in pending.into_iter().flatten() {
        let _ = store.record_activity_at(at, "unlock_failed", "Unlock failed", "", None, None);
    }
    let method = match proof {
        Proof::Password => "Mot de passe",
        Proof::TouchId => "Touch ID",
    };
    if let Err(err) = store.record_activity("unlock", "Coffre déverrouillé", method, None, None) {
        eprintln!("[localvault] opening not logged: {err}");
    }
    if proof == Proof::Password {
        // The periodic check of the password counts from here, as in the shipped app. The account
        // is open and its log says so: settings that cannot be written leave that check to come
        // sooner, which is the safe side, so the opening stands.
        if let Err(err) = stamp_password_opening() {
            eprintln!("[localvault] last password opening not written: {err}");
        }
    }
    Ok(store)
}

fn now_epoch_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs())
}

/// Whether Touch ID may open this account now, by the rule of the shipped app: a password was
/// remembered for it, the settings allow it, and the periodic check of the password is not due.
pub fn touch_policy(account: &Account, password_given_this_run: bool) -> DeviceUnlockPolicy {
    evaluate_device_unlock(&Settings::load(), vault_desktop_engine::touch::is_enabled_for(&account.id), password_given_this_run, now_epoch_secs())
}

/// This desktop's own Touch ID credential. Read only once the finger is recognised.
#[cfg(target_os = "macos")]
pub fn touch_password(account: &Account) -> Result<Zeroizing<String>, String> {
    vault_desktop_engine::touch::read_keychain_password_for(&account.id)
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
        let _ = std::fs::remove_file(dir.join("gpui-2fa-confirmed"));
        Account { id: format!("acc-{name}"), name: name.into(), db_path }
    }

    #[test]
    fn a_legacy_account_requires_enrollment_before_password_or_touch_can_open_it() {
        let account = account("plain");
        drop(Store::create(&account.db_path, "correct-horse", &KdfParams::default()).unwrap());

        for wrong in ["abc", "wrong-battery"] {
            assert_eq!(
                open_unheld(&account, wrong, Proof::Password, None).err(),
                Some(OpenError::Refused("Mot de passe incorrect".into()))
            );
        }
        let attempt = |proof, factor| open_unheld(&account, "correct-horse", proof, factor);
        crate::device::remember_login(&account.db_path);
        assert_eq!(attempt(Proof::Password, None).err(), Some(OpenError::NeedsEnrollment));
        assert_eq!(attempt(Proof::TouchId, None).err(), Some(OpenError::NeedsPassword));
        let secret = vault_core::generate_totp_secret().unwrap();
        let bad = SecondFactor::Enroll { secret: secret.clone(), code: "12".into() };
        assert!(matches!(attempt(Proof::Password, Some(&bad)), Err(OpenError::Refused(_))));
        assert_eq!(attempt(Proof::Password, None).err(), Some(OpenError::NeedsEnrollment));
        let code = vault_core::totp_now(&secret).unwrap().code;
        let setup = SecondFactor::Enroll { secret, code };
        drop(attempt(Proof::Password, Some(&setup)).unwrap());
        assert!(matches!(attempt(Proof::Password, Some(&setup)), Err(OpenError::Refused(_))));
        let store = attempt(Proof::TouchId, None).unwrap();
        let last = store.list_activity(1).unwrap().remove(0);
        assert_eq!((last.kind.as_str(), last.detail.as_str()), ("unlock", "Touch ID"));
    }

    #[test]
    fn first_login_requires_a_code_even_if_this_device_was_previously_trusted() {
        let account = account("first");
        let secret = vault_core::generate_totp_secret().unwrap();
        // A password-only marker from an older release is not evidence of GPUI 2FA.
        std::fs::write(account.db_path.with_file_name("gpui-password-confirmed"), []).unwrap();
        let past = now_epoch_secs() - 90;
        let code = vault_core::totp_for_base32_at(&secret, past).unwrap();
        let mut store = Store::create(&account.db_path, "correct-horse", &KdfParams::testing()).unwrap();
        store.set_device_id(&this_device_id().unwrap()).unwrap();
        store.set_time_ms(past * 1000);
        store.enable_account_totp("correct-horse", &secret, &code).unwrap();
        drop(store);
        assert_eq!(open_unheld(&account, "correct-horse", Proof::Password, None).err(), Some(OpenError::NeedsTotp));
        let replay = SecondFactor::Code(code);
        assert!(matches!(open_unheld(&account, "correct-horse", Proof::Password, Some(&replay)), Err(OpenError::Refused(_))));
        assert!(!crate::device::login_seen(&account.db_path));
        let current = SecondFactor::Code(vault_core::totp_now(&secret).unwrap().code);
        drop(open_unheld(&account, "correct-horse", Proof::Password, Some(&current)).unwrap());
        assert!(crate::device::login_seen(&account.db_path));
        assert!(matches!(open_unheld(&account, "correct-horse", Proof::Password, Some(&current)), Err(OpenError::Refused(_))));
        drop(open_unheld(&account, "correct-horse", Proof::Password, None).unwrap());
    }

    #[test]
    fn a_computer_the_account_never_saw_gives_the_code_first_and_three_wrong_ones_wait() {
        let account = account("guarded");
        // Even a copied marker cannot grant trust to a different device.
        crate::device::remember_login(&account.db_path);
        {
            let mut store = Store::create(&account.db_path, "correct-horse", &KdfParams::default()).unwrap();
            store.set_device_id("another-computer").unwrap();
            let secret = vault_core::generate_totp_secret().unwrap();
            let code = vault_core::totp_now(&secret).unwrap().code;
            store.enable_account_totp("correct-horse", &secret, &code).unwrap();
        }
        assert_eq!(open_unheld(&account, "correct-horse", Proof::Password, None).err(), Some(OpenError::NeedsTotp));
        assert_eq!(open_unheld(&account, "correct-horse", Proof::Password, Some(&SecondFactor::Code("  ".into()))).err(), Some(OpenError::NeedsTotp));
        // Opening the encrypted store on every attempt can take longer than the guard window.
        // Control only the guard clock, keeping the real store and code checks.
        let start = Instant::now();
        let attempt = |millis| {
            open_with_clock(&account, "correct-horse", Proof::Password, Some(&SecondFactor::Code("12".into())), || start + Duration::from_millis(millis)).err()
        };
        let incorrect = Some(OpenError::Refused("Code 2FA incorrect ou déjà utilisé.".into()));
        let blocked = Some(OpenError::Refused("Trop de tentatives de code 2FA. Patientez une minute avant de réessayer.".into()));
        for millis in [0, 1000, 2000] {
            assert_eq!(attempt(millis), incorrect);
        }
        assert_eq!(attempt(3000), blocked);
        assert_eq!(attempt(59_999), blocked);
        assert_eq!(attempt(60_000), incorrect);
        assert_eq!(attempt(60_001), blocked);
    }

    #[test]
    fn a_long_gap_between_two_looks_means_the_computer_slept() {
        let start = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
        assert!(!slept_since(start, start + Duration::from_secs(2)));
        assert!(!slept_since(start, start + Duration::from_secs(12)));
        assert!(slept_since(start, start + Duration::from_secs(13)));
        // A clock set back is not a sleep.
        assert!(!slept_since(start, start - Duration::from_secs(60)));
    }
}
