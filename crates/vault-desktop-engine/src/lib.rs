//! The LocalVault desktop backend: accounts, vaults, commands of the interface and the
//! browser extension. It draws nothing and knows no window toolkit: the shell around it is
//! reached through [`host::Host`].

pub mod account_link;
pub mod agent_open;
mod agent_guard;
pub mod default_manager;
pub mod device;
pub mod emergency_kit_pdf;
pub mod favicons;
pub mod host;
pub mod invitation_file;
pub mod macos;
pub mod mcp_tools;
pub mod mcp_policy;
pub mod projects;
pub mod screen_capture;
pub mod settings;
pub mod touch;
pub mod touch_embedded;
pub mod unlock_policy;
#[cfg(feature = "gpui-unlock")]
mod registration;
pub mod watchtower;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;
use vault_core::{
    AlertSeverity, Attachment, CustomField, Item, ItemDraft, ItemKind, KdfParams,
    MAX_ATTACHMENT_BYTES, OnePuxImportMode, PasskeyAssertRequest, PasskeyCreateRequest,
    PasswordOptions, Role, SecurityAlert, SecurityAlertKind, Store, TFA_DIRECTORY_ATTRIBUTION,
    VaultKind, audit_items, build_totp_otpauth_uri, bundled_domain_count, compute_alert_counts,
    encode_public_key, generate_password, generate_totp_secret, preview_1password_1pux_file,
    preview_csv_file, preview_csv_text, preview_cxf_file, read_csv_or_zip_file, totp_now,
};
use vault_native_host::{
    IpcServer, decode_key, load_or_create_host_key, load_trusted_hosts,
    localvault_dir, mcp_key_path, mcp_pub_path, native_manifest, native_manifest_firefox, public_key_of, save_trusted_hosts,
    trusted_hosts_path,
};
use vault_sync::{Node, NodeOptions, SyncMode};
use zeroize::Zeroizing;

use self::device::{device_name, this_device_id};
use self::host::{FileDialog, Host};
use self::unlock_policy::{DeviceUnlockPolicy, evaluate_device_unlock};
use self::settings::{
    AccountRecord, PRIMARY_ACCOUNT_ID, Settings, account_dir, account_peers_path,
    primary_db_path,
};

pub struct Session {
    node: Node,
    path: PathBuf,
}

struct Copied {
    text: Zeroizing<String>,
    generation: u64,
}

/// How long a password released by Touch ID waits for the new-device 2FA code.
const TOUCH_AWAITING_CODE_TTL: Duration = Duration::from_secs(120);

struct TouchAwaitingCode {
    account_id: String,
    path: PathBuf,
    password: Zeroizing<String>,
    at: Instant,
}

pub struct AppState {
    /// The version of the application around this backend, as the interface shows it.
    app_version: &'static str,
    pub sessions: Mutex<HashMap<String, Session>>,
    /// Invalidates an unlock started before a lock, even before a session exists.
    lock_generation: std::sync::atomic::AtomicU64,
    pub last_activity: Mutex<Instant>,
    pub server: IpcServer,
    copied: Mutex<Copied>,
    copy_generation: Mutex<u64>,
    pub settings: Mutex<Settings>,
    master_unlocked_this_run: Mutex<HashSet<String>>,
    ipc_unlock_failures: Mutex<Vec<Instant>>,
    totp_guard_failures: Mutex<HashMap<String, Vec<Instant>>>,
    /// A Touch ID unlock refused only because this computer must first be shown the account's 2FA
    /// code: the password it released, so the code alone finishes the unlock (no second prompt).
    touch_awaiting_code: Mutex<Option<TouchAwaitingCode>>,
    touch_unlock_lock: tokio::sync::Mutex<()>,
    pub host: Mutex<Option<Arc<dyn Host>>>,
    persist_settings: bool,
    keep_awake: Mutex<macos::KeepAwake>,
    breached_counts: Mutex<HashMap<Uuid, u64>>,
    hibp_last_checked_epoch: Mutex<u64>,
    tfa_overlay: Mutex<Option<HashMap<String, String>>>,
    pending_failed_unlocks: Mutex<HashMap<String, Vec<(u64, String)>>>,
    browser_unlocks: Mutex<HashMap<String, BrowserUnlock>>,
    /// Keys of the vaults open to agents while locked, for an app that saves nothing (tests).
    agent_keys_memory: Mutex<HashMap<String, Zeroizing<String>>>,
    /// Agent reads served while locked, logged at the next unlock.
    locked_agent_reads: Mutex<Vec<agent_open::LockedAgentRead>>,
    projects: Arc<Mutex<projects::Runtime>>,
    agent_guard: agent_guard::Guard,
}

/// Keeps an opened account as the one commands run on; one it replaces stops syncing.
async fn keep_session(
    state: &AppState,
    account_id: &str,
    node: Node,
    path: &Path,
    via_master_password: bool,
    generation: u64,
) -> Result<(), String> {
    let days = state.settings.lock().unwrap_or_else(|e|e.into_inner()).activity_retention_days;
    ui(node.store().lock().unwrap_or_else(|e|e.into_inner()).set_activity_retention(days))?;
    // Check under the same mutex used to remove sessions. Either the lock
    // removes this session or this operation observes the newer generation.
    let previous = {
        let mut sessions = state.sessions.lock().unwrap_or_else(|err| err.into_inner());
        if state.generation() == generation {
            Ok(sessions.insert(account_id.to_string(), Session { node, path: path.to_path_buf() }))
        } else {
            Err(node)
        }
    };
    let previous = match previous {
        Ok(previous) => previous,
        Err(node) => {
            node.shutdown().await;
            return Err("coffre verrouillé".into());
        }
    };
    if let Some(old) = previous {
        old.node.shutdown().await;
    }
    if via_master_password {
        state
            .master_unlocked_this_run
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .insert(account_id.to_string());
    }
    Ok(())
}

pub type SecurityActivity = (String, String, String, vault_core::security::ActivityEvent);

impl AppState {
    fn generation(&self) -> u64 {
        self.lock_generation.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn cancel_openings(&self) {
        self.projects.lock().unwrap_or_else(|e| e.into_inner()).clear_once();
        self.lock_generation.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.touch_awaiting_code.lock().unwrap_or_else(|err| err.into_inner()).take();
    }

    /// Takes in an account the shell opened by itself: commands then run on it, until
    /// [`lock_account`]. Nothing is written to the settings: the shell that checked the password
    /// keeps its own record of it.
    pub async fn adopt_session(&self, account_id: &str, node: Node, path: &Path, via_master_password: bool) -> Result<(), String> {
        keep_session(self, account_id, node, path, via_master_password, self.generation()).await?;
        agent_open::flush_reads(self, account_id);
        if let Err(message) = self.resume_agents() {
            lock_account(self, None).await;
            return Err(message);
        }
        touch(self);
        Ok(())
    }

    /// The macOS provider has no account selector. A passive window activation
    /// must never direct its queue to an arbitrary open account.
    pub fn collect_pending_macos_passkeys(&self, account_id: &str) {
        if self.accepts_provider_queue(account_id) {
            import_pending_for_account(self, account_id);
        }
    }

    fn accepts_provider_queue(&self, account_id: &str) -> bool {
        if self.agents_suspended() {
            return false;
        }
        let settings = self.settings.lock().unwrap_or_else(|err| err.into_inner());
        if !matches!(settings.accounts.as_slice(), [only] if only.id == account_id) {
            return false;
        }
        drop(settings);
        let sessions = self.sessions.lock().unwrap_or_else(|err| err.into_inner());
        sessions.len() == 1 && sessions.contains_key(account_id)
    }

    /// Trusted desktop UI only, never exposed through the extension or MCP protocol.
    pub fn security_activity(&self) -> Result<Vec<SecurityActivity>, String> {
        let mut rows = Vec::new();
        for id in ordered_unlocked_account_ids(self) {
            let (name, _) = account_meta(self, &id);
            with_account_store(self, &id, |store| {
                let vaults: HashMap<_, _> = ui(store.list_vaults())?.into_iter()
                    .map(|vault| (vault.id.to_string(), vault.name)).collect();
                for event in ui(store.list_activity(usize::MAX))? {
                    let vault = match event.vault_id.as_ref() {
                        Some(key) => match vaults.get(key) {
                            Some(value) => value.clone(),
                            None => continue,
                        },
                        None => String::new(),
                    };
                    rows.push((id.clone(), name.clone(), vault, event));
                }
                Ok(())
            })?;
        }
        rows.sort_by_key(|row| std::cmp::Reverse(row.3.created_at));
        Ok(rows)
    }

    /// The sync node of an account that is open, for a shell that shows its vault by itself.
    pub fn session_node(&self, account_id: &str) -> Option<Node> {
        self.sessions
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .get(account_id)
            .map(|session| session.node.clone())
    }

    /// Reads the settings again from disk, after the shell changed them by itself.
    pub fn reload_settings(&self) {
        *self.settings.lock().unwrap_or_else(|err| err.into_inner()) = Settings::load().normalized();
    }

    /// The state of an app that just started: no account open yet. `trusted` holds the keys of
    /// the native hosts allowed to talk to it, `settings` the settings read from disk,
    /// `app_version` the version of the application shown to the interface.
    pub fn new(trusted: HashSet<[u8; 32]>, settings: Settings, app_version: &'static str) -> Self {
        Self {
            app_version,
            sessions: Mutex::new(HashMap::new()),
            lock_generation: std::sync::atomic::AtomicU64::new(0),
            last_activity: Mutex::new(Instant::now()),
            server: IpcServer::new(trusted),
            copied: Mutex::new(Copied {
                text: Zeroizing::new(String::new()),
                generation: 0,
            }),
            copy_generation: Mutex::new(0),
            settings: Mutex::new(settings),
            master_unlocked_this_run: Mutex::new(HashSet::new()),
            ipc_unlock_failures: Mutex::new(Vec::new()),
            touch_awaiting_code: Mutex::new(None),
            totp_guard_failures: Mutex::new(HashMap::new()),
            touch_unlock_lock: tokio::sync::Mutex::new(()),
            host: Mutex::new(None),
            persist_settings: true,
            keep_awake: Mutex::new(macos::KeepAwake::default()),
            breached_counts: Mutex::new(HashMap::new()),
            hibp_last_checked_epoch: Mutex::new(0),
            tfa_overlay: Mutex::new(watchtower::load_tfa_overlay()),
            pending_failed_unlocks: Mutex::new(HashMap::new()),
            browser_unlocks: Mutex::new(HashMap::new()),
            projects: Arc::default(),
            agent_keys_memory: Mutex::new(HashMap::new()),
            locked_agent_reads: Mutex::new(Vec::new()),
            agent_guard: agent_guard::Guard::persistent(settings::settings_path().with_file_name("agent-suspended.json")),
        }
    }
}

/// A browser extension asked the desktop app to unlock an account for it. The person approves
/// in the app: by unlocking the account, or with Touch ID / the master password when it is
/// already unlocked.
struct BrowserUnlock {
    account_id: String,
    created: Instant,
    needs_verify: bool,
    approved: Option<bool>,
}

const BROWSER_UNLOCK_TTL: Duration = Duration::from_secs(120);

/// The account a browser unlock request waits for, while it can still be approved.
fn pending_browser_unlock_account(state: &AppState, request_id: &str) -> Result<String, String> {
    let requests = state
        .browser_unlocks
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    match requests.get(request_id) {
        Some(req)
            if req.needs_verify
                && req.approved.is_none()
                && req.created.elapsed() < BROWSER_UNLOCK_TTL =>
        {
            Ok(req.account_id.clone())
        }
        _ => Err("Cette demande du navigateur a expiré.".into()),
    }
}

/// Lets the browser in once the person confirmed in the app (Touch ID or master password).
fn approve_browser_unlock(state: &AppState, request_id: &str) -> Result<(), String> {
    // A refusal or expiry during biometric verification must win.
    let mut requests = state.browser_unlocks.lock().unwrap_or_else(|err| err.into_inner());
    let req = requests.get_mut(request_id).filter(|req| {
        req.needs_verify && req.approved.is_none() && req.created.elapsed() < BROWSER_UNLOCK_TTL
    }).ok_or("Cette demande du navigateur a expiré.")?;
    req.approved = Some(true);
    Ok(())
}

fn deny_browser_unlock(state: &AppState, request_id: &str) {
    let mut requests = state.browser_unlocks.lock().unwrap_or_else(|err| err.into_inner());
    if let Some(req) = requests.get_mut(request_id) {
        req.approved = Some(false);
    }
}

/// Asks for the confirmation in the app's own window.
fn show_browser_request(host: &dyn Host, request_id: &str, account_id: &str, needs_verify: bool) {
    host.show_main_window();
    host.emit(
        "browser-unlock-request",
        json!({ "request_id": request_id, "account_id": account_id, "needs_verify": needs_verify }),
    );
}

/// Confirms a browser request with the system's Touch ID prompt, leaving the app in the background.
async fn verify_browser_in_place(
    state: Arc<AppState>,
    host: Arc<dyn Host>,
    account_id: String,
    request_id: String,
    generation: u64,
) {
    let outcome = {
        let _guard = state.touch_unlock_lock.lock().await;
        // Cancelled or expired while another prompt was open.
        if pending_browser_unlock_account(&state, &request_id).is_err() {
            return;
        }
        let policy = device_unlock_policy_for(&state, &account_id);
        if !policy.allowed || !policy.allow_biometrics {
            Err(policy.reason.unwrap_or_default())
        } else {
            touch::load_password_for(&account_id, true, policy.allow_mac_password).await.map(drop)
        }
    };
    settle_browser_verification(&state, &request_id, generation, outcome, || {
        show_browser_request(host.as_ref(), &request_id, &account_id, true);
    });
}

fn settle_browser_verification(
    state: &AppState,
    request_id: &str,
    generation: u64,
    outcome: Result<(), String>,
    ask_in_window: impl FnOnce(),
) {
    // Locking the app during the prompt withdraws the confirmation.
    if state.generation() != generation {
        return deny_browser_unlock(state, request_id);
    }
    match outcome {
        // An expired request has nothing left to approve: the poll reports it.
        Ok(()) => { let _ = approve_browser_unlock(state, request_id); }
        Err(message) if message.contains("annulé") => deny_browser_unlock(state, request_id),
        // Touch ID could not answer: the app's window also accepts the LocalVault password.
        Err(_) => {
            if pending_browser_unlock_account(state, request_id).is_ok() {
                ask_in_window();
            }
        }
    }
}

#[derive(Debug, PartialEq)]
enum BrowserUnlockPoll {
    Pending,
    Unlocked(String),
    Denied,
    Expired,
}

/// Reads, and consumes once settled, the outcome of a browser unlock request.
fn poll_browser_unlock(
    requests: &mut HashMap<String, BrowserUnlock>,
    request_id: &str,
    now: Instant,
    is_unlocked: impl Fn(&str) -> bool,
) -> BrowserUnlockPoll {
    requests.retain(|_, req| now.saturating_duration_since(req.created) < BROWSER_UNLOCK_TTL);
    let Some(req) = requests.get(request_id) else {
        return BrowserUnlockPoll::Expired;
    };
    let outcome = match req.approved {
        Some(true) => BrowserUnlockPoll::Unlocked(req.account_id.clone()),
        Some(false) => BrowserUnlockPoll::Denied,
        None if !req.needs_verify && is_unlocked(&req.account_id) => {
            BrowserUnlockPoll::Unlocked(req.account_id.clone())
        }
        None => return BrowserUnlockPoll::Pending,
    };
    requests.remove(request_id);
    outcome
}

pub fn open_path_in_os(path: &Path, reveal: bool) -> Result<(), String> {
    #[cfg(all(target_os = "macos", feature = "app-store"))]
    {
        macos_autofill_bridge::system::open_path(path, reveal)
    }
    #[cfg(all(target_os = "macos", not(feature = "app-store")))]
    {
        let mut cmd = std::process::Command::new("open");
        if reveal {
            cmd.arg("-R");
        }
        cmd.arg(path)
            .spawn()
            .map_err(|err| format!("ouverture dans le Finder impossible : {err}"))?;
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        let target = if reveal {
            path.parent().unwrap_or(path)
        } else {
            path
        };
        std::process::Command::new("xdg-open")
            .arg(target)
            .spawn()
            .map_err(|err| format!("ouverture du dossier impossible : {err}"))?;
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        let mut cmd = std::process::Command::new("explorer");
        if reveal {
            cmd.arg(format!("/select,{}", path.display()));
        } else {
            cmd.arg(path);
        }
        cmd.spawn()
            .map_err(|err| format!("ouverture de l'explorateur impossible : {err}"))?;
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = (path, reveal);
        Ok(())
    }
}

/// One address only: a local part, a domain with a dot, no spaces or separators that would add
/// another recipient to the message.
fn is_plausible_email(address: &str) -> bool {
    let Some((local, domain)) = address.split_once('@') else {
        return false;
    };
    address.len() <= 254
        && !local.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains('@')
        && !address
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || ",;<>\"?&".contains(c))
}

pub fn open_url_in_os(url: &str) -> Result<(), String> {
    #[cfg(all(target_os = "macos", feature = "app-store"))]
    {
        macos_autofill_bridge::system::open_url(url)
    }
    #[cfg(all(target_os = "macos", not(feature = "app-store")))]
    {
        std::process::Command::new("open")
            .arg(url)
            .spawn()
            .map_err(|err| format!("ouverture du navigateur impossible : {err}"))?;
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open")
            .arg(url)
            .spawn()
            .map_err(|err| format!("ouverture du navigateur impossible : {err}"))?;
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn()
            .map_err(|err| format!("ouverture du navigateur impossible : {err}"))?;
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = url;
        Ok(())
    }
}

fn refresh_app_menu(state: &AppState) {
    let host = state
        .host
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clone();
    if let Some(host) = host {
        host.refresh_app_menu(state);
    }
}

#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Command {
    Status,
    GetSettings,
    SetMcpPermissions {
        previous: mcp_policy::Policy,
        policy: mcp_policy::Policy,
    },
    SaveSettings {
        settings: Box<Settings>,
    },
    SetBrowserRestriction {
        password: String,
        restricted_mode: bool,
        allowed_vault_ids: Vec<String>,
        autofill_only: bool,
        hide_page_eye: bool,
    },
    #[cfg(feature = "gpui-unlock")]
    RegisterAccount {
        #[serde(default)]
        account_type: settings::AccountType,
        email: String,
        password: String,
        secret: String,
        code: String,
    },
    AddAccount {
        name: String,
        #[serde(default)]
        email: String,
        #[serde(default)]
        color: String,
        password: String,
        #[serde(default)]
        remember_touch_id: bool,
    },
    JoinAccount {
        name: String,
        #[serde(default)]
        email: String,
        #[serde(default)]
        color: String,
        password: String,
        payload: String,
        #[serde(default)]
        remember_touch_id: bool,
    },
    JoinInitialAccount {
        #[serde(default)]
        name: String,
        #[serde(default)]
        email: String,
        password: String,
        payload: String,
        #[serde(default)]
        remember_touch_id: bool,
    },
    RemoveAccount {
        account_id: String,
    },
    #[cfg(feature = "gpui-unlock")]
    #[serde(skip)]
    ReconnectAccount {
        account_id: String,
    },
    UpdateAccount {
        account_id: String,
        name: String,
        email: String,
        color: String,
    },
    SetupAccountTotp {
        #[serde(default)]
        account_id: Option<String>,
    },
    EnableAccountTotp {
        #[serde(default)]
        account_id: Option<String>,
        current_password: String,
        secret: String,
        code: String,
    },
    ReplaceAccountTotp {
        #[serde(default)]
        account_id: Option<String>,
        current_password: String,
        totp_code: String,
        secret: String,
        code: String,
    },
    EnableTouchId {
        #[serde(default)]
        account_id: Option<String>,
        password: String,
    },
    DisableTouchId {
        #[serde(default)]
        account_id: Option<String>,
    },
    CreateRecoveryCode {
        #[serde(default)]
        account_id: Option<String>,
        current_password: String,
        #[serde(default)]
        totp_code: Option<String>,
    },
    RevokeRecoveryCode {
        #[serde(default)]
        account_id: Option<String>,
        current_password: String,
        #[serde(default)]
        totp_code: Option<String>,
    },
    RestoreOnNewDevice {
        totp_code: String,
        path: String,
        password: String,
        recovery: Option<String>,
    },
    RecoverWithCode {
        #[serde(default)]
        recovery_totp: Option<String>,
        #[serde(default)]
        account_id: Option<String>,
        #[serde(default)]
        path: Option<String>,
        recovery_code: String,
        new_password: String,
        remember_touch_id: bool,
    },
    ChangeMasterPassword {
        #[serde(default)]
        account_id: Option<String>,
        current_password: String,
        new_password: String,
        #[serde(default)]
        totp_code: Option<String>,
    },
    Unlock {
        #[serde(default)]
        account_id: Option<String>,
        #[serde(default)]
        path: Option<String>,
        password: String,
        create: bool,
        remember_touch_id: bool,
        #[serde(default)]
        totp_code: Option<String>,
    },
    UnlockTouchId {
        #[serde(default)]
        account_id: Option<String>,
        #[serde(default)]
        path: Option<String>,
        #[serde(default)]
        totp_code: Option<String>,
    },
    BrowserUnlockApprove {
        request_id: String,
        #[serde(default)]
        password: Option<String>,
    },
    BrowserUnlockDeny {
        request_id: String,
    },
    StartEmbeddedTouchId {
        #[serde(default)]
        account_id: Option<String>,
        #[serde(default)]
        path: Option<String>,
        /// Set when the person confirms a browser unlock request instead of opening an account.
        #[serde(default)]
        browser_request_id: Option<String>,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    },
    UpdateEmbeddedTouchIdRect {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    },
    CancelEmbeddedTouchId,
    SecurityAudit {
        #[serde(default)]
        account_id: Option<String>,
    },
    DismissSecurityAlert {
        #[serde(default)]
        account_id: Option<String>,
        alert_key: String,
    },
    RestoreSecurityAlert {
        #[serde(default)]
        account_id: Option<String>,
        alert_key: String,
    },
    RestoreAllSecurityAlerts {
        #[serde(default)]
        account_id: Option<String>,
    },
    ListItemActivity { account_id: String, item_id: Uuid },
    ListActivityLog {
        #[serde(default)]
        account_id: Option<String>,
        #[serde(default)]
        limit: Option<usize>,
    },
    ClearActivityLog {
        #[serde(default)]
        account_id: Option<String>,
    },
    CheckBreachedPasswords {
        #[serde(default)]
        account_id: Option<String>,
    },
    RefreshTfaDirectory,
    /// Locks every account: an account id the interface sends is ignored.
    Lock {},
    ListVaults,
    CreateVault {
        #[serde(default)]
        account_id: Option<String>,
        name: String,
        kind: String,
    },
    DeleteVault {
        vault_id: String,
    },
    SetVaultAgentAccess {
        vault_id: String,
        expected: String,
        agents: String,
    },
    SetVaultAppAccess {
        vault_id: String,
        app: String,
        enabled: bool,
    },
    SetVaultAccess {
        vault_id: String,
        desktop: bool,
        mobile: bool,
        browser: bool,
        cli: bool,
        agents: String,
    },
    SetVaultDetails {
        vault_id: String,
        name: String,
        #[serde(default)]
        icon: String,
        #[serde(default)]
        description: String,
    },
    ListItems {
        vault_id: String,
    },
    ListAllItems,
    ListArchivedItems,
    ListDeletedItems,
    GetItem {
        item_id: String,
    },
    PutItem {
        vault_id: String,
        item: ItemDraft,
    },
    CopyItemToVaults {
        item_id: String,
        target_vault_ids: Vec<String>,
    },
    LinkedCopies {
        item_id: String,
    },
    SetAgentOpenVault {
        vault_id: String,
        open: bool,
    },
    UseLinkedVersion {
        item_id: String,
    },
    UnlinkItem {
        item_id: String,
    },
    ToggleFavorite {
        item_id: String,
        favorite: bool,
    },
    ArchiveItem {
        item_id: String,
        archived: bool,
    },
    DeleteItem {
        item_id: String,
    },
    RestoreItem {
        item_id: String,
    },
    PurgeItem {
        item_id: String,
    },
    EmptyTrash {
        #[serde(default)]
        account_id: Option<String>,
    },
    WifiQr {
        ssid: String,
        password: String,
        security: String,
    },
    QrSvg {
        payload: String,
    },
    SetLargeTypeActive {
        active: bool,
    },
    Search {
        query: String,
    },
    Totp {
        item_id: String,
    },
    Generate {
        length: usize,
        digits: bool,
        symbols: bool,
    },
    #[cfg(feature = "gpui-unlock")]
    AuthenticatorImport { payload: String, apply: bool },
    ImportCsv {
        vault_id: String,
        csv: String,
    },
    PreviewCsv {
        #[serde(default)]
        path: Option<String>,
        #[serde(default)]
        csv: Option<String>,
    },
    ScanDownloadsImports {
        #[serde(default)]
        since_ms: Option<u64>,
    },
    OpenBrowserExport {
        source: String,
    },
    PickImportFile,
    #[serde(rename = "preview_1pux")]
    Preview1Pux {
        path: String,
    },
    #[serde(rename = "import_1pux")]
    Import1Pux {
        #[serde(default)]
        account_id: Option<String>,
        path: String,
        mode: String,
        vault_id: Option<String>,
        #[serde(default)]
        delete_source: bool,
    },
    PickCxfFile,
    PreviewCxf {
        path: String,
    },
    ImportCxf {
        #[serde(default)]
        account_id: Option<String>,
        path: String,
        vault_id: Option<String>,
        #[serde(default)]
        delete_source: bool,
    },
    RemovePasskey {
        item_id: String,
        credential_id: String,
    },
    MoveTotp {
        from_item_id: String,
        to_item_id: String,
        #[serde(default = "default_true")]
        include_recovery_codes: bool,
        #[serde(default)]
        overwrite_target: bool,
    },
    OpenMacosAutofillSettings,
    MacosAutofillState,
    EnableMacosAutofill,
    SyncMacosAutofill,
    PickAttachment {
        item_id: String,
    },
    RemoveAttachment {
        item_id: String,
        attachment_id: String,
    },
    SaveAttachment {
        item_id: String,
        attachment_id: String,
    },
    PreviewAttachment {
        item_id: String,
        attachment_id: String,
    },
    ImportCsvFile {
        vault_id: String,
        path: String,
        #[serde(default)]
        delete_source: bool,
    },
    ExportBackup {
        #[serde(default)]
        account_id: Option<String>,
        passphrase: String,
        #[serde(default)]
        choose_path: bool,
    },
    ExportCsv {
        #[serde(default)]
        account_id: Option<String>,
        #[serde(default)]
        vault_id: Option<String>,
    },
    ExportCxf {
        #[serde(default)]
        account_id: Option<String>,
        #[serde(default)]
        vault_id: Option<String>,
    },
    RevealInFinder {
        path: String,
    },
    OpenDataFolder,
    OpenExternalUrl {
        url: String,
    },
    /// A new message inviting someone to install LocalVault, with no vault shared yet.
    ComposeAppInvitation {
        email: String,
        subject: String,
        body: String,
    },
    IdentityCard {
        #[serde(default)]
        account_id: Option<String>,
    },
    ShareInvite {
        vault_id: String,
        card: String,
        label: String,
        role: String,
        #[serde(default)]
        totp_code: Option<String>,
        #[serde(default)]
        current_password: Option<String>,
    },
    AcceptShare {
        #[serde(default)]
        account_id: Option<String>,
        payload: String,
    },
    // Only the native event loop may hand a local path to the engine.
    #[serde(skip)]
    ReceiveInvitationFile { path: std::path::PathBuf, replace_later: bool },
    PendingInvitationFile,
    DismissInvitationFile,
    #[serde(skip)]
    JoinCompanyInvitation {
        signature: String,
        totp_code: String,
        current_password: Option<String>,
    },
    JoinInvitationFile {
        #[serde(default)]
        account_id: Option<String>,
    },
    JoinedInvitations,
    GiveUpInvitation {
        vault_id: String,
    },
    /// Only the native invitation screen can present a signed file after confirmation.
    #[serde(skip)]
    PresentPreparedInvitation {
        contents: String,
        draft: Option<(String, String)>,
    },
    #[serde(skip)]
    SavePreparedInvitation {
        contents: String,
        title: String,
    },
    CreateEmailInvitation {
        #[serde(skip)]
        prepare_only: bool,
        vault_id: String,
        #[serde(default)]
        retry_token: Option<String>,
        email: String,
        role: String,
        subject: String,
        body: String,
        /// The person administers every shared vault of the owner, `vault_id` being one.
        #[serde(default)]
        all_vaults: bool,
        #[serde(default)]
        totp_code: Option<String>,
        #[serde(default)]
        current_password: Option<String>,
    },
    WithdrawFullAccess {
        vault_id: String,
        ed25519: String,
    },
    ListEmailInvitations,
    AcceptEmailInvitation {
        vault_id: String,
        token: String,
        #[serde(default)]
        totp_code: Option<String>,
        #[serde(default)]
        current_password: Option<String>,
    },
    CancelEmailInvitation {
        vault_id: String,
        token: String,
    },
    ListMembers {
        vault_id: String,
    },
    RevokeMember {
        vault_id: String,
        ed25519: String,
        #[serde(default)]
        totp_code: Option<String>,
        #[serde(default)]
        current_password: Option<String>,
    },
    SetMemberRole {
        vault_id: String,
        ed25519: String,
        role: String,
        #[serde(default)]
        totp_code: Option<String>,
        #[serde(default)]
        current_password: Option<String>,
    },
    ListVaultTransfers,
    OfferVaultTransfer {
        vault_id: String,
        ed25519: String,
        #[serde(default)]
        totp_code: Option<String>,
        #[serde(default)]
        current_password: Option<String>,
    },
    AnswerVaultTransfer {
        vault_id: String,
        transfer_id: String,
        accept: bool,
        #[serde(default)]
        current_password: Option<String>,
    },
    CancelVaultTransfer {
        vault_id: String,
        transfer_id: String,
    },
    PairingQr {
        #[serde(default)]
        account_id: Option<String>,
        #[serde(default)]
        totp_code: Option<String>,
        #[serde(default)]
        current_password: Option<String>,
    },
    AcceptPairing {
        #[serde(default)]
        account_id: Option<String>,
        payload: String,
    },
    Peers {
        #[serde(default)]
        account_id: Option<String>,
    },
    PeerSummaries {
        #[serde(default)]
        account_id: Option<String>,
    },
    RevokePeer {
        #[serde(default)]
        account_id: Option<String>,
        endpoint_id: String,
    },
    SyncNow {
        #[serde(default)]
        account_id: Option<String>,
    },
    DetectCloudFolders,
    PickSyncFolder {
        #[serde(default)]
        initial_dir: Option<String>,
        #[serde(default)]
        title: Option<String>,
    },
    SetSyncFolder {
        path: String,
        #[serde(default)]
        account_id: Option<String>,
    },
    BackupStatus {
        #[serde(default)]
        account_id: Option<String>,
    },
    RunAutoBackup {
        #[serde(default)]
        account_id: Option<String>,
    },
    PickBackupFile,
    RestoreBackupFile {
        path: String,
        #[serde(default)]
        passphrase: Option<String>,
        #[serde(default)]
        recovery_code: Option<String>,
        #[serde(default)]
        new_master_password: Option<String>,
        #[serde(default)]
        target_path: Option<String>,
    },
    EnrollGuardian {
        #[serde(default)]
        account_id: Option<String>,
        card: String,
        #[serde(default)]
        label: String,
    },
    PushGuardians {
        #[serde(default)]
        account_id: Option<String>,
    },
    RevokeGuardian {
        #[serde(default)]
        account_id: Option<String>,
        endpoint_id: String,
    },
    DeleteGuardedVault {
        #[serde(default)]
        account_id: Option<String>,
        owner_ed25519_hex: String,
    },
    CreateGuardianRestoreQr {
        #[serde(default)]
        account_id: Option<String>,
        owner_ed25519_hex: String,
    },
    RestoreFromGuardianQr {
        #[serde(default)]
        totp_code: Option<String>,
        restore_qr: String,
        #[serde(default)]
        passphrase: Option<String>,
        #[serde(default)]
        recovery_code: Option<String>,
        #[serde(default)]
        new_master_password: Option<String>,
        #[serde(default)]
        target_path: Option<String>,
    },
    SaveEmergencyKit {
        account_id: String,
        current_password: String,
        totp_code: Option<String>,
    },
    ExportEmergencyKit {
        #[serde(default)]
        account_id: Option<String>,
        recovery_code: String,
    },
    PendingHost,
    PollApprovals,
    ApproveHost {
        accept: bool,
        #[serde(default)]
        expected_key: Option<String>,
    },
    ClearMcpAuth,
    InstallHost {
        host_path: String,
        extension_id: String,
    },
    Copy {
        text: String,
    },
    GetFavicons {
        #[serde(default)]
        hosts: Vec<String>,
        #[serde(default)]
        item_ids: Vec<String>,
    },
    SaveFavicon {
        #[serde(default)]
        host: Option<String>,
        #[serde(default)]
        item_id: Option<String>,
        data_url: String,
    },
    DeleteFavicon {
        #[serde(default)]
        host: Option<String>,
        #[serde(default)]
        item_id: Option<String>,
    },
    CaptureQrScreen,
    InspectDefaultManagerEnvironment,
    OpenDefaultManagerTarget {
        action: String,
        #[serde(default)]
        target: Option<String>,
    },
}

tokio::task_local! {
    /// Local to a single screen command, never shared with a browser or another screen.
    static SCREEN_ACCOUNT: String;
}

pub async fn dispatch_for_account(
    state: &Arc<AppState>,
    host: &Arc<dyn Host>,
    account_id: String,
    command: Command,
) -> Result<Value, String> {
    SCREEN_ACCOUNT.scope(account_id, dispatch(state, host, command)).await
}

fn screen_account_ids(state: &AppState) -> Vec<String> {
    SCREEN_ACCOUNT.try_with(|id| vec![id.clone()])
        .unwrap_or_else(|_| ordered_unlocked_account_ids(state))
}

/// Answers one command of the interface.
pub async fn dispatch(
    state: &Arc<AppState>,
    host: &Arc<dyn Host>,
    command: Command,
) -> Result<Value, String> {
    match command {
        Command::Status
        | Command::PendingHost
        | Command::PollApprovals
        | Command::Totp { .. }
        | Command::GetSettings
        | Command::GetFavicons { .. } => {}
        _ => {
            touch(state);
            note_use();
        }
    }
    match command {
        Command::Status => Ok(status(state)),
        Command::GetSettings => {
            let current = state
                .settings
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .clone();
            Ok(json!(current))
        }
        Command::SetMcpPermissions { previous, policy } => {
            policy.save(state, previous).await?;
            Ok(json!(true))
        }
        Command::SaveSettings { settings } => {
            let mut normalized = settings.normalized();
            let (prev_launch, prev_restricted, prev_allowed, prev_autofill_only, prev_hide_eye) = {
                let current = state.settings.lock().unwrap_or_else(|err| err.into_inner());
                (
                    current.launch_at_login,
                    current.browser_restricted_mode,
                    current.browser_allowed_vault_ids.clone(),
                    current.browser_autofill_only,
                    current.browser_hide_page_eye,
                )
            };
            if prev_restricted {
                normalized.browser_restricted_mode = prev_restricted;
                normalized.browser_allowed_vault_ids = prev_allowed;
                normalized.browser_autofill_only = prev_autofill_only;
                normalized.browser_hide_page_eye = prev_hide_eye;
            }
            if normalized.launch_at_login != prev_launch {
                host.set_launch_at_login(normalized.launch_at_login)?;
            }
            normalized.save()?;
            host.apply_menu_bar_settings(
                normalized.keep_in_menu_bar,
                normalized.menu_bar_click_action == "menu",
            );
            *state.settings.lock().unwrap_or_else(|err| err.into_inner()) = normalized.clone();
            for node in all_unlocked_nodes(state) {
                node.set_auto_backup_enabled(normalized.auto_backup_enabled);
                ui(node.store().lock().unwrap_or_else(|e|e.into_inner())
                    .set_activity_retention(normalized.activity_retention_days))?;
            }
            Ok(json!(normalized))
        }
        Command::SetBrowserRestriction {
            password,
            restricted_mode,
            allowed_vault_ids,
            autofill_only,
            hide_page_eye,
        } => {
            let password = Zeroizing::new(password);
            let acc_id = resolve_account_id(state, Some(PRIMARY_ACCOUNT_ID));
            let verified = with_account_store(state, &acc_id, |store| {
                let ok = ui(store.verify_master_password(&password))?;
                Ok(json!(ok))
            })?;
            if verified != json!(true) {
                return Err("mot de passe incorrect".into());
            }
            let normalized = {
                let mut current = state.settings.lock().unwrap_or_else(|err| err.into_inner());
                current.browser_restricted_mode = restricted_mode;
                current.browser_allowed_vault_ids = allowed_vault_ids;
                current.browser_autofill_only = autofill_only;
                current.browser_hide_page_eye = hide_page_eye;
                let next = current.clone().normalized();
                next.save()?;
                *current = next.clone();
                next
            };
            Ok(json!(normalized))
        }
        #[cfg(feature = "gpui-unlock")]
        Command::RegisterAccount { account_type, email, password, secret, code } => {
            registration::register(state, account_type, email, Zeroizing::new(password), Zeroizing::new(secret), code)
        }
        Command::AddAccount {
            name,
            email,
            color,
            password,
            remember_touch_id,
        } => {
            let trimmed_name = name.trim().to_string();
            if trimmed_name.is_empty() {
                return Err("le nom du compte est requis".into());
            }
            if password.len() < 8 {
                return Err("le mot de passe doit contenir au moins 8 caractères".into());
            }
            let password = Zeroizing::new(password);
            let account_id = format!("acc-{}", &Uuid::new_v4().simple().to_string()[..12]);
            let db_path = account_dir(&account_id).join("vault.db");
            let record = AccountRecord {
                id: account_id.clone(),
                name: trimmed_name,
                email: email.trim().to_string(),
                color: if color.trim().is_empty() {
                    "indigo".into()
                } else {
                    color.trim().to_string()
                },
                db_path: db_path.display().to_string(),
                sync_folder_path: String::new(),
            };
            open_account_vault(
                state,
                &account_id,
                &db_path,
                &password,
                VaultOpening {
                    create: true,
                    via_master_password: true,
                    ensure_personal: true,
                    totp_code: None,
                },
            )
            .await?;
            let saved = {
                let mut guard = state.settings.lock().unwrap_or_else(|err| err.into_inner());
                let mut current = guard.clone();
                current.accounts.push(record);
                current.active_account_id = account_id.clone();
                current.active_collection_id.clear();
                let current = current.normalized();
                current.save().map(|()| *guard = current)
            };
            if let Err(message) = saved {
                lock_account(state, Some(&account_id)).await;
                return Err(message);
            }
            if remember_touch_id {
                let _ = touch::store_password_for(&account_id, &password);
            }
            let mut reply = status(state);
            if let Some(obj) = reply.as_object_mut() {
                obj.insert("created_account_id".into(), json!(account_id));
            }
            Ok(reply)
        }
        Command::JoinAccount {
            name,
            email,
            color,
            password,
            payload,
            remember_touch_id,
        } => {
            let trimmed_name = name.trim().to_string();
            if trimmed_name.is_empty() {
                return Err("le nom du compte est requis".into());
            }
            if password.len() < 8 {
                return Err("le mot de passe local doit contenir au moins 8 caractères".into());
            }
            let trimmed_payload = payload.trim().to_string();
            if trimmed_payload.is_empty() {
                return Err("collez le code d'appairage du compte à rejoindre".into());
            }
            let password = Zeroizing::new(password);
            let account_id = format!("acc-{}", &Uuid::new_v4().simple().to_string()[..12]);
            let dir = account_dir(&account_id);
            let db_path = dir.join("vault.db");
            let node = pairing_node(state, &account_id, &db_path, &password).await?;
            let report = match node.connect_with_pairing(&trimmed_payload).await {
                Ok(report) => report,
                Err(err) => {
                    #[cfg(feature = "gpui-unlock")]
                    node.shutdown().await;
                    lock_account(state, Some(&account_id)).await;
                    account_link::forget_account(&account_id);
                    let _ = std::fs::remove_dir_all(&dir);
                    return Err(format!("échec de la connexion au compte : {err}"));
                }
            };
            {
                let mut store = node.store().lock().unwrap_or_else(|err| err.into_inner());
                let _ = store.ensure_personal_vault();
            }
            #[cfg(feature = "gpui-unlock")]
            node.shutdown().await;
            let record = AccountRecord {
                id: account_id.clone(),
                name: trimmed_name,
                email: email.trim().to_string(),
                color: if color.trim().is_empty() {
                    "emerald".into()
                } else {
                    color.trim().to_string()
                },
                db_path: db_path.display().to_string(),
                sync_folder_path: String::new(),
            };
            let saved = {
                let mut guard = state.settings.lock().unwrap_or_else(|err| err.into_inner());
                let mut current = guard.clone();
                current.accounts.push(record);
                current.active_account_id = account_id.clone();
                current.active_collection_id.clear();
                let current = current.normalized();
                settings::AccountType::initialize_pairing(&account_id, &trimmed_payload)
                    .and_then(|()| current.save()).map(|()| *guard = current)
            };
            if let Err(message) = saved {
                lock_account(state, Some(&account_id)).await;
                return Err(message);
            }
            if remember_touch_id && !cfg!(feature = "gpui-unlock") {
                let _ = touch::store_password_for(&account_id, &password);
            }
            let mut reply = status(state);
            if let Some(obj) = reply.as_object_mut() {
                obj.insert("joined_account_id".into(), json!(account_id));
                obj.insert("applied_ops".into(), json!(report.applied_ops));
            }
            Ok(reply)
        }
        Command::JoinInitialAccount {
            name,
            email,
            password,
            payload,
            remember_touch_id,
        } => {
            let trimmed_payload = payload.trim().to_string();
            if trimmed_payload.is_empty() {
                return Err("collez le code d'appairage du compte à rejoindre".into());
            }
            if password.len() < 8 {
                return Err(
                    "le mot de passe local doit contenir au moins 8 caractères".into(),
                );
            }
            let db_path = primary_db_path();
            if db_path.exists() {
                return Err(
                    "un coffre principal existe déjà sur cet appareil ; utilisez « Ajouter un compte » après déverrouillage"
                        .into(),
                );
            }
            let password = Zeroizing::new(password);
            let node = pairing_node(state, PRIMARY_ACCOUNT_ID, &db_path, &password).await?;
            let report = match node.connect_with_pairing(&trimmed_payload).await {
                Ok(report) => report,
                Err(err) => {
                    #[cfg(feature = "gpui-unlock")]
                    node.shutdown().await;
                    lock_account(state, Some(PRIMARY_ACCOUNT_ID)).await;
                    account_link::forget_account(PRIMARY_ACCOUNT_ID);
                    let _ = std::fs::remove_file(&db_path);
                    let _ = std::fs::remove_file(format!("{}-wal", db_path.display()));
                    let _ = std::fs::remove_file(format!("{}-shm", db_path.display()));
                    return Err(format!("échec de la connexion au compte : {err}"));
                }
            };
            {
                let mut store = node.store().lock().unwrap_or_else(|err| err.into_inner());
                let _ = store.ensure_personal_vault();
            }
            #[cfg(feature = "gpui-unlock")]
            node.shutdown().await;
            let trimmed_name = name.trim().to_string();
            let trimmed_email = email.trim().to_string();
            let saved = {
                let mut guard = state.settings.lock().unwrap_or_else(|err| err.into_inner());
                let mut current = guard.clone();
                if !trimmed_name.is_empty() {
                    current.profile_name = trimmed_name.clone();
                    if let Some(primary) = current
                        .accounts
                        .iter_mut()
                        .find(|a| a.id == PRIMARY_ACCOUNT_ID)
                    {
                        primary.name = trimmed_name;
                    }
                }
                if !trimmed_email.is_empty() {
                    current.profile_email = trimmed_email.clone();
                    if let Some(primary) = current
                        .accounts
                        .iter_mut()
                        .find(|a| a.id == PRIMARY_ACCOUNT_ID)
                    {
                        primary.email = trimmed_email;
                    }
                }
                current.active_account_id = PRIMARY_ACCOUNT_ID.to_string();
                current.active_collection_id.clear();
                let current = current.normalized();
                settings::AccountType::initialize_pairing(PRIMARY_ACCOUNT_ID, &trimmed_payload)
                    .and_then(|()| current.save()).map(|()| *guard = current)
            };
            if let Err(message) = saved {
                lock_account(state, Some(PRIMARY_ACCOUNT_ID)).await;
                return Err(message);
            }
            if remember_touch_id && !cfg!(feature = "gpui-unlock") {
                let _ = touch::store_password_for(PRIMARY_ACCOUNT_ID, &password);
            }
            let mut reply = status(state);
            if let Some(obj) = reply.as_object_mut() {
                obj.insert("joined_account_id".into(), json!(PRIMARY_ACCOUNT_ID));
                obj.insert("applied_ops".into(), json!(report.applied_ops));
            }
            Ok(reply)
        }
        Command::RemoveAccount { account_id } => {
            if account_id.is_empty() || account_id == PRIMARY_ACCOUNT_ID {
                return Err("le compte principal ne peut pas être retiré".into());
            }
            lock_account(state, Some(&account_id)).await;
            touch::clear_password_for(&account_id)?;
            account_link::forget_account(&account_id);
            agent_open::forget_account(state, &account_id)?;
            {
                let mut current = state.settings.lock().unwrap_or_else(|err| err.into_inner());
                let mut next = current.clone();
                #[cfg(feature = "gpui-unlock")]
                next.disconnect_secondary(&account_id)?;
                #[cfg(not(feature = "gpui-unlock"))]
                next.accounts.retain(|a| a.id != account_id);
                let next = next.normalized();
                next.save()?;
                *current = next;
            }
            state.master_unlocked_this_run.lock().unwrap_or_else(|e| e.into_inner()).remove(&account_id);
            Ok(status(state))
        }
        #[cfg(feature = "gpui-unlock")]
        Command::ReconnectAccount { account_id } => {
            // Restore the reference only. The regular unlock flow still owns authentication.
            {
                let mut current = state.settings.lock().unwrap_or_else(|e| e.into_inner());
                let mut next = current.clone();
                next.reconnect_secondary(&account_id)?;
                next.save()?;
                *current = next;
            }
            Ok(status(state))
        }
        Command::UpdateAccount {
            account_id,
            name,
            email,
            color,
        } => {
            let trimmed_name = name.trim().to_string();
            if trimmed_name.is_empty() {
                return Err("le nom du compte est requis".into());
            }
            let trimmed_email = email.trim().to_string();
            let valid_color = match color.trim() {
                "blue" | "indigo" | "emerald" | "amber" | "rose" | "slate" => {
                    color.trim().to_string()
                }
                _ => "blue".to_string(),
            };
            {
                let mut current = state.settings.lock().unwrap_or_else(|err| err.into_inner());
                let Some(acc) = current.accounts.iter_mut().find(|a| a.id == account_id) else {
                    return Err("compte introuvable".into());
                };
                acc.name = trimmed_name.clone();
                acc.email = trimmed_email.clone();
                acc.color = valid_color.clone();
                if account_id == PRIMARY_ACCOUNT_ID {
                    current.profile_name = trimmed_name;
                    current.profile_email = trimmed_email;
                    current.profile_color = valid_color;
                }
                let next = current.clone().normalized();
                if state.persist_settings {
                    next.save()?;
                }
                *current = next;
            }
            Ok(status(state))
        }
        Command::SetupAccountTotp { account_id } => {
            let acc_id = resolve_account_id(state, account_id.as_deref());
            with_account_store(state, &acc_id, |_| Ok(()))?;
            let (acc_name, acc_email, _) = {
                let s = state.settings.lock().unwrap_or_else(|err| err.into_inner());
                s.account_identity(&acc_id)
            };
            let label = if !acc_email.trim().is_empty() {
                format!("{} ({})", acc_name.trim(), acc_email.trim())
            } else {
                acc_name.trim().to_string()
            };
            let secret = ui(generate_totp_secret())?;
            let uri = build_totp_otpauth_uri("LocalVault", &label, &secret);
            let svg = qr_svg(&uri)?;
            Ok(json!({
                "account_id": acc_id,
                "secret": secret.as_str(),
                "uri": uri,
                "qr_svg": svg,
            }))
        }
        Command::EnableAccountTotp {
            account_id,
            current_password,
            secret,
            code,
        } => {
            let acc_id = resolve_account_id(state, account_id.as_deref());
            let current_password = Zeroizing::new(current_password);
            let secret = Zeroizing::new(secret);
            let created_at = with_account_store_mut(state, &acc_id, |store| {
                let ts = ui(store.enable_account_totp(&current_password, &secret, &code))?;
                let _ = store.record_activity(
                    "totp_enabled",
                    "2FA du compte activée",
                    "Protection par code à 6 chiffres activée pour les actions critiques",
                    None,
                    None,
                );
                Ok(ts)
            })?;
            if let Ok(node) = node_for_account(state, Some(&acc_id)) { node.schedule_credential_backup(); }
            Ok(json!({
                "ok": true,
                "account_id": acc_id,
                "created_at": created_at,
            }))
        }
        Command::ReplaceAccountTotp {
            account_id,
            current_password,
            totp_code,
            secret,
            code,
        } => {
            let acc_id = resolve_account_id(state, account_id.as_deref());
            check_totp_guard_rate_limit(state, &acc_id)?;
            let current_password = Zeroizing::new(current_password);
            let secret = Zeroizing::new(secret);
            let res = with_account_store_mut(state, &acc_id, |store| {
                ui(store.replace_account_totp(&current_password, &totp_code, &secret, &code))?;
                let _ = store.record_activity(
                    "totp_replaced",
                    "Application 2FA du compte changée",
                    "La double authentification utilise désormais une autre application",
                    None,
                    None,
                );
                Ok(())
            });
            match res {
                Ok(()) => {
                    if let Ok(node) = node_for_account(state, Some(&acc_id)) { node.schedule_credential_backup(); }
                    clear_totp_guard_failures(state, &acc_id);
                    Ok(json!({ "ok": true, "account_id": acc_id }))
                }
                Err(err) => {
                    if err.to_lowercase().contains("2fa") || err.to_lowercase().contains("totp") {
                        record_totp_guard_failure(state, &acc_id);
                    }
                    Err(err)
                }
            }
        }
        Command::EnableTouchId {
            account_id,
            password,
        } => {
            let acc_id = resolve_account_id(state, account_id.as_deref());
            let password = Zeroizing::new(password);
            let verified = with_account_store(state, &acc_id, |store| {
                let ok = ui(store.verify_master_password(&password))?;
                Ok(json!(ok))
            })?;
            if verified != json!(true) {
                return Err("mot de passe incorrect".into());
            }
            touch::store_password_for(&acc_id, &password)?;
            {
                let mut current = state.settings.lock().unwrap_or_else(|err| err.into_inner());
                current.unlock_with_touch_id = true;
                current.save_unlock()?;
            }
            Ok(status(state))
        }
        Command::DisableTouchId { account_id } => {
            let acc_id = resolve_account_id(state, account_id.as_deref());
            touch::clear_password_for(&acc_id)?;
            if acc_id == PRIMARY_ACCOUNT_ID {
                let mut current = state.settings.lock().unwrap_or_else(|err| err.into_inner());
                current.unlock_with_touch_id = false;
                current.save_unlock()?;
            }
            Ok(status(state))
        }
        Command::CreateRecoveryCode {
            account_id,
            current_password,
            totp_code,
        } => {
            let acc_id = resolve_account_id(state, account_id.as_deref());
            let current_password = Zeroizing::new(current_password);
            verify_sensitive_action(state, &acc_id, &current_password, totp_code.as_deref())?;
            with_account_store_mut(state, &acc_id, |store| {
                let code = ui(store.create_recovery_code())?;
                let created_at = ui(store.has_recovery_code())?;
                let _ = store.record_activity(
                    "recovery_code_created",
                    "Kit d'urgence généré",
                    "Nouveau code de récupération créé pour ce compte",
                    None,
                    None,
                );
                Ok(json!({
                    "code": code.as_str(),
                    "created_at": created_at,
                }))
            })
        }
        Command::RevokeRecoveryCode {
            account_id,
            current_password,
            totp_code,
        } => {
            let acc_id = resolve_account_id(state, account_id.as_deref());
            let current_password = Zeroizing::new(current_password);
            verify_sensitive_action(state, &acc_id, &current_password, totp_code.as_deref())?;
            with_account_store_mut(state, &acc_id, |store| {
                ui(store.revoke_recovery_code())?;
                let _ = store.record_activity(
                    "recovery_code_revoked",
                    "Kit d'urgence révoqué",
                    "Code de récupération supprimé",
                    None,
                    None,
                );
                Ok(())
            })?;
            if let Ok(node) = node_for_account(state, Some(&acc_id)) { node.schedule_credential_backup(); }
            Ok(json!({ "ok": true }))
        }
        Command::RestoreOnNewDevice { path, password, recovery, totp_code } => {
            let password = Zeroizing::new(password);
            let dest = resolve_account_path(state, PRIMARY_ACCOUNT_ID, None);
            check_totp_guard_rate_limit(state, PRIMARY_ACCOUNT_ID)?;
            let result = restore_on_new_device(&dest, Path::new(&path), &password, recovery, &this_device_id()?, &totp_code);
            if result.is_err() { record_totp_guard_failure(state, PRIMARY_ACCOUNT_ID); }
            result?;
            Ok(json!({ "restored": true }))
        }
        Command::RecoverWithCode {
            recovery_totp,
            account_id,
            path,
            recovery_code,
            new_password,
            remember_touch_id,
        } => {
            let acc_id = account_id
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(PRIMARY_ACCOUNT_ID)
                .to_string();
            let resolved_path = resolve_account_path(state, &acc_id, path.as_deref());
            let recovery_code = Zeroizing::new(recovery_code);
            let new_password = Zeroizing::new(new_password);
            let generation = state.generation();
            if cfg!(feature = "gpui-unlock") && (recovery_totp.is_none() || new_password.chars().count() < 12) {
                return Err("Choisissez au moins 12 caractères et confirmez votre identité.".into());
            }
            check_totp_guard_rate_limit(state, &acc_id)?;
            let device = this_device_id()?;
            let result = Store::recover_with_authenticator(
                &resolved_path, &recovery_code, &new_password,
                recovery_totp.as_deref().map(|code| (device.as_str(), code)),
            );
            if result.is_err() { record_totp_guard_failure(state, &acc_id); }
            let store = ui(result)?;
            // Recovery has already replaced the master password. Never leave a session
            // open behind an error, or invite the user to repeat a completed recovery.
            let remembered = if remember_touch_id {
                touch::store_password_for(&acc_id, &new_password)
            } else {
                touch::clear_password_for(&acc_id)
            };
            if remembered.is_err() {
                lock_account(state, Some(&acc_id)).await;
                return Err("Compte récupéré. Le déverrouillage biométrique n’a pas pu être mis à jour. Utilisez votre nouveau mot de passe.".into());
            }
            #[cfg(feature = "gpui-unlock")]
            device::remember_login(&resolved_path);
            bind_account_store(state, &acc_id, store, &resolved_path, VaultOpening::recovered(), generation).await
        }
        Command::ChangeMasterPassword {
            account_id,
            current_password,
            new_password,
            totp_code,
        } => {
            let acc_id = resolve_account_id(state, account_id.as_deref());
            let current_password = Zeroizing::new(current_password);
            let new_password = Zeroizing::new(new_password);
            verify_sensitive_action(state, &acc_id, &current_password, totp_code.as_deref())?;
            with_account_store_mut(state, &acc_id, |store| {
                ui(store.change_master_password(&current_password, &new_password))?;
                let _ = store.record_activity(
                    "master_password_changed",
                    "Mot de passe modifié",
                    "Clé principale du compte renouvelée",
                    None,
                    None,
                );
                Ok(())
            })?;
            if touch::is_enabled_for(&acc_id) {
                let _ = touch::store_password_for(&acc_id, &new_password);
            }
            let _ = account_link::remember(state, &acc_id, &new_password, state.generation());
            if let Ok(node) = node_for_account(state, Some(&acc_id)) {
                let _ = node.backup_folder_now();
            }
            Ok(json!({ "ok": true }))
        }
        Command::Unlock {
            account_id,
            path,
            password,
            create,
            remember_touch_id,
            totp_code,
        } => {
            let acc_id = account_id
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(PRIMARY_ACCOUNT_ID)
                .to_string();
            let resolved_path = resolve_account_path(state, &acc_id, path.as_deref());
            let password = Zeroizing::new(password);
            let value = open_account_vault(
                state,
                &acc_id,
                &resolved_path,
                &password,
                VaultOpening {
                    create,
                    via_master_password: true,
                    ensure_personal: true,
                    totp_code: totp_code.as_deref(),
                },
            )
            .await?;
            let remembered = if remember_touch_id {
                touch::store_password_for(&acc_id, &password)
            } else {
                touch::clear_password_for(&acc_id)
            };
            if let Err(err) = remembered {
                lock_account(state, Some(&acc_id)).await;
                return Err(err);
            }
            touch_embedded::cancel(host);
            Ok(value)
        }
        Command::UnlockTouchId {
            account_id,
            path,
            totp_code,
        } => {
            touch_embedded::cancel(host);
            let acc_id = account_id
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(PRIMARY_ACCOUNT_ID)
                .to_string();
            let resolved_path = resolve_account_path(state, &acc_id, path.as_deref());
            let policy = device_unlock_policy_for(state, &acc_id);
            if !policy.allowed {
                return Err(policy.reason.unwrap_or_else(|| {
                    "saisissez votre mot de passe pour déverrouiller".into()
                }));
            }
            // Touch ID already passed and only the 2FA code was missing: the code finishes it.
            let awaiting = totp_code
                .as_deref()
                .and_then(|_| touch_password_awaiting_code(state, &acc_id, &resolved_path));
            let password = match awaiting {
                Some(password) => password,
                None => {
                    touch::load_password_for(
                        &acc_id,
                        policy.allow_biometrics,
                        policy.allow_mac_password,
                    )
                    .await?
                }
            };
            open_account_vault(
                state,
                &acc_id,
                &resolved_path,
                &password,
                VaultOpening {
                    create: false,
                    via_master_password: false,
                    ensure_personal: true,
                    totp_code: totp_code.as_deref(),
                },
            )
            .await
        }
        Command::BrowserUnlockApprove {
            request_id,
            password,
        } => {
            let account_id = pending_browser_unlock_account(state, &request_id)?;
            let password = password.map(Zeroizing::new).filter(|pw| !pw.is_empty());
            if let Some(password) = password {
                let now = Instant::now();
                {
                    let mut failures = state
                        .ipc_unlock_failures
                        .lock()
                        .unwrap_or_else(|err| err.into_inner());
                    failures.retain(|t| now.saturating_duration_since(*t) < IPC_UNLOCK_WINDOW);
                    if failures.len() >= IPC_UNLOCK_MAX_ATTEMPTS {
                        return Err("Trop de tentatives. Réessayez dans quelques minutes.".into());
                    }
                }
                let verified = with_account_store(state, &account_id, |store| {
                    ui(store.verify_master_password(&password))
                })?;
                let mut failures = state
                    .ipc_unlock_failures
                    .lock()
                    .unwrap_or_else(|err| err.into_inner());
                if !verified {
                    failures.push(now);
                    return Err("Mot de passe incorrect.".into());
                }
                failures.clear();
            } else {
                let policy = device_unlock_policy_for(state, &account_id);
                if !policy.allowed || !(policy.allow_biometrics || policy.allow_mac_password) {
                    return Err(policy
                        .reason
                        .unwrap_or_else(|| "Saisissez votre mot de passe.".into()));
                }
                touch::load_password_for(
                    &account_id,
                    policy.allow_biometrics,
                    policy.allow_mac_password,
                )
            .await?;
            }
            approve_browser_unlock(state, &request_id)?;
            Ok(json!({ "approved": true }))
        }
        Command::BrowserUnlockDeny { request_id } => {
            deny_browser_unlock(state, &request_id);
            Ok(json!({ "denied": true }))
        }
        Command::StartEmbeddedTouchId {
            account_id,
            path,
            browser_request_id,
            x,
            y,
            width,
            height,
        } => {
            let browser_request_id = browser_request_id.filter(|id| !id.is_empty());
            let acc_id = match browser_request_id.as_deref() {
                Some(request_id) => pending_browser_unlock_account(state, request_id)?,
                None => account_id
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(PRIMARY_ACCOUNT_ID)
                    .to_string(),
            };
            let resolved_path = resolve_account_path(state, &acc_id, path.as_deref());
            let policy = device_unlock_policy_for(state, &acc_id);
            if !policy.allowed || !policy.allow_biometrics {
                touch_embedded::cancel(host);
                return Ok(json!({ "started": false }));
            }
            let reason = if browser_request_id.is_some() {
                "autoriser le navigateur".to_string()
            } else if acc_id == PRIMARY_ACCOUNT_ID {
                "déverrouiller votre coffre".to_string()
            } else {
                let (acc_name, _) = account_meta(state, &acc_id);
                format!("déverrouiller le compte {acc_name}")
            };
            let rect = touch_embedded::EmbeddedTouchRect {
                x,
                y,
                width,
                height,
            };
            let started = touch_embedded::start(
                Arc::clone(host),
                Arc::clone(state),
                acc_id,
                resolved_path,
                reason,
                rect,
                browser_request_id,
            )?;
            Ok(json!({ "started": started }))
        }
        Command::UpdateEmbeddedTouchIdRect {
            x,
            y,
            width,
            height,
        } => {
            touch_embedded::update_rect(
                host,
                touch_embedded::EmbeddedTouchRect {
                    x,
                    y,
                    width,
                    height,
                },
            );
            Ok(json!({ "ok": true }))
        }
        Command::CancelEmbeddedTouchId => {
            touch_embedded::cancel(host);
            Ok(json!({ "ok": true }))
        }
        Command::SecurityAudit { account_id } => {
            let target_ids = target_unlocked_account_ids(state, account_id.as_deref());
            if target_ids.is_empty() {
                return Err("coffre verrouillé".into());
            }

            let mut all_items: Vec<Item> = Vec::new();
            let mut dismissed_keys: HashSet<String> = HashSet::new();
            let mut account_checks: Vec<(String, String, bool, bool)> = Vec::new();

            for acc_id in &target_ids {
                let (acc_name, _) = account_meta(state, acc_id);
                let (items, dismissed, has_totp, has_recovery) =
                    with_account_store(state, acc_id, |store| {
                        let items = ui(store.list_all_items())?;
                        let dismissed = store.list_dismissed_alerts().unwrap_or_default();
                        let has_totp = store.has_account_totp().ok().flatten().is_some();
                        let has_recovery = store.has_recovery_code().ok().flatten().is_some();
                        Ok((items, dismissed, has_totp, has_recovery))
                    })?;
                all_items.extend(items);
                dismissed_keys.extend(dismissed);
                account_checks.push((acc_id.clone(), acc_name, has_totp, has_recovery));
            }

            let breached = state
                .breached_counts
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            let overlay = state
                .tfa_overlay
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();

            let mut report = audit_items(&all_items, &breached, overlay.as_ref(), &dismissed_keys);

            // Account-level security notices (2FA guard + Emergency Kit)
            for (acc_id, acc_name, has_totp, has_recovery) in account_checks {
                if !has_totp {
                    let key = SecurityAlertKind::AccountNoTotp.alert_key(&acc_id);
                    if dismissed_keys.contains(&key) {
                        report.dismissed_count += 1;
                    } else {
                        report.alerts.push(SecurityAlert {
                            key,
                            kind: SecurityAlertKind::AccountNoTotp,
                            severity: AlertSeverity::Notice,
                            item_id: None,
                            vault_id: None,
                            account_id: Some(acc_id.clone()),
                            title: format!("Compte « {acc_name} »"),
                            detail: "Activez la 2FA du compte dans Réglages > Mon compte pour protéger les actions critiques.".into(),
                            action_url: None,
                            count: None,
                        });
                    }
                }
                if !has_recovery {
                    let key = SecurityAlertKind::AccountNoRecoveryKit.alert_key(&acc_id);
                    if dismissed_keys.contains(&key) {
                        report.dismissed_count += 1;
                    } else {
                        report.alerts.push(SecurityAlert {
                            key,
                            kind: SecurityAlertKind::AccountNoRecoveryKit,
                            severity: AlertSeverity::Notice,
                            item_id: None,
                            vault_id: None,
                            account_id: Some(acc_id),
                            title: format!("Compte « {acc_name} »"),
                            detail: "Générez votre Kit d'urgence PDF dans Réglages > Mon compte pour éviter toute perte d'accès.".into(),
                            action_url: None,
                            count: None,
                        });
                    }
                }
            }

            report.alerts.sort_by(|a, b| {
                b.severity
                    .cmp(&a.severity)
                    .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
            });
            report.counts = compute_alert_counts(&report.alerts);

            let hibp_last_checked_epoch = *state
                .hibp_last_checked_epoch
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let (hibp_enabled, tfa_auto_refresh, tfa_last_refresh_epoch) = {
                let s = state.settings.lock().unwrap_or_else(|e| e.into_inner());
                (
                    s.hibp_breach_check_enabled,
                    s.tfa_directory_auto_refresh,
                    s.tfa_directory_last_refresh_epoch,
                )
            };
            let tfa_domain_count = overlay
                .as_ref()
                .map(|m| m.len())
                .unwrap_or_else(bundled_domain_count);

            Ok(json!({
                "report": report,
                "hibp_enabled": hibp_enabled,
                "hibp_last_checked_epoch": hibp_last_checked_epoch,
                "tfa_auto_refresh": tfa_auto_refresh,
                "tfa_last_refresh_epoch": tfa_last_refresh_epoch,
                "tfa_domain_count": tfa_domain_count,
                "tfa_attribution": TFA_DIRECTORY_ATTRIBUTION,
            }))
        }
        Command::DismissSecurityAlert {
            account_id,
            alert_key,
        } => {
            let target_ids = target_unlocked_account_ids(state, account_id.as_deref());
            if target_ids.is_empty() {
                return Err("coffre verrouillé".into());
            }
            for acc_id in &target_ids {
                with_account_store(state, acc_id, |store| {
                    ui(store.dismiss_alert(&alert_key))
                })?;
            }
            Ok(json!({ "ok": true }))
        }
        Command::RestoreSecurityAlert {
            account_id,
            alert_key,
        } => {
            let target_ids = target_unlocked_account_ids(state, account_id.as_deref());
            if target_ids.is_empty() {
                return Err("coffre verrouillé".into());
            }
            for acc_id in &target_ids {
                with_account_store(state, acc_id, |store| {
                    ui(store.restore_alert(&alert_key))
                })?;
            }
            Ok(json!({ "ok": true }))
        }
        Command::RestoreAllSecurityAlerts { account_id } => {
            let target_ids = target_unlocked_account_ids(state, account_id.as_deref());
            for acc_id in &target_ids {
                let _ = with_account_store(state, acc_id, |store| {
                    ui(store.restore_all_alerts())?;
                    Ok(())
                });
            }
            Ok(json!({ "ok": true }))
        }
        Command::ListItemActivity { account_id, item_id } => {
            let events = with_account_store(state, &account_id, |store| ui(store.item_activity(item_id)))?;
            let rows = events.into_iter().map(|event| {
                let mut row = json!(event);
                row["account_id"] = json!(account_id);
                row
            }).collect::<Vec<_>>();
            Ok(json!({ "events": rows }))
        }
        Command::ListActivityLog { account_id, limit } => {
            let target_ids = target_unlocked_account_ids(state, account_id.as_deref());
            if target_ids.is_empty() {
                return Err("coffre verrouillé".into());
            }
            let cap = limit.unwrap_or(100).clamp(1, 500);
            let mut combined: Vec<(u64, Value)> = Vec::new();
            for acc_id in &target_ids {
                let (acc_name, acc_color) = account_meta(state, acc_id);
                let events = with_account_store(state, acc_id, |store| {
                    ui(store.list_activity(cap))
                })?;
                for ev in events {
                    combined.push((
                        ev.created_at,
                        json!({
                            "id": ev.id,
                            "created_at": ev.created_at,
                            "kind": ev.kind,
                            "title": ev.title,
                            "detail": ev.detail,
                            "item_id": ev.item_id,
                            "vault_id": ev.vault_id,
                            "account_id": acc_id,
                            "account_name": acc_name,
                            "account_color": acc_color,
                        }),
                    ));
                }
            }
            combined.sort_by_key(|a| std::cmp::Reverse(a.0));
            combined.truncate(cap);
            let list: Vec<Value> = combined.into_iter().map(|(_, v)| v).collect();
            Ok(json!({ "events": list }))
        }
        Command::ClearActivityLog { account_id } => {
            let target_ids = target_unlocked_account_ids(state, account_id.as_deref());
            for acc_id in &target_ids {
                let _ = with_account_store(state, acc_id, |store| {
                    ui(store.clear_activity())?;
                    Ok(())
                });
            }
            Ok(json!({ "ok": true }))
        }
        Command::CheckBreachedPasswords { account_id } => {
            let target_ids = target_unlocked_account_ids(state, account_id.as_deref());
            if target_ids.is_empty() {
                return Err("coffre verrouillé".into());
            }
            let mut candidates: Vec<(Uuid, String)> = Vec::new();
            let mut checked_item_ids: HashSet<Uuid> = HashSet::new();
            for acc_id in &target_ids {
                let items = with_account_store(state, acc_id, |store| ui(store.list_all_items()))?;
                for item in items {
                    if item.archived || item.deleted || item.password.is_empty() {
                        continue;
                    }
                    checked_item_ids.insert(item.id);
                    candidates.push((item.id, item.password.to_string()));
                }
            }
            let checked_total = candidates.len();
            let hits = watchtower::check_passwords_hibp(candidates).await?;
            let breached_total = hits.len();
            {
                let mut cache = state
                    .breached_counts
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                for id in &checked_item_ids {
                    cache.remove(id);
                }
                for (id, count) in hits {
                    cache.insert(id, count);
                }
            }
            let now = now_epoch_secs();
            *state
                .hibp_last_checked_epoch
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = now;
            let summary = if breached_total == 0 {
                format!("{checked_total} mot(s) de passe vérifiés : aucune fuite trouvée")
            } else {
                format!(
                    "{breached_total} mot(s) de passe compromis détecté(s) sur {checked_total} vérifiés"
                )
            };
            if let Some(first_acc) = target_ids.first() {
                let _ = with_account_store(state, first_acc, |store| {
                    let _ = store.record_activity(
                        "breach_check",
                        "Vérification des fuites (HIBP)",
                        &summary,
                        None,
                        None,
                    );
                    Ok(())
                });
            }
            Ok(json!({
                "ok": true,
                "checked": checked_total,
                "breached": breached_total,
                "checked_at": now,
            }))
        }
        Command::RefreshTfaDirectory => {
            let map = watchtower::refresh_tfa_directory_overlay().await?;
            let count = map.len();
            let now = now_epoch_secs();
            *state.tfa_overlay.lock().unwrap_or_else(|e| e.into_inner()) = Some(map);
            {
                let mut current = state.settings.lock().unwrap_or_else(|e| e.into_inner());
                current.tfa_directory_last_refresh_epoch = now;
                if state.persist_settings {
                    let _ = current.save();
                }
            }
            if let Some(first_acc) = ordered_unlocked_account_ids(state).first() {
                let detail = format!("{count} domaines TOTP chargés depuis 2FA Directory");
                let _ = with_account_store(state, first_acc, |store| {
                    let _ = store.record_activity(
                        "tfa_refresh",
                        "Annuaire 2FA actualisé",
                        &detail,
                        None,
                        None,
                    );
                    Ok(())
                });
            }
            Ok(json!({
                "ok": true,
                "domain_count": count,
                "refreshed_at": now,
            }))
        }
        Command::Lock {} => {
            touch_embedded::cancel(host);
            // All accounts lock together, as they unlock together.
            lock_account(state, None).await;
            Ok(status(state))
        }
        Command::ListVaults => {
            let ids = screen_account_ids(state);
            if ids.is_empty() {
                return Err("coffre verrouillé".into());
            }
            let mut all = Vec::new();
            for acc_id in ids {
                let (acc_name, acc_color) = account_meta(state, &acc_id);
                let vaults = with_account_store(state, &acc_id, |store| {
                    vaults_json_for(store, &acc_id, &acc_name, &acc_color)
                })?;
                all.extend(vaults);
            }
            Ok(json!(all))
        }
        Command::CreateVault {
            account_id,
            name,
            kind,
        } => {
            let acc_id = resolve_account_id(state, account_id.as_deref());
            let kind = VaultKind::parse(&kind).ok_or("type de coffre inconnu")?;
            let id = create_account_vault(state, &acc_id, &name, kind, None)?;
            Ok(json!({ "id": id, "account_id": acc_id }))
        }
        Command::SetVaultAgentAccess { vault_id, expected, agents } => {
            let rule = vault_core::AgentAccess::parse(&agents).ok_or("Invalid agent access")?;
            patch_vault_access(state, &vault_id, |access| {
                if access.agents.as_str() != expected {
                    return Err("Agent permissions changed. Review before saving again.".into());
                }
                access.agents = rule;
                Ok(())
            })
        }
        Command::SetVaultAppAccess { vault_id, app, enabled } => {
            patch_vault_access(state, &vault_id, |access| {
                match app.as_str() {
                    "desktop" => access.desktop = enabled,
                    "mobile" => access.mobile = enabled,
                    "browser" => access.browser = enabled,
                    "cli" => access.cli = enabled,
                    _ => return Err("Invalid app".into()),
                }
                Ok(())
            })
        }
        Command::SetVaultAccess {
            vault_id,
            desktop,
            mobile,
            browser,
            cli,
            agents,
        } => {
            let vid = parse_uuid(&vault_id)?;
            let agents = vault_core::AgentAccess::parse(&agents).ok_or("accès des agents IA inconnu")?;
            let access = vault_core::VaultAccess {
                desktop,
                mobile,
                browser,
                cli,
                agents,
            };
            with_vault_store_mut(state, vid, |store| {
                ui(store.set_vault_access(vid, access))?;
                Ok(json!({ "id": vid, "access": access_json(&access) }))
            })
        }
        Command::SetVaultDetails {
            vault_id,
            name,
            icon,
            description,
        } => {
            let vid = parse_uuid(&vault_id)?;
            with_vault_store_mut(state, vid, |store| {
                let record = ui(store.set_vault_details(vid, &name, &icon, &description))?;
                Ok(json!({
                    "id": vid,
                    "name": record.name,
                    "icon": record.icon,
                    "description": record.description,
                }))
            })
        }
        Command::DeleteVault { vault_id } => {
            let vid = parse_uuid(&vault_id)?;
            let res = with_vault_store_mut(state, vid, |store| {
                ui(store.delete_vault(vid))?;
                Ok(json!({ "ok": true }))
            })?;
            let mut settings = state.settings.lock().unwrap_or_else(|err| err.into_inner());
            let mut changed = false;
            for col in &mut settings.collections {
                let before = col.vault_ids.len();
                col.vault_ids.retain(|v| v != &vault_id);
                if col.vault_ids.len() != before {
                    changed = true;
                }
            }
            if settings.default_save_vault == vault_id {
                settings.default_save_vault = "suggest".into();
                changed = true;
            }
            if changed {
                let _ = settings.save();
            }
            Ok(res)
        }
        Command::ListItems { vault_id } => {
            let vid = parse_uuid(&vault_id)?;
            let (acc_id, items, created) = with_vault_store(state, vid, |acc_id, store| {
                let list = ui(store.list_items(vid))?;
                let created = store.item_created_timestamps().unwrap_or_default();
                Ok((acc_id.to_string(), list, created))
            })?;
            let (acc_name, acc_color) = account_meta(state, &acc_id);
            Ok(json!(items_public_for_with_dates(
                &items,
                &acc_id,
                &acc_name,
                &acc_color,
                Some(&created)
            )))
        }
        Command::ListAllItems => {
            let ids = screen_account_ids(state);
            if ids.is_empty() {
                return Err("coffre verrouillé".into());
            }
            let mut all = Vec::new();
            for acc_id in ids {
                let (acc_name, acc_color) = account_meta(state, &acc_id);
                let list = with_account_store(state, &acc_id, |store| {
                    let items = ui(store.list_all_items())?;
                    let created = store.item_created_timestamps().unwrap_or_default();
                    Ok(items_public_for_with_dates(
                        &items,
                        &acc_id,
                        &acc_name,
                        &acc_color,
                        Some(&created),
                    ))
                })?;
                all.extend(list);
            }
            Ok(json!(all))
        }
        Command::ListArchivedItems => {
            let ids = screen_account_ids(state);
            if ids.is_empty() {
                return Err("coffre verrouillé".into());
            }
            let mut all = Vec::new();
            for acc_id in ids {
                let (acc_name, acc_color) = account_meta(state, &acc_id);
                let list = with_account_store(state, &acc_id, |store| {
                    let items = ui(store.list_archived_items())?;
                    let created = store.item_created_timestamps().unwrap_or_default();
                    Ok(items_public_for_with_dates(
                        &items,
                        &acc_id,
                        &acc_name,
                        &acc_color,
                        Some(&created),
                    ))
                })?;
                all.extend(list);
            }
            Ok(json!(all))
        }
        Command::ListDeletedItems => {
            let ids = screen_account_ids(state);
            if ids.is_empty() {
                return Err("coffre verrouillé".into());
            }
            let mut all = Vec::new();
            for acc_id in ids {
                let (acc_name, acc_color) = account_meta(state, &acc_id);
                let list = with_account_store(state, &acc_id, |store| {
                    let items = ui(store.list_deleted_items())?;
                    let created = store.item_created_timestamps().unwrap_or_default();
                    Ok(items_public_for_with_dates(
                        &items,
                        &acc_id,
                        &acc_name,
                        &acc_color,
                        Some(&created),
                    ))
                })?;
                all.extend(list);
            }
            Ok(json!(all))
        }
        Command::GetItem { item_id } => {
            let id = parse_uuid(&item_id)?;
            let (acc_id, item, autofill_only) = with_item_store(state, id, |acc_id, store| {
                let found = ui(store.get_item_any(id))?;
                let can_reveal = store
                    .vault_role(found.vault_id)
                    .map(|role| role.can_reveal_secret())
                    .unwrap_or(false);
                Ok((acc_id.to_string(), found, !can_reveal))
            })?;
            let (acc_name, acc_color) = account_meta(state, &acc_id);
            if autofill_only {
                item_redacted_for(&item, &acc_id, &acc_name, &acc_color)
            } else {
                item_secret_for(&item, &acc_id, &acc_name, &acc_color)
            }
        }
        Command::PutItem { vault_id, item } => {
            let vid = parse_uuid(&vault_id)?;
            let (acc_id, saved) = with_vault_store_mut_tagged(state, vid, |acc_id, store| {
                let saved = ui(store.put_item(vid, item))?;
                Ok((acc_id.to_string(), saved))
            })?;
            let (acc_name, acc_color) = account_meta(state, &acc_id);
            item_secret_for(&saved, &acc_id, &acc_name, &acc_color)
        }
        Command::CopyItemToVaults {
            item_id,
            target_vault_ids,
        } => {
            if target_vault_ids.is_empty() {
                return Err("sélectionnez au moins un coffre de destination".into());
            }
            let source_id = parse_uuid(&item_id)?;
            let (_, source_item) = with_item_store(state, source_id, |acc_id, store| {
                let found = ui(store.get_item_any(source_id))?;
                let role = ui(store.vault_role(found.vault_id))?;
                if !role.can_reveal_secret() {
                    return Err(
                        "impossible de copier un élément issu d'un coffre en mode Remplissage seul"
                            .into(),
                    );
                }
                Ok((acc_id.to_string(), found))
            })?;
            let mut seen = HashSet::new();
            let mut wanted = Vec::new();
            for raw_vid in target_vault_ids {
                let vid = parse_uuid(&raw_vid)?;
                if seen.insert(vid) && vid != source_item.vault_id {
                    wanted.push(vid);
                }
            }
            // Vaults of the entry's own account get a linked copy, kept in step with the entry;
            // a vault of another account can only receive an independent copy.
            let (source_acc, linked, elsewhere) =
                with_item_store_mut_tagged(state, source_id, |acc_id, store| {
                    let (same, other): (Vec<Uuid>, Vec<Uuid>) = wanted
                        .iter()
                        .copied()
                        .partition(|vid| store.vault_role(*vid).is_ok());
                    let created = ui(store.link_item_to_vaults(source_id, &same))?;
                    Ok((acc_id.to_string(), created, other))
                })?;
            let mut copied: Vec<Value> = linked
                .iter()
                .map(|saved| {
                    json!({
                        "id": saved.id,
                        "vault_id": saved.vault_id,
                        "account_id": source_acc,
                        "linked": true,
                    })
                })
                .collect();
            for vid in elsewhere {
                let draft = ItemDraft {
                    id: None,
                    kind: source_item.kind,
                    title: source_item.title.clone(),
                    urls: source_item.urls.clone(),
                    username: source_item.username.clone(),
                    password: source_item.password.clone(),
                    totp_uri: source_item.totp_uri.clone(),
                    notes: source_item.notes.clone(),
                    custom_fields: source_item.custom_fields.clone(),
                    tags: source_item.tags.clone(),
                    favorite: source_item.favorite,
                    attachments: source_item.attachments.clone(),
                    passkeys: source_item.passkeys.clone(),
                };
                let (acc_id, saved) = with_vault_store_mut_tagged(state, vid, |acc_id, store| {
                    let saved = ui(store.put_item(vid, draft))?;
                    Ok((acc_id.to_string(), saved))
                })?;
                copied.push(json!({
                    "id": saved.id,
                    "vault_id": saved.vault_id,
                    "account_id": acc_id,
                }));
            }
            Ok(json!({
                "copied": copied.len(),
                "items": copied,
            }))
        }
        Command::LinkedCopies { item_id } => {
            let id = parse_uuid(&item_id)?;
            with_item_store(state, id, |_, store| {
                let item = ui(store.get_item_any(id))?;
                let names: HashMap<Uuid, String> = ui(store.list_vaults())?
                    .into_iter()
                    .map(|vault| (vault.id, vault.name))
                    .collect();
                let copies: Vec<Value> = ui(store.linked_copies(id))?
                    .iter()
                    .map(|copy| {
                        json!({
                            "id": copy.id,
                            "vault_id": copy.vault_id,
                            "vault_name": names.get(&copy.vault_id).cloned().unwrap_or_default(),
                            "same": copy.same_linked_content(&item),
                            "archived": copy.archived,
                        })
                    })
                    .collect();
                Ok(json!({ "linked": item.link_id.is_some(), "copies": copies }))
            })
        }
        Command::SetAgentOpenVault { vault_id, open } => {
            agent_open::set_open(state, parse_uuid(&vault_id)?, open)
        }
        Command::UseLinkedVersion { item_id } => {
            let id = parse_uuid(&item_id)?;
            let updated = with_item_store_mut(state, id, |store| ui(store.use_linked_version(id)))?;
            Ok(json!({ "updated": updated }))
        }
        Command::UnlinkItem { item_id } => {
            let id = parse_uuid(&item_id)?;
            with_item_store_mut(state, id, |store| {
                ui(store.unlink_item(id))?;
                Ok(json!({ "ok": true }))
            })
        }
        Command::ToggleFavorite { item_id, favorite } => {
            let id = parse_uuid(&item_id)?;
            let (acc_id, saved) = with_item_store_mut_tagged(state, id, |acc_id, store| {
                let saved = ui(store.set_favorite(id, favorite))?;
                Ok((acc_id.to_string(), saved))
            })?;
            let (acc_name, acc_color) = account_meta(state, &acc_id);
            item_secret_for(&saved, &acc_id, &acc_name, &acc_color)
        }
        Command::ArchiveItem { item_id, archived } => {
            let id = parse_uuid(&item_id)?;
            let (acc_id, saved) = with_item_store_mut_tagged(state, id, |acc_id, store| {
                let saved = ui(store.archive_item(id, archived))?;
                Ok((acc_id.to_string(), saved))
            })?;
            let (acc_name, acc_color) = account_meta(state, &acc_id);
            item_secret_for(&saved, &acc_id, &acc_name, &acc_color)
        }
        Command::DeleteItem { item_id } => {
            let id = parse_uuid(&item_id)?;
            with_item_store_mut(state, id, |store| {
                ui(store.delete_item(id))?;
                Ok(json!({ "ok": true }))
            })
        }
        Command::RestoreItem { item_id } => {
            let id = parse_uuid(&item_id)?;
            let (acc_id, saved) = with_item_store_mut_tagged(state, id, |acc_id, store| {
                let saved = ui(store.restore_item(id))?;
                Ok((acc_id.to_string(), saved))
            })?;
            let (acc_name, acc_color) = account_meta(state, &acc_id);
            item_secret_for(&saved, &acc_id, &acc_name, &acc_color)
        }
        Command::PurgeItem { item_id } => {
            let id = parse_uuid(&item_id)?;
            with_item_store_mut(state, id, |store| {
                ui(store.purge_item(id))?;
                Ok(json!({ "ok": true }))
            })
        }
        Command::EmptyTrash { account_id } => {
            let targets = match account_id.as_deref().filter(|s| !s.is_empty()) {
                Some(id) => vec![id.to_string()],
                None => screen_account_ids(state),
            };
            if targets.is_empty() {
                return Err("coffre verrouillé".into());
            }
            let mut total = 0u64;
            for acc_id in targets {
                let n = with_account_store_mut(state, &acc_id, |store| ui(store.empty_trash()))?;
                total += n;
            }
            Ok(json!({ "purged": total }))
        }
        Command::WifiQr {
            ssid,
            password,
            security,
        } => {
            let payload = wifi_qr_payload(&ssid, &password, &security);
            Ok(json!({ "svg": qr_svg(&payload)? }))
        }
        Command::QrSvg { payload } => {
            let trimmed = payload.trim();
            if trimmed.is_empty() {
                return Err("contenu QR vide".into());
            }
            Ok(json!({ "svg": qr_svg(trimmed)? }))
        }
        Command::SetLargeTypeActive { active } => {
            let keep_awake_enabled = state
                .settings
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .keep_awake_large_type;
            state
                .keep_awake
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .set_active(active && keep_awake_enabled);
            Ok(json!({ "ok": true }))
        }
        Command::Search { query } => {
            let ids = screen_account_ids(state);
            if ids.is_empty() {
                return Err("coffre verrouillé".into());
            }
            let mut all = Vec::new();
            for acc_id in ids {
                let (acc_name, acc_color) = account_meta(state, &acc_id);
                let hits = with_account_store(state, &acc_id, |store| {
                    search_items_filtered_for(store, &query, None, &acc_id, &acc_name, &acc_color)
                })?;
                all.extend(hits);
            }
            Ok(json!(all))
        }
        Command::Totp { item_id } => {
            let id = parse_uuid(&item_id)?;
            with_item_store(state, id, |_, store| {
                let item = ui(store.get_item(id))?;
                let uri = item
                    .totp_uri
                    .as_deref()
                    .ok_or("cette entrée n'a pas de code 2FA")?;
                let code = ui(totp_now(uri))?;
                Ok(json!({
                    "code": code.code,
                    "seconds_remaining": code.seconds_remaining,
                    "period": code.period
                }))
            })
        }
        Command::Generate {
            length,
            digits,
            symbols,
        } => {
            let options = PasswordOptions {
                length,
                digits,
                symbols,
                ..PasswordOptions::default()
            };
            let password = ui(generate_password(options))?;
            Ok(json!({ "password": password }))
        }
        #[cfg(feature = "gpui-unlock")]
        Command::AuthenticatorImport { payload, apply } => {
            let payload = Zeroizing::new(payload);
            let id = resolve_account_id(state, None);
            if apply {
                with_account_store_mut(state, &id, |store| {
                    let (preview, personal, decisions) = authenticator_preview(store, &payload)?;
                    let done = ui(store.apply_google_auth_import(decisions, personal))?;
                    Ok(json!({"created": done.created, "skipped": preview["total"].as_u64().unwrap_or_default().saturating_sub(done.created as u64)}))
                })
            } else {
                with_account_store(state, &id, |store| Ok(authenticator_preview(store, &payload)?.0))
            }
        }
        Command::ImportCsv { vault_id, csv } => {
            let vid = parse_uuid(&vault_id)?;
            with_vault_store_mut(state, vid, |store| {
                #[cfg(feature = "gpui-unlock")]
                check_import_destination(store, vid)?;
                let rep = ui(store.import_csv_smart(vid, &csv))?;
                Ok(json!({
                    "count": rep.imported + rep.items_updated,
                    "source_id": rep.source_id,
                    "source_label": rep.source_label,
                    "imported": rep.imported,
                    "items_updated": rep.items_updated,
                    "items_skipped": rep.items_skipped,
                    "with_totp": rep.with_totp,
                    "source_deleted": false,
                    "delete_error": null,
                }))
            })
        }
        Command::PreviewCsv { path, csv } => {
            if state
                .sessions
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .is_empty()
            {
                return Err("coffre verrouillé".into());
            }
            let preview = if let Some(path_str) = path.filter(|s| !s.trim().is_empty()) {
                let file_path = PathBuf::from(path_str);
                tokio::task::spawn_blocking(move || preview_csv_file(&file_path))
                    .await
                    .map_err(|err| err.to_string())?
            } else if let Some(csv_text) = csv.filter(|s| !s.trim().is_empty()) {
                tokio::task::spawn_blocking(move || preview_csv_text(&csv_text))
                    .await
                    .map_err(|err| err.to_string())?
            } else {
                return Err("aucun fichier ou texte CSV fourni".into());
            };
            let preview = ui(preview)?;
            Ok(json!(preview))
        }
        Command::ScanDownloadsImports { since_ms } => {
            if state
                .sessions
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .is_empty()
            {
                return Err("coffre verrouillé".into());
            }
            let downloads_dir = resolve_downloads_dir(host.as_ref());
            let result = tokio::task::spawn_blocking(move || {
                scan_downloads_for_imports(downloads_dir.as_deref(), since_ms)
            })
            .await
            .map_err(|err| err.to_string())?;
            Ok(result)
        }
        Command::OpenBrowserExport { source } => {
            let reply = open_browser_export_target(&source);
            Ok(reply)
        }
        Command::PickImportFile => {
            if state
                .sessions
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .is_empty()
            {
                return Err("coffre verrouillé".into());
            }
            let (tx, rx) = tokio::sync::oneshot::channel();
            host.pick_file(
                FileDialog::titled("Choisir un export de mots de passe").filter(
                    "Exports de mots de passe (.csv, .1pux, .cxf, .json, .zip)",
                    &["csv", "1pux", "cxf", "json", "zip"],
                ),
                Box::new(move |picked| {
                    let path = picked.map(|path| path.display().to_string());
                    let _ = tx.send(path);
                }),
            );
            let selected = rx.await.ok().flatten();
            Ok(json!({ "path": selected }))
        }
        Command::Preview1Pux { path } => {
            if state
                .sessions
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .is_empty()
            {
                return Err("coffre verrouillé".into());
            }
            let file_path = PathBuf::from(&path);
            let preview = tokio::task::spawn_blocking(move || preview_1password_1pux_file(&file_path))
                .await
                .map_err(|err| err.to_string())?;
            let preview = ui(preview)?;
            #[cfg(feature = "gpui-unlock")]
            {
                let id = resolve_account_id(state, None);
                let mut value = json!(preview);
                value["multi_allowed"] = json!(with_account_store(state, &id, multi_import_allowed)?);
                Ok(value)
            }
            #[cfg(not(feature = "gpui-unlock"))]
            Ok(json!(preview))
        }
        Command::Import1Pux {
            account_id,
            path,
            mode,
            vault_id,
            delete_source,
        } => {
            let import_mode = match mode.as_str() {
                "preserve" => OnePuxImportMode::PreserveVaults,
                "attach_only" => OnePuxImportMode::AttachOnly,
                "single" => {
                    let target = vault_id
                        .as_deref()
                        .ok_or("coffre cible manquant pour l'import unique")?;
                    OnePuxImportMode::SingleVault(parse_uuid(target)?)
                }
                _ => return Err("mode d'import inconnu".into()),
            };
            let file_path = PathBuf::from(&path);
            let mut imported_account_name: Option<String> = None;
            let imported_account_id = resolve_account_id(state, account_id.as_deref());
            let mut report = match (&import_mode, vault_id.as_deref()) {
                (OnePuxImportMode::SingleVault(vid), _) => {
                    let vid = *vid;
                    with_vault_store_mut(state, vid, |store| {
                        #[cfg(feature = "gpui-unlock")]
                        check_import_destination(store, vid)?;
                        let rep = ui(store.import_1password_1pux_file(&file_path, import_mode))?;
                        imported_account_name = Some(rep.account_name.clone());
                        Ok(json!(rep))
                    })?
                }
                _ => {
                    let acc_id = imported_account_id.clone();
                    with_account_store_mut(state, &acc_id, |store| {
                        #[cfg(feature = "gpui-unlock")]
                        if !multi_import_allowed(store)? {
                            return Err("Choisissez un seul coffre accessible en écriture.".into());
                        }
                        let rep = ui(store.import_1password_1pux_file(&file_path, import_mode))?;
                        imported_account_name = Some(rep.account_name.clone());
                        Ok(json!(rep))
                    })?
                }
            };
            if let Some(raw_name) = imported_account_name {
                let candidate = raw_name.trim();
                if !candidate.is_empty()
                    && !candidate.contains(',')
                    && let Ok(mut guard) = state.settings.lock()
                {
                    let mut changed = false;
                    if imported_account_id == PRIMARY_ACCOUNT_ID {
                        if settings::is_default_profile_name(&guard.profile_name) {
                            guard.profile_name = candidate.to_string();
                            changed = true;
                        }
                    } else if let Some(acc) = guard
                        .accounts
                        .iter_mut()
                        .find(|a| a.id == imported_account_id)
                        && settings::is_default_profile_name(&acc.name)
                    {
                        acc.name = candidate.to_string();
                        changed = true;
                    }
                    if changed {
                        let normalized = guard.clone().normalized();
                        if normalized.save().is_ok() {
                            *guard = normalized;
                        }
                    }
                }
            }
            let mut source_deleted = false;
            let mut delete_error: Option<String> = None;
            if delete_source
                && report["items_ambiguous"].as_u64() == Some(0)
                && report["items_conflicting"].as_u64() == Some(0)
                && report["attachments_skipped"].as_array().is_some_and(Vec::is_empty)
                && file_path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("1pux"))
            {
                match std::fs::remove_file(&file_path) {
                    Ok(()) => source_deleted = true,
                    Err(err) => delete_error = Some(err.to_string()),
                }
            }
            if let Some(obj) = report.as_object_mut() {
                obj.insert("source_deleted".into(), json!(source_deleted));
                obj.insert("delete_error".into(), json!(delete_error));
            }
            Ok(report)
        }
        Command::PickCxfFile => {
            let (tx, rx) = tokio::sync::oneshot::channel();
            host.pick_file(
                FileDialog::titled("Choisir un export Apple / FIDO CXF")
                    .filter("Credential Exchange (.cxf, .json, .zip)", &["cxf", "json", "zip"]),
                Box::new(move |file| {
                    let chosen = file.map(|p| p.display().to_string());
                    let _ = tx.send(chosen);
                }),
            );
            let selected = rx.await.ok().flatten();
            Ok(json!({ "path": selected }))
        }
        Command::PreviewCxf { path } => {
            if state
                .sessions
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .is_empty()
            {
                return Err("coffre verrouillé".into());
            }
            let file_path = PathBuf::from(&path);
            let preview = tokio::task::spawn_blocking(move || preview_cxf_file(&file_path))
                .await
                .map_err(|err| err.to_string())?;
            let preview = ui(preview)?;
            Ok(json!(preview))
        }
        Command::ImportCxf {
            account_id,
            path,
            vault_id,
            delete_source,
        } => {
            let file_path = PathBuf::from(&path);
            let target_vid = vault_id
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(parse_uuid)
                .transpose()?;
            let mut report = if let Some(vid) = target_vid {
                with_vault_store_mut(state, vid, |store| {
                    #[cfg(feature = "gpui-unlock")]
                    check_import_destination(store, vid)?;
                    let rep = ui(store.import_cxf_file(&file_path, Some(vid)))?;
                    Ok(json!(rep))
                })?
            } else {
                let acc_id = resolve_account_id(state, account_id.as_deref());
                with_account_store_mut(state, &acc_id, |store| {
                    let rep = ui(store.import_cxf_file(&file_path, None))?;
                    Ok(json!(rep))
                })?
            };
            let mut source_deleted = false;
            let mut delete_error: Option<String> = None;
            if delete_source
                && report["items_deferred"].as_u64() == Some(0)
                && report["passkeys_deferred"].as_u64() == Some(0)
                && file_path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| {
                        ext.eq_ignore_ascii_case("cxf")
                            || ext.eq_ignore_ascii_case("json")
                            || ext.eq_ignore_ascii_case("zip")
                    })
            {
                match std::fs::remove_file(&file_path) {
                    Ok(()) => source_deleted = true,
                    Err(err) => delete_error = Some(err.to_string()),
                }
            }
            if let Some(obj) = report.as_object_mut() {
                obj.insert("source_deleted".into(), json!(source_deleted));
                obj.insert("delete_error".into(), json!(delete_error));
            }
            Ok(report)
        }
        Command::RemovePasskey {
            item_id,
            credential_id,
        } => {
            let id = parse_uuid(&item_id)?;
            let (acc_id, saved) = with_item_store_mut_tagged(state, id, |acc_id, store| {
                let saved = ui(store.remove_passkey(id, &credential_id))?;
                Ok((acc_id.to_string(), saved))
            })?;
            sync_macos_autofill_from_sessions(state);
            let (acc_name, acc_color) = account_meta(state, &acc_id);
            item_secret_for(&saved, &acc_id, &acc_name, &acc_color)
        }
        Command::MoveTotp {
            from_item_id,
            to_item_id,
            include_recovery_codes,
            overwrite_target,
        } => {
            let from_id = parse_uuid(&from_item_id)?;
            let to_id = parse_uuid(&to_item_id)?;
            let report = with_item_store_mut_tagged(state, from_id, |_acc_id, store| {
                ui(store.move_totp(from_id, to_id, include_recovery_codes, overwrite_target))
            })?;
            sync_macos_autofill_from_sessions(state);
            Ok(json!({
                "moved": true,
                "moved_recovery_codes": report.moved_recovery_codes,
            }))
        }
        Command::OpenMacosAutofillSettings => {
            macos::open_macos_autofill_settings()?;
            Ok(json!({ "opened": true }))
        }
        Command::MacosAutofillState => {
            let enabled = tokio::task::spawn_blocking(macos::macos_autofill_enabled)
                .await
                .map_err(|err| err.to_string())?;
            Ok(json!({
                "available": macos::macos_autofill_available(),
                "enabled": enabled,
            }))
        }
        Command::EnableMacosAutofill => {
            let outcome = tokio::task::spawn_blocking(macos::enable_macos_autofill)
                .await
                .map_err(|err| err.to_string())??;
            if outcome == Some(true) {
                sync_macos_autofill_from_sessions(state);
            }
            Ok(json!({
                "enabled": outcome,
                "opened_settings": outcome.is_none(),
            }))
        }
        Command::SyncMacosAutofill => {
            let count = sync_macos_autofill_from_sessions(state);
            Ok(json!({ "synced": count }))
        }
        Command::PickAttachment { item_id } => {
            let id = parse_uuid(&item_id)?;
            // Check item exists and is writable before opening file picker
            with_item_store(state, id, |_, store| {
                let item = ui(store.get_item(id))?;
                let role = ui(store.vault_role(item.vault_id))?;
                if !role.can_write() {
                    return Err("accès en écriture requis pour joindre un fichier".into());
                }
                Ok(())
            })?;
            let (tx, rx) = tokio::sync::oneshot::channel();
            host.pick_file(
                FileDialog::titled("Joindre un fichier chiffré"),
                Box::new(move |picked| {
                    let _ = tx.send(picked);
                }),
            );
            let Some(file_path) = rx.await.ok().flatten() else {
                return Ok(json!({ "cancelled": true }));
            };
            let meta = std::fs::metadata(&file_path)
                .map_err(|err| format!("lecture impossible : {err}"))?;
            if meta.len() as usize > MAX_ATTACHMENT_BYTES {
                return Err(format!(
                    "fichier trop volumineux (max {} Mo)",
                    MAX_ATTACHMENT_BYTES / (1024 * 1024)
                ));
            }
            let file_name = file_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("fichier")
                .to_string();
            let bytes = std::fs::read(&file_path)
                .map_err(|err| format!("lecture du fichier impossible : {err}"))?;
            let attachment = ui(Attachment::from_bytes(&file_name, None, &bytes))?;
            let (acc_id, saved) = with_item_store_mut_tagged(state, id, |acc_id, store| {
                let saved = ui(store.add_attachment(id, attachment))?;
                Ok((acc_id.to_string(), saved))
            })?;
            let (acc_name, acc_color) = account_meta(state, &acc_id);
            item_secret_for(&saved, &acc_id, &acc_name, &acc_color)
        }
        Command::RemoveAttachment {
            item_id,
            attachment_id,
        } => {
            let id = parse_uuid(&item_id)?;
            let att_id = parse_uuid(&attachment_id)?;
            let (acc_id, saved) = with_item_store_mut_tagged(state, id, |acc_id, store| {
                let saved = ui(store.remove_attachment(id, att_id))?;
                Ok((acc_id.to_string(), saved))
            })?;
            let (acc_name, acc_color) = account_meta(state, &acc_id);
            item_secret_for(&saved, &acc_id, &acc_name, &acc_color)
        }
        Command::SaveAttachment {
            item_id,
            attachment_id,
        } => {
            let id = parse_uuid(&item_id)?;
            let att_id = parse_uuid(&attachment_id)?;
            let (name, bytes) = with_item_store(state, id, |_, store| {
                let item = ui(store.get_item_any(id))?;
                let role = ui(store.vault_role(item.vault_id))?;
                if !role.can_reveal_secret() {
                    return Err("téléchargement refusé en mode Remplissage seul".into());
                }
                let att = item
                    .attachments
                    .iter()
                    .find(|a| a.id == att_id)
                    .ok_or("pièce jointe introuvable")?;
                let raw = ui(att.decode_bytes())?;
                Ok((att.name.clone(), raw))
            })?;
            let (tx, rx) = tokio::sync::oneshot::channel();
            host.save_file(
                FileDialog::titled("Enregistrer la pièce jointe").file_name(&name),
                Box::new(move |picked| {
                    let _ = tx.send(picked);
                }),
            );
            let Some(out_path) = rx.await.ok().flatten() else {
                return Ok(json!({ "cancelled": true }));
            };
            #[cfg(unix)]
            {
                use std::io::Write;
                use std::os::unix::fs::OpenOptionsExt;
                let mut f = std::fs::OpenOptions::new()
                    .create(true)
                    .truncate(true)
                    .write(true)
                    .mode(0o600)
                    .open(&out_path)
                    .map_err(|err| format!("enregistrement impossible : {err}"))?;
                f.write_all(&bytes)
                    .map_err(|err| format!("écriture impossible : {err}"))?;
            }
            #[cfg(not(unix))]
            {
                std::fs::write(&out_path, &bytes)
                    .map_err(|err| format!("enregistrement impossible : {err}"))?;
            }
            Ok(json!({ "path": out_path.display().to_string(), "name": name }))
        }
        Command::PreviewAttachment {
            item_id,
            attachment_id,
        } => {
            let id = parse_uuid(&item_id)?;
            let att_id = parse_uuid(&attachment_id)?;
            with_item_store(state, id, |_, store| {
                let item = ui(store.get_item_any(id))?;
                let role = ui(store.vault_role(item.vault_id))?;
                if !role.can_reveal_secret() {
                    return Err("aperçu refusé en mode Remplissage seul".into());
                }
                let att = item
                    .attachments
                    .iter()
                    .find(|a| a.id == att_id)
                    .ok_or("pièce jointe introuvable")?;
                if att.size > 512 * 1024 {
                    return Err(
                        "aperçu indisponible au-delà de 512 Ko : utilisez Enregistrer".into(),
                    );
                }
                let raw = ui(att.decode_bytes())?;
                match std::str::from_utf8(&raw) {
                    Ok(text) => Ok(json!({
                        "name": att.name,
                        "mime": att.mime,
                        "size": att.size,
                        "text": text,
                    })),
                    Err(_) => Err(
                        "fichier binaire (certificat, archive ou image) : utilisez Enregistrer"
                            .into(),
                    ),
                }
            })
        }
        Command::ImportCsvFile {
            vault_id,
            path,
            delete_source,
        } => {
            let vid = parse_uuid(&vault_id)?;
            let file_path = PathBuf::from(&path);
            let read_path = file_path.clone();
            let csv = tokio::task::spawn_blocking(move || read_csv_or_zip_file(&read_path))
                .await
                .map_err(|err| err.to_string())?;
            let csv = ui(csv)?;
            let mut report = with_vault_store_mut(state, vid, |store| {
                #[cfg(feature = "gpui-unlock")]
                check_import_destination(store, vid)?;
                let rep = ui(store.import_csv_smart(vid, &csv))?;
                Ok(json!({
                    "count": rep.imported + rep.items_updated,
                    "source_id": rep.source_id,
                    "source_label": rep.source_label,
                    "imported": rep.imported,
                    "items_updated": rep.items_updated,
                    "items_skipped": rep.items_skipped,
                    "with_totp": rep.with_totp,
                }))
            })?;
            let mut source_deleted = false;
            let mut delete_error: Option<String> = None;
            if delete_source
                && file_path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| {
                        ext.eq_ignore_ascii_case("csv") || ext.eq_ignore_ascii_case("zip")
                    })
            {
                match std::fs::remove_file(&file_path) {
                    Ok(()) => source_deleted = true,
                    Err(err) => delete_error = Some(err.to_string()),
                }
            }
            if let Some(obj) = report.as_object_mut() {
                obj.insert("source_deleted".into(), json!(source_deleted));
                obj.insert("delete_error".into(), json!(delete_error));
            }
            Ok(report)
        }
        Command::ExportBackup {
            account_id,
            passphrase,
            choose_path,
        } => {
            let acc_id = resolve_account_id(state, account_id.as_deref());
            let bytes = with_account_store(state, &acc_id, |store| {
                if ui(store.list_vaults())?
                    .iter()
                    .any(|vault| !vault.role.can_reveal_secret())
                {
                    return Err(
                        "export refusé : ce compte contient un coffre en mode Remplissage seul"
                            .into(),
                    );
                }
                if passphrase.len() < 8 {
                    return Err(
                        "la phrase secrète de sauvegarde doit faire au moins 8 caractères".into(),
                    );
                }
                ui(store.export_backup(&passphrase))
            })?;
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let default_name = format!("localvault-{acc_id}-{stamp}.lvbk");
            let out = if choose_path {
                let (tx, rx) = tokio::sync::oneshot::channel();
                host.save_file(
                    FileDialog::titled("Enregistrer la sauvegarde chiffrée")
                        .file_name(&default_name)
                        .filter("Sauvegarde chiffrée LocalVault", &["lvbk"]),
                    Box::new(move |picked| {
                        let _ = tx.send(picked);
                    }),
                );
                let Some(picked_path) = rx.await.ok().flatten() else {
                    return Ok(json!({ "cancelled": true }));
                };
                picked_path
            } else {
                let dir = localvault_dir().join("backups");
                std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
                dir.join(default_name)
            };
            write_private_file(&out, &bytes)?;
            let _ = with_account_store(state, &acc_id, |store| {
                let _ = store.record_activity(
                    "export",
                    "Sauvegarde chiffrée exportée",
                    "Export au format .lvbk",
                    None,
                    None,
                );
                Ok(())
            });
            Ok(json!({ "path": out.display().to_string() }))
        }
        Command::ExportCsv {
            account_id,
            vault_id,
        } => {
            let acc_id = resolve_account_id(state, account_id.as_deref());
            let target_vault = match vault_id.as_deref().filter(|s| !s.is_empty()) {
                Some(raw) => Some(parse_uuid(raw)?),
                None => None,
            };
            let (csv_bytes, count) = with_account_store(state, &acc_id, |store| {
                let vaults = ui(store.list_vaults())?;
                if vaults.iter().any(|v| {
                    target_vault.is_none_or(|tv| tv == v.id) && !v.role.can_reveal_secret()
                }) {
                    return Err(
                        "export refusé : un coffre sélectionné est en mode Remplissage seul".into(),
                    );
                }
                let vault_names: HashMap<Uuid, String> =
                    vaults.iter().map(|v| (v.id, v.name.clone())).collect();
                let mut items = match target_vault {
                    Some(vid) => ui(store.list_items(vid))?,
                    None => ui(store.list_all_items())?,
                };
                items.retain(|it| !it.deleted);
                let mut out = String::from("\u{FEFF}title,vault,category,website,username,password,totp,notes,tags\r\n");
                for it in &items {
                    let vname = vault_names.get(&it.vault_id).map(String::as_str).unwrap_or("");
                    let row = [
                        csv_escape(&it.title),
                        csv_escape(vname),
                        csv_escape(it.kind.as_str()),
                        csv_escape(&it.urls.join(" ")),
                        csv_escape(&it.username),
                        csv_escape(it.password.as_str()),
                        csv_escape(it.totp_uri.as_deref().map_or("", String::as_str)),
                        csv_escape(it.notes.as_str()),
                        csv_escape(&it.tags.join(", ")),
                    ];
                    out.push_str(&row.join(","));
                    out.push_str("\r\n");
                }
                Ok((out.into_bytes(), items.len()))
            })?;
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let default_name = format!("localvault-export-{stamp}.csv");
            let (tx, rx) = tokio::sync::oneshot::channel();
            host.save_file(
                FileDialog::titled("Exporter les données en CSV (non chiffré)")
                    .file_name(&default_name)
                    .filter("Fichier CSV", &["csv"]),
                Box::new(move |picked| {
                    let _ = tx.send(picked);
                }),
            );
            let Some(out_path) = rx.await.ok().flatten() else {
                return Ok(json!({ "cancelled": true }));
            };
            write_private_file(&out_path, &csv_bytes)?;
            let detail = format!("Export CSV non chiffré ({count} éléments)");
            let _ = with_account_store(state, &acc_id, |store| {
                let _ = store.record_activity("export", "Export CSV effectué", &detail, None, None);
                Ok(())
            });
            Ok(json!({ "path": out_path.display().to_string(), "count": count }))
        }
        Command::ExportCxf {
            account_id,
            vault_id,
        } => {
            let acc_id = resolve_account_id(state, account_id.as_deref());
            let target_vault = match vault_id.as_deref().filter(|s| !s.is_empty()) {
                Some(raw) => Some(parse_uuid(raw)?),
                None => None,
            };
            let account_label = state.settings.lock().ok().map(|s| {
                if acc_id == PRIMARY_ACCOUNT_ID {
                    s.profile_name.clone()
                } else {
                    s.accounts
                        .iter()
                        .find(|a| a.id == acc_id)
                        .map(|a| a.name.clone())
                        .unwrap_or_else(|| "LocalVault".into())
                }
            });
            let exported = with_account_store(state, &acc_id, |store| {
                store
                    .export_cxf_json(target_vault, account_label.as_deref())
                    .map_err(|err| match err {
                        vault_core::Error::AccessDenied => {
                            "export refusé : un coffre sélectionné est en mode Remplissage seul"
                                .to_string()
                        }
                        other => other.to_string(),
                    })
            })?;
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let default_name = format!("localvault-export-{stamp}.cxf");
            let (tx, rx) = tokio::sync::oneshot::channel();
            host.save_file(
                FileDialog::titled("Exporter en FIDO CXF avec clés d'accès (non chiffré)")
                    .file_name(&default_name)
                    .filter("Credential Exchange Format (FIDO CXF)", &["cxf", "json"]),
                Box::new(move |picked| {
                    let _ = tx.send(picked);
                }),
            );
            let Some(out_path) = rx.await.ok().flatten() else {
                return Ok(json!({ "cancelled": true }));
            };
            write_private_file(&out_path, exported.json.as_bytes())?;
            Ok(json!({
                "path": out_path.display().to_string(),
                "count": exported.items_exported,
                "passkeys_count": exported.passkeys_exported,
            }))
        }
        Command::RevealInFinder { path } => {
            let p = PathBuf::from(&path);
            if !p.exists() {
                return Err("fichier introuvable sur le disque".into());
            }
            open_path_in_os(&p, true)?;
            Ok(json!({ "ok": true }))
        }
        Command::OpenDataFolder => {
            let dir = localvault_dir();
            std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
            open_path_in_os(&dir, false)?;
            Ok(json!({ "ok": true }))
        }
        Command::OpenExternalUrl { url } => {
            let trimmed = url.trim();
            if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
                return Err("seules les adresses http:// ou https:// peuvent être ouvertes".into());
            }
            open_url_in_os(trimmed)?;
            Ok(json!({ "ok": true }))
        }
        Command::ComposeAppInvitation { email, subject, body } => {
            let address = email.trim();
            if !is_plausible_email(address) {
                return Err("Saisissez l'adresse e-mail de la personne à inviter.".into());
            }
            #[cfg(all(target_os = "macos", feature = "gpui-unlock", not(feature = "app-store")))]
            if let Some(result) = macos_mail_compose::courly::compose(address, &subject, &body, None) {
                result.map_err(|_| "Courly n’a pas confirmé l’ouverture du brouillon. Vérifiez la fenêtre et la version de Courly.")?;
                return Ok(json!({ "ok": true }));
            }
            open_url_in_os(&invitation_file::mailto_url(address, &subject, &body))?;
            Ok(json!({ "ok": true }))
        }
        Command::IdentityCard { account_id } => {
            let card = node_for_account(state, account_id.as_deref())?
                .identity_card()
                .map_err(|err| err.to_string())?;
            Ok(json!({ "payload": card, "svg": qr_svg(&card)? }))
        }
        Command::ShareInvite {
            vault_id,
            card,
            label,
            role,
            totp_code,
            current_password,
        } => {
            let vid = parse_uuid(&vault_id)?;
            let role = Role::parse(&role).ok_or("rôle inconnu")?;
            check_account_grant(state, vid, role, false)?;
            confirm_member_change(
                state,
                vid,
                MemberChangeProof {
                    totp_code: totp_code.as_deref(),
                    current_password: current_password.as_deref(),
                    require_totp: true,
                },
                "inviter une personne dans un coffre",
            )
            .await?;
            let node = node_for_vault(state, vid)?;
            let payload = node
                .share_invite(vid, &card, &label, role)
                .map_err(|err| err.to_string())?;
            Ok(json!({ "payload": payload, "svg": qr_svg(&payload).unwrap_or_default() }))
        }
        Command::AcceptShare {
            account_id,
            payload,
        } => {
            let node = node_for_account(state, account_id.as_deref())?;
            node.accept_share(&payload)
                .map_err(|err| err.to_string())?;
            Ok(json!({ "ok": true }))
        }
        Command::ReceiveInvitationFile { path, replace_later } => {
            invitation_file::stage_local(&path, replace_later)?;
            Ok(Value::Null)
        }
        Command::PendingInvitationFile => {
            let Some(text) = invitation_file::pending() else {
                return Ok(Value::Null);
            };
            match vault_sync::parse_invitation(&text) {
                Ok(file) => Ok(json!({
                    "vault_name": file.vault_name,
                    "inviter_label": file.inviter_label,
                    "inviter_device_name": file.inviter_device_name,
                    "signature": file.signature,
                    "screen_account_id": resolve_account_id(state, None),
                    "email": file.email,
                    "role": file.role,
                    "expires_unix": file.expires_unix,
                })),
                Err(err) => {
                    invitation_file::dismiss();
                    Ok(json!({ "error": err.to_string() }))
                }
            }
        }
        Command::DismissInvitationFile => {
            invitation_file::dismiss();
            Ok(json!({ "ok": true }))
        }
        Command::JoinCompanyInvitation { signature, totp_code, current_password } => {
            require_remote_sync(state)?;
            let id = resolve_account_id(state, None);
            let text = invitation_file::pending().ok_or("Aucune invitation à ouvrir.")?;
            let file = vault_sync::parse_invitation(&text).map_err(|err| err.to_string())?;
            if !settings::AccountType::load(&id).is_organization() {
                return Err("Ouvrez cette invitation avec un compte Organisation dédié.".into());
            }
            if file.role != "coowner" || file.signature != signature {
                return Err("L’invitation a changé. Ouvrez-la à nouveau.".into());
            }
            let email = {
                let settings = state.settings.lock().unwrap_or_else(|e| e.into_inner());
                if id == settings::PRIMARY_ACCOUNT_ID { settings.profile_email.clone() }
                else { settings.accounts.iter().find(|a| a.id == id).map(|a| a.email.clone()).unwrap_or_default() }
            };
            if email.trim().is_empty() || !email.trim().eq_ignore_ascii_case(file.email.trim()) {
                return Err("Déverrouillez le compte correspondant à l’adresse invitée.".into());
            }
            check_totp_guard_rate_limit(state, &id)?;
            // Presence here, single-use verification in the same store lock as the signed answer.
            confirm_account_proof(state, &id, MemberChangeProof {
                totp_code: None, current_password: current_password.as_deref(), require_totp: false,
            }, "devenir propriétaire des coffres partagés").await?;
            let node = node_for_account(state, Some(&id))?;
            if invitation_file::pending().as_deref() != Some(text.as_str()) {
                return Err("L’invitation a changé. Ouvrez-la à nouveau.".into());
            }
            if let Err(err) = node.join_company_invitation(&text, totp_code.trim()) {
                record_totp_guard_failure(state, &id);
                return Err(err.to_string());
            }
            clear_totp_guard_failures(state, &id);
            invitation_file::dismiss();
            Ok(json!({ "ok": true }))
        }
        Command::JoinInvitationFile { account_id } => {
            require_remote_sync(state)?;
            let node = node_for_account(state, account_id.as_deref())?;
            let text = invitation_file::pending().ok_or("Aucune invitation à ouvrir.")?;
            #[cfg(feature = "gpui-unlock")]
            {
                let invitation = vault_sync::parse_invitation(&text).map_err(|err| err.to_string())?;
                let id = resolve_account_id(state, account_id.as_deref());
                let (_, email, _) = state.settings.lock().unwrap_or_else(|e| e.into_inner()).account_identity(&id);
                if email.trim().is_empty() || !email.trim().eq_ignore_ascii_case(invitation.email.trim()) {
                    return Err("Déverrouillez le compte correspondant à l’adresse invitée.".into());
                }
            }
            let file = node.join_invitation(&text).map_err(|err| err.to_string())?;
            invitation_file::dismiss();
            Ok(json!({
                "vault_name": file.vault_name,
                "inviter_label": file.inviter_label,
            }))
        }
        Command::JoinedInvitations => {
            let mut list = Vec::new();
            for node in screen_nodes(state) {
                for joined in node.joined_invitations().map_err(|err| err.to_string())? {
                    list.push(json!({
                        "vault_id": joined.vault_id.to_string(),
                        "vault_name": joined.vault_name,
                        "inviter_label": joined.inviter_label,
                        "joined_unix": joined.joined_unix,
                        "code": joined.code,
                    }));
                }
            }
            Ok(json!({ "invitations": list }))
        }
        Command::GiveUpInvitation { vault_id } => {
            let vid = parse_uuid(&vault_id)?;
            for node in screen_nodes(state) {
                node.cancel_joined_invitation(vid)
                    .map_err(|err| err.to_string())?;
            }
            Ok(json!({ "ok": true }))
        }
        Command::PresentPreparedInvitation { contents, draft } => {
            let file = pending_invitation_file(state, &contents)?;
            if let Some((subject, body)) = draft {
                compose_vault_invitation(state, &file, &contents, subject, body)
            } else {
                let path = invitation_file::write_outgoing(&file.vault_name, &file.token, &contents)?;
                open_path_in_os(&path, true)?;
                Ok(json!({ "revealed": true, "file_name": path.file_name().and_then(|name| name.to_str()) }))
            }
        }
        Command::SavePreparedInvitation { contents, title } => {
            let file = pending_invitation_file(state, &contents)?;
            let (tx, rx) = tokio::sync::oneshot::channel();
            host.save_file(
                FileDialog::titled(title)
                    .file_name(invitation_file::file_name_for(&file.vault_name))
                    .filter("LocalVault", &[invitation_file::INVITATION_EXTENSION]),
                Box::new(move |picked| { let _ = tx.send(picked); }),
            );
            let Some(path) = rx.await.map_err(|err| err.to_string())? else {
                return Ok(json!({ "cancelled": true }));
            };
            // The invitation may have expired or been withdrawn while the panel was open.
            pending_invitation_file(state, &contents)?;
            match invitation_file::save_copy(path, &contents) {
                Ok(name) => Ok(json!({ "file_name": name })),
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                    Ok(json!({ "exists": true }))
                }
                Err(err) => Err(err.to_string()),
            }
        }
        Command::CreateEmailInvitation {
            prepare_only,
            vault_id,
            retry_token,
            email,
            role,
            subject,
            body,
            all_vaults,
            totp_code,
            current_password,
        } => {
            require_remote_sync(state)?;
            let vid = parse_uuid(&vault_id)?;
            let role = Role::parse(&role).ok_or("rôle inconnu")?;
            check_account_grant(state, vid, role, all_vaults)?;
            confirm_member_change(
                state,
                vid,
                MemberChangeProof {
                    totp_code: totp_code.as_deref(),
                    current_password: current_password.as_deref(),
                    require_totp: true,
                },
                if all_vaults {
                    "inviter une personne sur vos coffres partagés"
                } else {
                    "inviter une personne dans un coffre"
                },
            )
            .await?;
            let inviter = account_email_for_vault(state, vid)?;
            let node = node_for_vault(state, vid)?;
            let contents = if let Some(token) = retry_token {
                let pending = node.sent_invitations().map_err(|err| err.to_string())?;
                if !pending.iter().any(|row| row.token == token && row.vault_id == vid
                    && row.email.eq_ignore_ascii_case(email.trim()) && row.role == role
                    && row.full_access == all_vaults && row.requested.is_none()) {
                    return Err("Cette invitation a changé ou n’est plus en attente.".into());
                }
                node.reopen_invitation(vid, &token, &inviter)
            } else if all_vaults {
                node.create_shared_invitation(vid, &email, role, &inviter)
            } else {
                node.create_invitation(vid, &email, role, &inviter)
            }
            .map_err(|err| err.to_string())?;
            let file = vault_sync::parse_invitation(&contents).map_err(|err| err.to_string())?;
            if prepare_only {
                // Retain the signed file for manual delivery even if opening the draft fails.
                return Ok(json!({
                    "contents": contents, "token": file.token, "email": file.email, "vault_name": file.vault_name,
                    "role": file.role, "expires_unix": file.expires_unix, "all_vaults": all_vaults,
                    "subject": subject, "body": body, "file_name": invitation_file::file_name_for(&file.vault_name),
                }));
            }
            compose_vault_invitation(state, &file, &contents, subject, body)
        }
        Command::WithdrawFullAccess { vault_id, ed25519 } => {
            let vid = parse_uuid(&vault_id)?;
            let key = vault_core::decode_public_key(&ed25519).map_err(|err| err.to_string())?;
            let node = node_for_vault(state, vid)?;
            let mut store = node.store().lock().unwrap_or_else(|err| err.into_inner());
            ui(store.withdraw_full_access(&key))?;
            Ok(json!({ "ok": true }))
        }
        Command::ListEmailInvitations => {
            let mut list = Vec::new();
            for node in screen_nodes(state) {
                for sent in node.sent_invitations().map_err(|err| err.to_string())? {
                    list.push(json!({
                        "token": sent.token,
                        "vault_id": sent.vault_id.to_string(),
                        "email": sent.email,
                        "role": sent.role.as_str(),
                        "expires_unix": sent.expires_unix,
                        "full_access": sent.full_access,
                        "requested": sent.requested.map(|request| json!({
                            "device_name": request.device_name,
                            "requested_unix": request.requested_unix,
                            "code": request.code,
                        })),
                    }));
                }
            }
            Ok(json!({ "invitations": list }))
        }
        Command::AcceptEmailInvitation {
            vault_id,
            token,
            totp_code,
            current_password,
        } => {
            let vid = parse_uuid(&vault_id)?;
            require_invitation_of_vault(state, vid, &token)?;
            let invitation = node_for_vault(state, vid)?
                .sent_invitations()
                .map_err(|err| err.to_string())?
                .into_iter()
                .find(|invite| invite.token == token && invite.vault_id == vid)
                .ok_or("Invitation introuvable.")?;
            let all_vaults = invitation.full_access;
            check_account_grant(state, vid, invitation.role, all_vaults)?;
            confirm_member_change(
                state,
                vid,
                MemberChangeProof {
                    totp_code: totp_code.as_deref(),
                    current_password: current_password.as_deref(),
                    require_totp: true,
                },
                if all_vaults {
                    "confirmer les accès à vos coffres partagés"
                } else {
                    "laisser entrer une personne dans un coffre"
                },
            )
            .await?;
            let node = node_for_vault(state, vid)?;
            if invitation.role == Role::CoOwner {
                let inviter = account_email_for_vault(state, vid)?;
                node.accept_company_invitation(&token, &inviter)
            } else {
                node.accept_invitation(&token)
            }.map_err(|err| err.to_string())?;
            Ok(json!({ "ok": true }))
        }
        Command::CancelEmailInvitation { vault_id, token } => {
            let vid = parse_uuid(&vault_id)?;
            require_invitation_of_vault(state, vid, &token)?;
            node_for_vault(state, vid)?
                .cancel_invitation(&token)
                .map_err(|err| err.to_string())?;
            Ok(json!({ "ok": true }))
        }
        Command::ListMembers { vault_id } => {
            let vid = parse_uuid(&vault_id)?;
            with_vault_store(state, vid, |_, store| {
                let me = ui(store.identity())?.ed25519;
                let members = ui(store.list_members(vid))?;
                let own: Vec<bool> = members
                    .iter()
                    .map(|member| ui(store.is_own_device(&member.ed25519)))
                    .collect::<Result<_, _>>()?;
                let full_access: Vec<bool> = members
                    .iter()
                    .map(|member| ui(store.has_full_access(&member.ed25519)))
                    .collect::<Result<_, _>>()?;
                Ok(json!({
                    "protected": ui(store.is_protected(vid))?,
                    "can_manage": ui(store.can_manage(vid))?,
                    "members": members
                        .into_iter()
                        .zip(own)
                        .zip(full_access)
                        .map(|((member, own), full_access)| json!({
                            "own": own,
                            "full_access": full_access,
                            "ed25519": encode_public_key(&member.ed25519),
                            "role": member.role.as_str(),
                            "label": member.label,
                            "removed": member.removed,
                            "me": member.ed25519 == me,
                        }))
                        .collect::<Vec<_>>(),
                }))
            })
        }
        Command::RevokeMember {
            vault_id,
            ed25519,
            totp_code,
            current_password,
        } => {
            let vid = parse_uuid(&vault_id)?;
            let key = vault_core::decode_public_key(&ed25519).map_err(|err| err.to_string())?;
            confirm_member_change(
                state,
                vid,
                MemberChangeProof {
                    totp_code: totp_code.as_deref(),
                    current_password: current_password.as_deref(),
                    require_totp: true,
                },
                "retirer une personne d'un coffre",
            )
            .await?;
            let node = node_for_vault(state, vid)?;
            {
                let mut store = node.store().lock().unwrap_or_else(|err| err.into_inner());
                ui(store.revoke(vid, &key))?;
            }
            node.request_sync();
            Ok(json!({ "ok": true }))
        }
        Command::SetMemberRole {
            vault_id,
            ed25519,
            role,
            totp_code,
            current_password,
        } => {
            let vid = parse_uuid(&vault_id)?;
            let key = vault_core::decode_public_key(&ed25519).map_err(|err| err.to_string())?;
            let role = Role::parse(&role).ok_or("rôle inconnu")?;
            check_account_grant(state, vid, role, false)?;
            confirm_member_change(
                state,
                vid,
                MemberChangeProof {
                    totp_code: totp_code.as_deref(),
                    current_password: current_password.as_deref(),
                    require_totp: true,
                },
                "changer le rôle d'une personne dans un coffre",
            )
            .await?;
            let node = node_for_vault(state, vid)?;
            {
                let mut store = node.store().lock().unwrap_or_else(|err| err.into_inner());
                ui(store.set_member_role(vid, &key, role))?;
            }
            node.request_sync();
            Ok(json!({ "ok": true }))
        }
        Command::ListVaultTransfers => {
            let mut transfers = Vec::new();
            for acc_id in screen_account_ids(state) {
                let listed = with_account_store(state, &acc_id, |store| {
                    let me = ui(store.identity())?.ed25519;
                    let mut rows = Vec::new();
                    for transfer in ui(store.list_vault_transfers())? {
                        // A vault handed over is no longer readable here: its names stay unknown.
                        let labels = if ui(store.vault_ids())?.contains(&transfer.vault_id) {
                            ui(store.list_members(transfer.vault_id))?
                        } else {
                            Vec::new()
                        };
                        let label_of = |key: &[u8; 32]| {
                            labels
                                .iter()
                                .find(|member| &member.ed25519 == key)
                                .map(|member| member.label.clone())
                                .unwrap_or_default()
                        };
                        let direction = if transfer.from_ed25519 == me {
                            "outgoing"
                        } else if transfer.to_ed25519 == me {
                            "incoming"
                        } else {
                            "other"
                        };
                        rows.push(json!({
                            "account_id": acc_id,
                            "transfer_id": transfer.transfer_id.to_string(),
                            "vault_id": transfer.vault_id.to_string(),
                            "vault_name": transfer.vault_name,
                            "from_label": label_of(&transfer.from_ed25519),
                            "to_label": label_of(&transfer.to_ed25519),
                            "offered_at": transfer.offered_at,
                            "due_at": transfer.due_at,
                            "state": transfer.state.as_str(),
                            "direction": direction,
                        }));
                    }
                    Ok(rows)
                })?;
                transfers.extend(listed);
            }
            Ok(json!(transfers))
        }
        Command::OfferVaultTransfer {
            vault_id,
            ed25519,
            totp_code,
            current_password,
        } => {
            let vid = parse_uuid(&vault_id)?;
            check_account_grant(state, vid, Role::Owner, false)?;
            let key = vault_core::decode_public_key(&ed25519).map_err(|err| err.to_string())?;
            confirm_member_change(
                state,
                vid,
                MemberChangeProof {
                    totp_code: totp_code.as_deref(),
                    current_password: current_password.as_deref(),
                    require_totp: true,
                },
                "transférer un coffre à une autre personne",
            )
            .await?;
            let node = node_for_vault(state, vid)?;
            let transfer = {
                let mut store = node.store().lock().unwrap_or_else(|err| err.into_inner());
                ui(store.offer_vault_transfer(vid, &key))?
            };
            node.request_sync();
            Ok(json!({
                "transfer_id": transfer.transfer_id.to_string(),
                "due_at": transfer.due_at,
            }))
        }
        Command::AnswerVaultTransfer {
            vault_id,
            transfer_id,
            accept,
            current_password,
        } => {
            let vid = parse_uuid(&vault_id)?;
            let tid = parse_uuid(&transfer_id)?;
            transfer_of_vault(state, vid, tid)?;
            if accept {
                confirm_member_change(
                    state,
                    vid,
                    MemberChangeProof {
                        totp_code: None,
                        current_password: current_password.as_deref(),
                        require_totp: false,
                    },
                    "accepter la responsabilité d'un coffre",
                )
            .await?;
            }
            let node = node_for_vault(state, vid)?;
            {
                let mut store = node.store().lock().unwrap_or_else(|err| err.into_inner());
                ui(store.answer_vault_transfer(tid, accept))?;
            }
            node.request_sync();
            Ok(json!({ "ok": true }))
        }
        Command::CancelVaultTransfer {
            vault_id,
            transfer_id,
        } => {
            let vid = parse_uuid(&vault_id)?;
            let tid = parse_uuid(&transfer_id)?;
            transfer_of_vault(state, vid, tid)?;
            let node = node_for_vault(state, vid)?;
            {
                let mut store = node.store().lock().unwrap_or_else(|err| err.into_inner());
                ui(store.cancel_vault_transfer(tid))?;
            }
            node.request_sync();
            Ok(json!({ "ok": true }))
        }
        Command::PairingQr {
            account_id,
            totp_code,
            current_password,
        } => {
            // The account whose node issues the token: the one asked for, else the active one.
            let acc_id = resolve_account_id(state, account_id.as_deref().map(str::trim));
            let acc_id = acc_id.as_str();
            // The paired device joins as administrator of the account's protected vaults:
            // showing its code takes the same proof as naming an administrator.
            let guarded = with_account_store(state, acc_id, |store| {
                ui(store.administers_protected_vault())
            })?;
            if guarded {
                if totp_code.is_none() && current_password.is_none() {
                    // The account that will be asked for its code, so the screen never guesses it.
                    let has_totp = with_account_store(state, acc_id, |store| {
                        ui(store.has_account_totp())
                    })?
                    .is_some();
                    return Ok(json!({
                        "needs_proof": true,
                        "account_id": acc_id,
                        "has_totp": has_totp,
                    }));
                }
                confirm_account_proof(
                    state,
                    acc_id,
                    MemberChangeProof {
                        totp_code: totp_code.as_deref(),
                        current_password: current_password.as_deref(),
                        require_totp: true,
                    },
                    "afficher le code d'appairage d'un nouvel appareil",
                )
            .await?;
            }
            let (acc_name, acc_email, acc_color) = {
                let s = state.settings.lock().unwrap_or_else(|err| err.into_inner());
                if acc_id == settings::PRIMARY_ACCOUNT_ID {
                    (
                        s.profile_name.clone(),
                        s.profile_email.clone(),
                        s.profile_color.clone(),
                    )
                } else if let Some(acc) = s.accounts.iter().find(|a| a.id == acc_id) {
                    (acc.name.clone(), acc.email.clone(), acc.color.clone())
                } else {
                    (
                        s.profile_name.clone(),
                        s.profile_email.clone(),
                        s.profile_color.clone(),
                    )
                }
            };
            let payload = node_for_account(state, Some(acc_id))?
                .pairing_payload_with_account(
                    Some(&acc_name),
                    Some(&acc_email),
                    Some(&acc_color),
                )
                .map_err(|err| err.to_string())?;
            let mut profile: Value = serde_json::from_str(&payload).map_err(|e| e.to_string())?;
            if let Some(kind) = settings::AccountType::saved(acc_id) {
                profile["account_type"] = json!(kind);
            }
            let payload = profile.to_string();
            Ok(json!({ "payload": payload, "svg": qr_svg(&payload)? }))
        }
        Command::AcceptPairing {
            account_id,
            payload,
        } => {
            let node = node_for_account(state, account_id.as_deref())?;
            let report = node
                .connect_with_pairing(&payload)
                .await
                .map_err(|err| err.to_string())?;
            Ok(json!({ "ok": true, "applied_ops": report.applied_ops }))
        }
        Command::Peers { account_id } => {
            let peers = node_for_account(state, account_id.as_deref())?
                .trusted_peers()
                .map_err(|err| err.to_string())?;
            Ok(json!(peers))
        }
        Command::PeerSummaries { account_id } => {
            let peers = node_for_account(state, account_id.as_deref())?
                .trusted_peer_summaries()
                .map_err(|err| err.to_string())?;
            Ok(json!(
                peers
                    .into_iter()
                    .map(|p| json!({
                        "endpoint_id": p.endpoint_id,
                        "device_name": p.device_name,
                    }))
                    .collect::<Vec<_>>()
            ))
        }
        Command::RevokePeer {
            account_id,
            endpoint_id,
        } => {
            let node = node_for_account(state, account_id.as_deref())?;
            let rotated = node
                .revoke_peer(endpoint_id.trim())
                .map_err(|err| err.to_string())?;
            Ok(json!({ "ok": true, "rotated_vaults": rotated }))
        }
        Command::SyncNow { account_id } => {
            if let Some(acc_id) = account_id.as_deref().filter(|s| !s.is_empty()) {
                let node = node_for_account(state, Some(acc_id))?;
                let reports = node.sync_now().await.map_err(|err| err.to_string())?;
                return Ok(json!({ "peers": reports.len() }));
            }
            let nodes = all_unlocked_nodes(state);
            if nodes.is_empty() {
                return Err("coffre verrouillé".into());
            }
            let mut total = 0usize;
            for node in nodes {
                if let Ok(reports) = node.sync_now().await {
                    total += reports.len();
                }
            }
            Ok(json!({ "peers": total }))
        }
        Command::DetectCloudFolders => {
            let current = state
                .settings
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .sync_folder_path
                .clone();
            Ok(json!({
                "current": current,
                "providers": detect_cloud_sync_folders(),
            }))
        }
        Command::PickSyncFolder { initial_dir, title } => {
            let dialog_title = title
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .unwrap_or("Choisir le dossier de synchronisation et sauvegarde LocalVault")
                .to_string();
            let mut dialog = FileDialog::titled(dialog_title).can_create_directories();
            if let Some(dir) = initial_dir
                .as_deref()
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .map(PathBuf::from)
            {
                if dir.is_dir() {
                    dialog = dialog.directory(&dir);
                } else if let Some(parent) = dir.parent().filter(|p| p.is_dir()) {
                    dialog = dialog.directory(parent);
                }
            }
            let (tx, rx) = tokio::sync::oneshot::channel();
            host.pick_folder(
                dialog,
                Box::new(move |picked| {
                    let path = picked.map(|path| path.display().to_string());
                    let _ = tx.send(path);
                }),
            );
            let selected = rx.await.ok().flatten();
            // In the App Sandbox the folder stays reachable after a restart only through
            // a security-scoped bookmark taken now, while the open panel's access is live.
            #[cfg(feature = "app-store")]
            if let Some(path) = selected.as_deref() {
                macos_autofill_bridge::system::remember_folder_access(Path::new(path))?;
            }
            Ok(json!({ "path": selected }))
        }
        Command::SetSyncFolder { path, account_id } => {
            let acc_id = resolve_account_id(state, account_id.as_deref());
            let trimmed = path.trim().to_string();
            let folder_opt = if trimmed.is_empty() {
                None
            } else {
                let dir = PathBuf::from(&trimmed);
                std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
                Some(dir)
            };
            let auto_backup_on = {
                let mut current = state.settings.lock().unwrap_or_else(|err| err.into_inner());
                if acc_id == PRIMARY_ACCOUNT_ID {
                    current.sync_folder_path = trimmed.clone();
                } else if let Some(acc) = current.accounts.iter_mut().find(|a| a.id == acc_id) {
                    acc.sync_folder_path = trimmed.clone();
                } else {
                    return Err("compte introuvable".into());
                }
                let next = current.clone().normalized();
                if state.persist_settings {
                    next.save()?;
                }
                let enabled = next.auto_backup_enabled;
                *current = next;
                enabled
            };
            let mut applied_ops = 0u64;
            if let Ok(node) = node_for_account(state, Some(&acc_id)) {
                node.set_auto_backup_enabled(auto_backup_on);
                node.set_sync_folder(folder_opt.clone());
                if folder_opt.is_some()
                    && let Ok(reports) = node.sync_now().await
                {
                    for rep in reports {
                        applied_ops += rep.applied_ops;
                    }
                }
            }
            Ok(json!({
                "account_id": acc_id,
                "path": trimmed,
                "applied_ops": applied_ops,
            }))
        }
        Command::BackupStatus { account_id } => {
            let acc_id = resolve_account_id(state, account_id.as_deref());
            let node = node_for_account(state, Some(&acc_id))?;
            let (sync_folder_path, auto_backup_enabled) = {
                let s = state.settings.lock().unwrap_or_else(|err| err.into_inner());
                (s.sync_folder_for_account(&acc_id), s.auto_backup_enabled)
            };
            let snapshots = node.list_folder_backups();
            let guardians = node.list_guardians().map_err(|err| err.to_string())?;
            let guarded_vaults = node.list_guarded_vaults().map_err(|err| err.to_string())?;
            let peers = node
                .trusted_peer_summaries()
                .map_err(|err| err.to_string())?;
            let (has_recovery_code, has_totp_guard) = {
                let store = node.store().lock().unwrap_or_else(|err| err.into_inner());
                (ui(store.has_recovery_code())?.is_some(), ui(store.has_account_totp())?.is_some())
            };
            let has_folder_backup = !snapshots.is_empty() && auto_backup_enabled;
            let has_active_guardian = guardians.iter().any(|g| g.last_error.is_none() && g.last_blob_bytes.is_some_and(|size| size > 0) && g.last_pushed_unix.is_some_and(|at| now_epoch_secs().saturating_sub(at) < 86400));
            Ok(json!({
                "sync_folder_path": sync_folder_path,
                "auto_backup_enabled": auto_backup_enabled,
                "snapshots": snapshots,
                "guardians": guardians,
                "guarded_vaults": guarded_vaults,
                "peers_count": peers.len(),
                "has_recovery_code": has_recovery_code,
                "has_totp_guard": has_totp_guard,
                "protected": (!sync_folder_path.is_empty() && has_folder_backup) || has_active_guardian,
                "local_snapshot": has_folder_backup,
                "remote_confirmed": has_active_guardian,
            }))
        }
        Command::RunAutoBackup { account_id } => {
            let node = node_for_account(state, account_id.as_deref())?;
            let entry = node
                .backup_configured_folder_now()
                .map_err(|err| err.to_string())?
                .ok_or_else(|| "aucun dossier de sauvegarde configuré".to_string())?;
            Ok(json!({ "entry": entry }))
        }
        Command::PickBackupFile => {
            let (tx, rx) = tokio::sync::oneshot::channel();
            host.pick_file(
                FileDialog::titled("Choisir une sauvegarde chiffrée LocalVault (.lvbk)")
                    .filter("Sauvegarde LocalVault", &["lvbk"]),
                Box::new(move |picked| {
                    let path = picked.map(|path| path.display().to_string());
                    let _ = tx.send(path);
                }),
            );
            let Some(path) = rx.await.ok().flatten() else {
                return Ok(json!({ "path": null }));
            };
            let bytes = std::fs::read(&path).map_err(|err| err.to_string())?;
            let info = ui(Store::inspect_backup(&bytes))?;
            Ok(json!({
                "path": path,
                "version": info.version,
                "has_recovery_slot": info.has_recovery_slot,
                "size_bytes": info.size_bytes,
            }))
        }
        Command::RestoreBackupFile {
            path,
            passphrase,
            recovery_code,
            new_master_password,
            target_path,
        } => {
            if cfg!(feature = "gpui-unlock") {
                return Err("Utilisez « Restaurer mon coffre » avec la clé et le code 2FA.".into());
            }
            let generation = state.generation();
            let bytes = std::fs::read(path.trim()).map_err(|err| err.to_string())?;
            restore_vault_bytes_and_open(
                state,
                (generation, None),
                &bytes,
                passphrase,
                recovery_code,
                new_master_password,
                target_path,
            )
            .await
        }
        Command::EnrollGuardian {
            account_id,
            card,
            label,
        } => {
            let node = node_for_account(state, account_id.as_deref())?;
            let summary = node
                .enroll_guardian(&card, &label)
                .map_err(|err| err.to_string())?;
            let push_results = node.push_to_guardians().await.unwrap_or_default();
            let push = push_results
                .into_iter()
                .find(|r| r.endpoint_id == summary.endpoint_id);
            Ok(json!({ "guardian": summary, "push": push }))
        }
        Command::PushGuardians { account_id } => {
            let node = node_for_account(state, account_id.as_deref())?;
            let results = node
                .push_to_guardians()
                .await
                .map_err(|err| err.to_string())?;
            Ok(json!({ "results": results }))
        }
        Command::RevokeGuardian {
            account_id,
            endpoint_id,
        } => {
            let node = node_for_account(state, account_id.as_deref())?;
            node.revoke_guardian(endpoint_id.trim())
                .await
                .map_err(|err| err.to_string())?;
            Ok(json!({ "ok": true }))
        }
        Command::DeleteGuardedVault {
            account_id,
            owner_ed25519_hex,
        } => {
            let node = node_for_account(state, account_id.as_deref())?;
            node.delete_guarded_vault(owner_ed25519_hex.trim())
                .map_err(|err| err.to_string())?;
            Ok(json!({ "ok": true }))
        }
        Command::CreateGuardianRestoreQr {
            account_id,
            owner_ed25519_hex,
        } => {
            let node = node_for_account(state, account_id.as_deref())?;
            let payload = node
                .create_guardian_restore_qr(owner_ed25519_hex.trim())
                .map_err(|err| err.to_string())?;
            Ok(json!({ "payload": payload, "svg": qr_svg(&payload)? }))
        }
        Command::RestoreFromGuardianQr {
            totp_code,
            restore_qr,
            passphrase,
            recovery_code,
            new_master_password,
            target_path,
        } => {
            let generation = state.generation();
            let bytes = vault_sync::fetch_backup_from_guardian(&restore_qr, SyncMode::Relay)
                .await
                .map_err(|err| err.to_string())?;
            restore_vault_bytes_and_open(
                state,
                (generation, totp_code.as_deref()),
                &bytes,
                passphrase,
                recovery_code,
                new_master_password,
                target_path,
            )
            .await
        }
        Command::SaveEmergencyKit { account_id, current_password, totp_code } => {
            let password = Zeroizing::new(current_password);
            let generation = state.generation();
            let (tx, rx) = tokio::sync::oneshot::channel();
            host.save_file(
                FileDialog::titled("Conserver le kit séparément des sauvegardes")
                    .file_name("LocalVault-Kit-Urgence.pdf")
                    .filter("Document PDF", &["pdf"]),
                Box::new(move |picked| { let _ = tx.send(picked); }),
            );
            let Some(path) = rx.await.ok().flatten() else { return Ok(json!({ "cancelled": true })) };
            let (profile_name, profile_email, sync_folder_path) = state.settings.lock()
                .unwrap_or_else(|e| e.into_inner()).account_identity(&account_id);
            let parent = path.parent().ok_or("Emplacement du kit invalide.")?
                .canonicalize().map_err(|e| e.to_string())?;
            let in_folder = |folder: &str| !folder.is_empty() &&
                Path::new(folder).canonicalize().is_ok_and(|base| parent.starts_with(base));
            if in_folder(&sync_folder_path) || detect_cloud_sync_folders().iter()
                .any(|cloud| cloud["root"].as_str().is_some_and(in_folder)) {
                return Err("Conservez le kit hors du Drive et du dossier de sauvegarde, sur un support séparé.".into());
            }
            if state.generation() != generation { return Err("Compte verrouillé.".into()) }
            verify_sensitive_action(state, &account_id, &password, totp_code.as_deref())?;
            let vault_path = resolve_account_path(state, &account_id, None).display().to_string();
            let (year, month, day) = civil_date_from_unix(now_epoch_secs());
            let created_date_fr = format!("{day:02}/{month:02}/{year:04}");
            let node = node_for_account(state, Some(&account_id))?;
            let guardians = node.list_guardians().unwrap_or_default().into_iter()
                .map(|g| (g.label, g.device_name)).collect::<Vec<_>>();
            with_account_store_mut(state, &account_id, |store| {
                ui(store.save_recovery_code(|recovery_code| {
                    use std::io::Write;
                    let pdf = Zeroizing::new(emergency_kit_pdf::build_emergency_kit_pdf(
                        &emergency_kit_pdf::EmergencyKitData {
                            profile_name: &profile_name, profile_email: &profile_email, recovery_code,
                            created_date_fr: &created_date_fr, vault_path: &vault_path,
                            sync_folder_path: &sync_folder_path, guardians: &guardians,
                        }).map_err(vault_core::Error::Message)?);
                    let mut options = std::fs::OpenOptions::new();
                    options.write(true).create_new(true);
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::OpenOptionsExt;
                        options.mode(0o600);
                    }
                    let mut file = options.open(&path).map_err(|_| vault_core::Error::Message(
                        "Choisissez un nouveau nom de fichier dans un dossier accessible.".into()))?;
                    file.write_all(&pdf).and_then(|_| file.sync_all())
                        .map_err(|_| vault_core::Error::Message("Échec de l’enregistrement du kit. La clé précédente reste valide.".into()))
                }))?;
                Ok(())
            })?;
            if let Ok(node) = node_for_account(state, Some(&account_id)) { node.schedule_credential_backup(); }
            Ok(json!({ "path": path.display().to_string() }))
        }
        Command::ExportEmergencyKit {
            account_id,
            recovery_code,
        } => {
            let clean_code = recovery_code.trim();
            if clean_code.is_empty() {
                return Err("code de récupération requis".into());
            }
            let acc_id = resolve_account_id(state, account_id.as_deref());
            let vault_path = resolve_account_path(state, &acc_id, None)
                .display()
                .to_string();
            let node = node_for_account(state, account_id.as_deref())?;
            let (profile_name, profile_email, sync_folder_path) = {
                let s = state.settings.lock().unwrap_or_else(|err| err.into_inner());
                s.account_identity(&acc_id)
            };
            let guardians: Vec<(String, String)> = node
                .list_guardians()
                .unwrap_or_default()
                .into_iter()
                .map(|g| (g.label, g.device_name))
                .collect();
            let (year, month, day) = civil_date_from_unix(now_epoch_secs());
            let created_date_fr = format!("{day:02}/{month:02}/{year:04}");
            let pdf_bytes = emergency_kit_pdf::build_emergency_kit_pdf(
                &emergency_kit_pdf::EmergencyKitData {
                    profile_name: &profile_name,
                    profile_email: &profile_email,
                    recovery_code: clean_code,
                    created_date_fr: &created_date_fr,
                    vault_path: &vault_path,
                    sync_folder_path: &sync_folder_path,
                    guardians: &guardians,
                },
            )?;
            let slug: String = profile_name
                .chars()
                .map(|ch| {
                    if ch.is_ascii_alphanumeric() {
                        ch
                    } else {
                        '-'
                    }
                })
                .collect::<String>()
                .trim_matches('-')
                .to_string();
            let default_name = if acc_id == PRIMARY_ACCOUNT_ID || slug.is_empty() {
                format!("LocalVault-Kit-Urgence-{year:04}-{month:02}-{day:02}.pdf")
            } else {
                format!("LocalVault-Kit-Urgence-{slug}-{year:04}-{month:02}-{day:02}.pdf")
            };
            let (tx, rx) = tokio::sync::oneshot::channel();
            host.save_file(
                FileDialog::titled("Enregistrer le Kit d'urgence LocalVault (.pdf)")
                    .file_name(&default_name)
                    .filter("Document PDF", &["pdf"]),
                Box::new(move |picked| {
                    let path = picked.map(|path| path.display().to_string());
                    let _ = tx.send(path);
                }),
            );
            let Some(out_path) = rx.await.ok().flatten() else {
                return Ok(json!({ "cancelled": true }));
            };
            std::fs::write(&out_path, &pdf_bytes).map_err(|err| err.to_string())?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&out_path, std::fs::Permissions::from_mode(0o600));
            }
            Ok(json!({ "path": out_path }))
        }
        Command::PendingHost => Ok(json!({ "public_key": state.server.pending_key() })),
        Command::PollApprovals => Ok(json!({
            "public_key": state.server.pending_key(),
            "agent_alert": state.agent_guard.take_alert()
        })),
        Command::ApproveHost { accept, expected_key } => {
            if !state.server.decide_host(expected_key.as_deref(), accept, &trusted_hosts_path())
                .map_err(|err| err.to_string())?
            {
                return Err("Cette demande d’autorisation a expiré.".into());
            }
            Ok(json!({ "ok": true }))
        }
        Command::ClearMcpAuth => {
            let key_path = mcp_key_path();
            let pub_path = mcp_pub_path();
            let mut mcp_pub: Option<[u8; 32]> = None;
            if key_path.exists()
                && let Ok(secret) = load_or_create_host_key(&key_path)
            {
                mcp_pub = Some(public_key_of(&secret));
            } else if let Ok(text) = std::fs::read_to_string(&pub_path)
                && let Ok(bytes) = decode_key(text.trim())
            {
                mcp_pub = Some(bytes);
            }
            if let Some(pub_key) = mcp_pub {
                state.server.untrust(&pub_key);
                let mut trusted = load_trusted_hosts(&trusted_hosts_path()).unwrap_or_default();
                trusted.remove(&pub_key);
                save_trusted_hosts(&trusted_hosts_path(), &trusted)
                    .map_err(|err| err.to_string())?;
            }
            let _ = std::fs::remove_file(&key_path);
            let _ = std::fs::remove_file(&pub_path);
            Ok(json!({ "ok": true }))
        }
        Command::InstallHost {
            host_path,
            extension_id,
        } => {
            install_host(Path::new(&host_path), &extension_id)?;
            Ok(json!({ "ok": true }))
        }
        Command::Copy { text } => {
            copy_secret(state, text)?;
            Ok(json!({ "ok": true }))
        }
        Command::GetFavicons { hosts, item_ids } => {
            let (by_host, by_item) = favicons::load_icons_batch(&hosts, &item_ids);
            Ok(json!({ "by_host": by_host, "by_item": by_item }))
        }
        Command::SaveFavicon {
            host,
            item_id,
            data_url,
        } => {
            let mut saved_url = None;
            let mut normalized_host = None;
            if let Some(raw_host) = host.as_deref()
                && !raw_host.trim().is_empty()
            {
                let (h, encoded) = favicons::save_host_icon(raw_host, &data_url)?;
                normalized_host = Some(h);
                saved_url = Some(encoded);
            }
            if let Some(id) = item_id.as_deref()
                && !id.trim().is_empty()
            {
                let encoded = favicons::save_item_icon(id, &data_url)?;
                saved_url = Some(encoded);
            }
            let Some(final_url) = saved_url else {
                return Err("Précisez un domaine ou une fiche pour enregistrer l'icône.".into());
            };
            Ok(json!({ "ok": true, "host": normalized_host, "data_url": final_url }))
        }
        Command::DeleteFavicon { host, item_id } => {
            if let Some(raw_host) = host.as_deref() {
                favicons::delete_host_icon(raw_host)?;
            }
            if let Some(id) = item_id.as_deref() {
                favicons::delete_item_icon(id)?;
            }
            Ok(json!({ "ok": true }))
        }
        Command::CaptureQrScreen => {
            let outcome = tokio::task::spawn_blocking(screen_capture::capture_interactive_region)
                .await
                .map_err(|err| format!("Erreur interne de capture : {err}"))??;
            host.focus_main_window();
            match outcome {
                screen_capture::CaptureOutcome::Captured(data_url) => {
                    Ok(json!({ "ok": true, "cancelled": false, "data_url": data_url }))
                }
                screen_capture::CaptureOutcome::Cancelled => {
                    Ok(json!({ "ok": true, "cancelled": true }))
                }
            }
        }
        Command::InspectDefaultManagerEnvironment => {
            let env = tokio::task::spawn_blocking(default_manager::inspect_environment)
                .await
                .map_err(|err| format!("Erreur d'analyse de l'environnement : {err}"))?;
            serde_json::to_value(env).map_err(|err| err.to_string())
        }
        Command::OpenDefaultManagerTarget { action, target } => {
            tokio::task::spawn_blocking(move || {
                default_manager::open_target(&action, target.as_deref())
            })
            .await
            .map_err(|err| format!("Erreur d'ouverture : {err}"))?
        }
    }
}

const IPC_UNLOCK_MAX_ATTEMPTS: usize = 5;
const IPC_UNLOCK_WINDOW: Duration = Duration::from_secs(15 * 60);

pub async fn handle_ipc_async(
    state: Arc<AppState>,
    host: Option<Arc<dyn Host>>,
    request: Value,
) -> std::result::Result<Value, String> {
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    let cmd = request.get("cmd").and_then(Value::as_str).unwrap_or("");
    let is_mcp = request.get("client").and_then(Value::as_str) == Some("mcp");
    let generation = state.generation();
    // The extension asks for the lock state on its own every minute: that is not a use.
    if !matches!(cmd, "status" | "ping" | "hello" | "version" | "save_vaults") {
        note_use();
    }

    if let Some(reply) = state.agent_lock_reply(cmd, &id) {
        return Ok(reply);
    }
    // The native host supplies the authenticated peer independently of the payload.
    if state.persist_settings && is_mcp != agent_open::from_mcp_bridge(&state, &request) {
        return Ok(json!({ "id": id, "ok": false, "error": "Client LocalVault non autorisé." }));
    }
    if is_mcp {
        if matches!(cmd, "project_run" | "project_list") {
            return Ok(match projects::dispatch(&state, &request).await {
                Ok(reply) => reply,
                Err(_) => json!({"id":id,"ok":false,"error":"Action unavailable. Check the connector, vault and project in Developer > Agents."}),
            });
        }
        if !matches!(cmd, "vaults" | "list_items" | "search" | "reveal" | "totp" | "status")
            && !mcp_tools::is_agent_command(cmd)
        {
            return Ok(json!({ "id": id, "ok": false, "error": "Commande MCP inconnue." }));
        }
        let policy = mcp_policy::Policy::load()?;
        let mut access = mcp_policy::Access::new(policy.clone());
        let reply = handle_ipc_inner(&state, &request, &mut access)?;
        let Some(reason) = access.prompt() else { return Ok(reply) };
        drop(reply);
        let _guard = state.touch_unlock_lock.lock().await;
        let reason = mcp_tools::touch_reason(cmd, &request).unwrap_or(&reason);
        if state.generation() != generation || policy != mcp_policy::Policy::load()? {
            return Err("Demande MCP expirée.".into());
        }
        if let Err(err) = touch::confirm_presence(reason).await {
            return Ok(json!({ "id": id, "ok": false, "error": err }));
        }
        if state.generation() != generation || policy != mcp_policy::Policy::load()? {
            return Err("Demande MCP expirée.".into());
        }
        if !agent_open::from_mcp_bridge(&state, &request) {
            return Err("Client MCP révoqué.".into());
        }
        access.approve();
        let reply = handle_ipc_inner(&state, &request, &mut access)?;
        if access.prompt().is_some() { return Err("La demande MCP a changé.".into()); }
        return Ok(reply);
    }

    match cmd {
        "focus_desktop" => {
            if is_mcp {
                return Ok(json!({ "id": id, "ok": false, "error": "commande réservée au navigateur" }));
            }
            let requested_account_id = request
                .get("account_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            if let Some(handle) = host.as_ref() {
                handle.show_main_window();
                if let Some(account_id) = requested_account_id {
                    let known = state
                        .settings
                        .lock()
                        .unwrap_or_else(|err| err.into_inner())
                        .accounts
                        .iter()
                        .any(|acc| acc.id == account_id);
                    if known {
                        handle.emit("focus-unlock-account", json!(account_id));
                    }
                }
            }
            return Ok(json!({ "id": id, "ok": true }));
        }
        "unlock_via_app" => {
            if is_mcp {
                return Ok(json!({ "id": id, "ok": false, "error": "commande réservée au navigateur" }));
            }
            let Some(handle) = host.as_ref() else {
                return Ok(json!({ "id": id, "ok": false, "error": "Ouvrez LocalVault sur cet ordinateur." }));
            };
            let account_id = {
                let settings = state.settings.lock().unwrap_or_else(|err| err.into_inner());
                let requested = request
                    .get("account_id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                match requested {
                    Some(acc) if settings.accounts.iter().any(|a| a.id == acc) => acc.to_string(),
                    Some(_) => {
                        return Ok(json!({ "id": id, "ok": false, "error": "Compte introuvable dans LocalVault." }));
                    }
                    // The app's lock screen opens the primary account first.
                    None => PRIMARY_ACCOUNT_ID.to_string(),
                }
            };
            let needs_verify = state
                .sessions
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .contains_key(&account_id);
            let request_id = Uuid::new_v4().to_string();
            {
                let mut requests = state
                    .browser_unlocks
                    .lock()
                    .unwrap_or_else(|err| err.into_inner());
                requests.retain(|_, req| req.created.elapsed() < BROWSER_UNLOCK_TTL);
                requests.insert(
                    request_id.clone(),
                    BrowserUnlock {
                        account_id: account_id.clone(),
                        created: Instant::now(),
                        needs_verify,
                        approved: None,
                    },
                );
            }
            // The account is already open: the system's Touch ID prompt is enough, over the browser.
            let policy = device_unlock_policy_for(&state, &account_id);
            if needs_verify
                && request["system_prompt"] == true
                && policy.allowed
                && policy.allow_biometrics
                && touch_embedded::is_available()
            {
                handle.spawn(Box::pin(verify_browser_in_place(
                    Arc::clone(&state), Arc::clone(handle), account_id, request_id.clone(), generation,
                )));
            } else {
                show_browser_request(handle.as_ref(), &request_id, &account_id, needs_verify);
            }
            return Ok(json!({ "id": id, "ok": true, "pending": true, "request_id": request_id }));
        }
        "browser_unlock_poll" => {
            if is_mcp {
                return Ok(json!({ "id": id, "ok": false, "error": "commande réservée au navigateur" }));
            }
            let request_id = request.get("request_id").and_then(Value::as_str).unwrap_or("");
            let outcome = {
                let sessions = state.sessions.lock().unwrap_or_else(|err| err.into_inner());
                let mut requests = state
                    .browser_unlocks
                    .lock()
                    .unwrap_or_else(|err| err.into_inner());
                poll_browser_unlock(&mut requests, request_id, Instant::now(), |acc| {
                    sessions.contains_key(acc)
                })
            };
            return Ok(match outcome {
                BrowserUnlockPoll::Pending => json!({ "id": id, "ok": true, "pending": true }),
                BrowserUnlockPoll::Unlocked(account_id) => {
                    json!({ "id": id, "ok": true, "unlocked": true, "account_id": account_id })
                }
                BrowserUnlockPoll::Denied => {
                    json!({ "id": id, "ok": false, "denied": true, "error": "Refusé dans LocalVault." })
                }
                BrowserUnlockPoll::Expired => {
                    json!({ "id": id, "ok": false, "expired": true, "error": "La demande a expiré. Réessayez." })
                }
            });
        }
        "browser_unlock_cancel" => {
            if is_mcp {
                return Ok(json!({ "id": id, "ok": false, "error": "commande réservée au navigateur" }));
            }
            let request_id = request.get("request_id").and_then(Value::as_str).unwrap_or("");
            state
                .browser_unlocks
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .remove(request_id);
            if let Some(handle) = host.as_ref() {
                handle.emit("browser-unlock-request-ended", json!(request_id));
            }
            return Ok(json!({ "id": id, "ok": true }));
        }
        "lock" => {
            lock_account(&state, None).await;
            if let Some(handle) = host.as_ref() {
                handle.emit("vault-locked", Value::Null);
            }
            return Ok(json!({ "id": id, "ok": true, "unlocked": false }));
        }
        "unlock_touch_id" => {
            if is_mcp {
                return Ok(json!({ "id": id, "ok": false, "error": "commande réservée au navigateur" }));
            }
            let force_biometric = request
                .get("force_biometric")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let _guard = state.touch_unlock_lock.lock().await;
            let Some((primary_id, already)) = browser_unlock_target(&state, &request) else {
                return Ok(json!({ "id": id, "ok": false, "unlocked": false, "error": "Compte introuvable dans LocalVault." }));
            };
            if already && !force_biometric {
                return Ok(json!({ "id": id, "ok": true, "unlocked": true }));
            }
            let resolved_path = resolve_account_path(&state, &primary_id, None);
            if !resolved_path.exists() {
                return Ok(json!({
                    "id": id,
                    "ok": false,
                    "unlocked": false,
                    "error": "Aucun coffre configuré. Ouvrez LocalVault pour créer votre coffre."
                }));
            }
            // The toolbar may try Touch ID once. Never open a system password
            // dialog for that automatic attempt; the extension has its own form.
            let biometric_only = request.get("biometric_only").and_then(Value::as_bool) == Some(true);
            #[cfg(feature = "gpui-unlock")]
            if biometric_only && !device::login_seen(&resolved_path) {
                return Ok(json!({ "id": id, "ok": false, "unlocked": false, "error": FIRST_LOGIN_REQUIRED }));
            }
            let policy = device_unlock_policy_for(&state, &primary_id);
            if !policy.allowed {
                return Ok(json!({
                    "id": id,
                    "ok": false,
                    "unlocked": false,
                    "error": policy.reason.unwrap_or_else(|| "Saisissez votre mot de passe pour déverrouiller.".into())
                }));
            }
            if biometric_only && (!policy.allow_biometrics || !touch_embedded::is_available()) {
                return Ok(json!({ "id": id, "ok": false, "unlocked": false, "unavailable": true }));
            }
            let password = match async {
                #[cfg(target_os = "macos")]
                if biometric_only && let (Some(host), Some(toolbar)) = (host.clone(), request.get("toolbar")) {
                    let slot = serde_json::from_value::<[f64; 3]>(toolbar.clone())
                        .map_err(|_| "Annulé".to_string())?;
                    touch_embedded::toolbar(host, slot).await?;
                    return touch::read_keychain_password_for(&primary_id);
                }
                touch::load_password_for(
                    &primary_id,
                    policy.allow_biometrics,
                    policy.allow_mac_password && !biometric_only,
                ).await
            }.await {
                Ok(pw) => pw,
                Err(err) => {
                    return Ok(json!({ "id": id, "ok": false, "unlocked": false, "error": err }));
                }
            };
            if already {
                return Ok(json!({ "id": id, "ok": true, "unlocked": true }));
            }
            match open_account_vault_at(
                &state,
                generation,
                &primary_id,
                &resolved_path,
                &password,
                VaultOpening {
                    create: false,
                    via_master_password: false,
                    ensure_personal: false,
                    totp_code: None,
                },
            ).await {
                Ok(_) => {
                    state
                        .ipc_unlock_failures
                        .lock()
                        .unwrap_or_else(|err| err.into_inner())
                        .clear();
                    if let Some(handle) = host.as_ref() {
                        handle.emit("vault-unlocked", if cfg!(feature = "gpui-unlock") { json!(primary_id) } else { Value::Null });
                    }
                    return Ok(json!({ "id": id, "ok": true, "unlocked": true }));
                }
                Err(err) => {
                    return Ok(json!({ "id": id, "ok": false, "unlocked": false, "error": err }));
                }
            }
        }
        "unlock_password" => {
            if is_mcp {
                return Ok(json!({ "id": id, "ok": false, "error": "commande réservée au navigateur" }));
            }
            let force_verify = request
                .get("force_verify")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let Some((primary_id, already)) = browser_unlock_target(&state, &request) else {
                return Ok(json!({ "id": id, "ok": false, "unlocked": false, "error": "Compte introuvable dans LocalVault." }));
            };
            if already && !force_verify {
                return Ok(json!({ "id": id, "ok": true, "unlocked": true }));
            }
            let now = Instant::now();
            {
                let mut failures = state
                    .ipc_unlock_failures
                    .lock()
                    .unwrap_or_else(|err| err.into_inner());
                failures.retain(|t| now.saturating_duration_since(*t) < IPC_UNLOCK_WINDOW);
                if failures.len() >= IPC_UNLOCK_MAX_ATTEMPTS {
                    return Ok(json!({
                        "id": id,
                        "ok": false,
                        "unlocked": false,
                        "error": "Trop de tentatives. Réessayez dans quelques minutes ou ouvrez LocalVault."
                    }));
                }
            }
            let password = Zeroizing::new(
                request
                    .get("password")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            );
            if password.is_empty() {
                return Ok(json!({
                    "id": id,
                    "ok": false,
                    "unlocked": false,
                    "error": "Saisissez votre mot de passe."
                }));
            }
            if already {
                let verified = with_account_store(&state, &primary_id, |store| {
                    let ok = ui(store.verify_master_password(&password))?;
                    Ok(json!(ok))
                });
                match verified {
                    Ok(Value::Bool(true)) => {
                        state
                            .ipc_unlock_failures
                            .lock()
                            .unwrap_or_else(|err| err.into_inner())
                            .clear();
                        return Ok(json!({ "id": id, "ok": true, "unlocked": true }));
                    }
                    _ => {
                        state
                            .ipc_unlock_failures
                            .lock()
                            .unwrap_or_else(|err| err.into_inner())
                            .push(Instant::now());
                        return Ok(json!({
                            "id": id,
                            "ok": false,
                            "unlocked": false,
                            "error": "Mot de passe incorrect."
                        }));
                    }
                }
            }
            let resolved_path = resolve_account_path(&state, &primary_id, None);
            if !resolved_path.exists() {
                return Ok(json!({
                    "id": id,
                    "ok": false,
                    "unlocked": false,
                    "error": "Aucun coffre configuré. Ouvrez LocalVault pour créer votre coffre."
                }));
            }
            match open_account_vault_at(
                &state,
                generation,
                &primary_id,
                &resolved_path,
                &password,
                VaultOpening {
                    create: false,
                    via_master_password: true,
                    ensure_personal: true,
                    totp_code: None,
                },
            ).await {
                Ok(_) => {
                    state
                        .ipc_unlock_failures
                        .lock()
                        .unwrap_or_else(|err| err.into_inner())
                        .clear();
                    if let Some(handle) = host.as_ref() {
                        handle.emit("vault-unlocked", if cfg!(feature = "gpui-unlock") { json!(primary_id) } else { Value::Null });
                    }
                    return Ok(json!({ "id": id, "ok": true, "unlocked": true }));
                }
                Err(err) => {
                    // A device that must first be confirmed with the 2FA code had the right password.
                    if err != NEW_DEVICE_NEEDS_TOTP && err != FIRST_LOGIN_REQUIRED {
                        state
                            .ipc_unlock_failures
                            .lock()
                            .unwrap_or_else(|err| err.into_inner())
                            .push(Instant::now());
                    }
                    return Ok(json!({ "id": id, "ok": false, "unlocked": false, "error": err }));
                }
            }
        }
        _ => {}
    }

    handle_ipc_inner(&state, &request, &mut mcp_policy::Access::new(mcp_policy::Policy::default()))
}

/// A session for a different account is never proof for the requested
/// account on a desktop with independent unlocks.
fn browser_unlock_target(state: &AppState, request: &Value) -> Option<(String, bool)> {
    let separate = cfg!(feature = "gpui-unlock");
    let settings = state.settings.lock().unwrap_or_else(|err| err.into_inner());
    let id = match request.get("account_id") {
        Some(Value::String(id)) if separate && !id.is_empty() => {
            settings.accounts.iter().find(|row| row.id == *id)?.id.clone()
        }
        Some(value) if separate && !value.is_null() && !value.is_string() => return None,
        _ => settings.accounts.first().map(|row| row.id.clone()).unwrap_or_else(|| PRIMARY_ACCOUNT_ID.to_string()),
    };
    drop(settings);
    let sessions = state.sessions.lock().unwrap_or_else(|err| err.into_inner());
    let open = if separate { sessions.contains_key(&id) } else { !sessions.is_empty() };
    Some((id, open))
}

#[cfg(test)]
fn handle_ipc(state: &AppState, request: Value) -> std::result::Result<Value, String> {
    // Existing protocol fixtures simulate a user who has allowed all seven actions.
    let mut policy = mcp_policy::Policy::default();
    for p in mcp_policy::Permission::ALL { policy.set(None, p, mcp_policy::Decision::Allow); }
    handle_ipc_inner(state, &request, &mut mcp_policy::Access::new(policy))
}

fn handle_ipc_inner(state: &AppState, request: &Value, access: &mut mcp_policy::Access) -> std::result::Result<Value, String> {
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    let cmd = request.get("cmd").and_then(Value::as_str).unwrap_or("");
    let is_mcp = request.get("client").and_then(Value::as_str) == Some("mcp");
    if let Some(reply) = state.agent_lock_reply(cmd, &id) {
        return Ok(reply);
    }
    let include_login_email = !is_mcp && request.get("include_login_email") == Some(&Value::Bool(true));
    let writer = if is_mcp { vault_core::ItemOrigin::Agent } else { vault_core::ItemOrigin::Browser };

    if is_mcp {
        let enabled = state
            .settings
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .mcp_enabled;
        if !enabled {
            return Ok(json!({
                "id": id,
                "ok": false,
                "error": "Intégration MCP désactivée dans les réglages de LocalVault."
            }));
        }
    }

    if cmd == "lock" {
        state.cancel_openings();
        agent_open::refresh_unlocked(state);
        state
            .keep_awake
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .stop();
        let taken: Vec<Session> = state
            .sessions
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .drain()
            .map(|(_, s)| s)
            .collect();
        if !taken.is_empty()
            && let Ok(handle) = tokio::runtime::Handle::try_current()
        {
            handle.spawn(async move {
                for session in taken {
                    session.node.shutdown().await;
                }
            });
        }
        return Ok(json!({ "id": id, "ok": true, "unlocked": false }));
    }

    if state
        .sessions
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .is_empty()
    {
        if cmd == "status" && !is_mcp {
            let current_settings = state
                .settings
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .clone();
            let primary_id = current_settings
                .accounts
                .first()
                .map(|a| a.id.clone())
                .unwrap_or_else(|| PRIMARY_ACCOUNT_ID.to_string());
            let resolved_path = resolve_account_path(state, &primary_id, None);
            let policy = device_unlock_policy_for(state, &primary_id);
            let restricted_browser = current_settings.browser_restricted_mode;
            let force_autofill_only = restricted_browser && current_settings.browser_autofill_only;
            let accounts_preview: Vec<Value> = current_settings
                .accounts
                .iter()
                .map(|acc| {
                    json!({
                        "id": acc.id,
                        "name": acc.name,
                        "color": acc.color,
                        "unlocked": false,
                    })
                })
                .collect();
            return Ok(json!({
                "id": id,
                "ok": true,
                "unlocked": false,
                "exists": resolved_path.exists(),
                "accounts": accounts_preview,
                "touch_id_available": policy.allowed,
                "toolbar_touch": cfg!(target_os = "macos"),
                "touch_id_reason": policy.reason,
                "browser_restricted": restricted_browser,
                "browser_autofill_only": force_autofill_only,
                "browser_show_badge": current_settings.browser_show_badge,
            }));
        }
        if is_mcp && agent_open::serves(state, cmd) && agent_open::from_mcp_bridge(state, request) {
            return Ok(match agent_open::handle_locked(state, cmd, request, access) {
                Ok(mut value) => {
                    if let Some(object) = value.as_object_mut() {
                        object.insert("id".into(), id);
                        object.entry("ok").or_insert(json!(true));
                    }
                    value
                }
                Err(err) => json!({ "id": id, "ok": false, "unlocked": false, "error": err }),
            });
        }
        return Ok(
            json!({ "id": id, "ok": false, "unlocked": false, "error": "coffre verrouillé" }),
        );
    }

    let requested_vault_ids = parse_vault_ids(request);
    let current_settings = state
        .settings
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clone();
    let restricted_browser = !is_mcp && current_settings.browser_restricted_mode;
    let force_autofill_only = restricted_browser && current_settings.browser_autofill_only;
    let hide_page_eye = current_settings.browser_hide_page_eye;
    let vault_ids = effective_browser_vault_ids(
        restricted_browser,
        &current_settings.browser_allowed_vault_ids,
        requested_vault_ids,
    );
    // Vaults their managers closed to browser extensions or to AI agents never reach them.
    // A shared vault may be present in two accounts with different permissions.
    // Never use the desktop's currently selected account for a scoped browser request.
    let scope = request.get("scope_account_id").and_then(Value::as_str);
    if scope.is_some_and(str::is_empty) {
        return Err("Compte indisponible.".into());
    }
    // A shared vault can have different permissions in two unlocked accounts.
    let scope = if matches!(cmd, "passkey_register" | "passkey_assert" | "passkey_sign") {
        let account = request["account_id"].as_str().filter(|id| !id.is_empty());
        if (matches!(cmd, "passkey_register" | "passkey_sign") && account.is_none())
            || (account.is_some() && scope.is_some() && account != scope)
        {
            return Ok(json!({ "id": id, "ok": false, "error": "invalid passkey account" }));
        }
        account.or(scope)
    } else {
        scope
    };
    // Consume a desktop approval once, for the exact account being used. Never trust a
    // "verified" flag sent by the browser or infer verification from an unlocked session.
    let mut user_verified = false;
    if !is_mcp && matches!(cmd, "passkey_register" | "passkey_sign")
        && request["verification_required"] == true
    {
        let verification = request["verification_id"].as_str().unwrap_or_default();
        let mut requests = state.browser_unlocks.lock().unwrap_or_else(|err| err.into_inner());
        if requests.get(verification).is_some_and(|entry| {
            entry.needs_verify && Some(entry.account_id.as_str()) == scope
        }) {
            match poll_browser_unlock(&mut requests, verification, Instant::now(), |_| false) {
                BrowserUnlockPoll::Pending => return Ok(json!({ "id": id, "ok": true, "pending": true })),
                BrowserUnlockPoll::Unlocked(_) => user_verified = true,
                _ => {}
            }
        }
        if !user_verified {
            return Ok(json!({ "id": id, "ok": false, "verification_failed": true }));
        }
    }
    let admitted = vaults_admitted_to_client(state, is_mcp, scope);
    let mut vault_ids = Some(match vault_ids {
        Some(chosen) => chosen.intersection(&admitted).copied().collect(),
        None => admitted,
    });

    if is_mcp && matches!(cmd, "vaults" | "list_items" | "search") {
        let target = request.get("vault_id").and_then(Value::as_str).and_then(|v| Uuid::parse_str(v).ok());
        if let Some(ids) = vault_ids.as_mut() {
            ids.retain(|id| target.is_none_or(|v| v == *id) && access.searchable(*id));
        }
    }

    if mcp_tools::is_agent_command(cmd) {
        if !is_mcp {
            return Ok(json!({ "id": id, "ok": false, "error": "commande réservée aux agents MCP" }));
        }
        return Ok(match mcp_tools::handle(state, cmd, request, access) {
            Ok(mut value) => {
                if let Some(object) = value.as_object_mut() {
                    object.insert("id".into(), id);
                    object.entry("ok").or_insert(json!(true));
                }
                value
            }
            Err(err) => json!({ "id": id, "ok": false, "error": err }),
        });
    }

    let result: Result<Value, String> = (|| match cmd {
        "status" => {
            let any_autofill_role = any_unlocked_autofill_only_vault(state, vault_ids.as_ref());
            let all_autofill_role = all_unlocked_vaults_autofill_only(state, vault_ids.as_ref());
            // A locked extension unlocks with Touch ID on the first account, as `unlock_touch_id` does.
            let touch_account_id = current_settings
                .accounts
                .first()
                .map(|acc| acc.id.clone())
                .unwrap_or_else(|| PRIMARY_ACCOUNT_ID.to_string());
            let touch_policy = device_unlock_policy_for(state, &touch_account_id);
            Ok(json!({
                "unlocked": true,
                "touch_id_available": touch_policy.allowed,
                "toolbar_touch": cfg!(target_os = "macos"),
                "revision": total_sync_revision(state),
                "active_account_id": current_settings.active_account_id,
                "browser_restricted": restricted_browser,
                "browser_autofill_only": force_autofill_only || all_autofill_role,
                "has_autofill_only_vaults": force_autofill_only || any_autofill_role,
                "browser_hide_page_eye": hide_page_eye,
                "browser_show_badge": current_settings.browser_show_badge,
                "browser_allowed_vault_ids": current_settings.browser_allowed_vault_ids,
                "autofill": {
                    "suggest_inline": current_settings.autofill_suggest_inline,
                    "prompt_save": if force_autofill_only { false } else { current_settings.autofill_prompt_save },
                    "copy_totp": current_settings.autofill_copy_totp,
                    "auto_submit": current_settings.autofill_auto_submit,
                },
                "labs": {
                    "qr_2fa_detect": current_settings.labs_qr_2fa_detect,
                    "recovery_codes_detect": current_settings.labs_recovery_codes_detect,
                    "lan_auto_sync": current_settings.labs_lan_auto_sync,
                },
            }))
        }
        "create_save_vault" => {
            if is_mcp || restricted_browser || scope.is_some() || parse_vault_ids(request).is_some() {
                return Err("Vault creation unavailable".into());
            }
            let account = request["account_id"].as_str().filter(|id| !id.is_empty()).ok_or("Missing account")?;
            let anchor = parse_uuid(request["vault_id"].as_str().unwrap_or_default())?;
            let name = request["title"].as_str().unwrap_or_default().trim();
            if name.is_empty() || name.chars().count() > 100 || name.chars().any(char::is_control) {
                return Err("Invalid vault name".into());
            }
            let created = create_account_vault(state, account, name, VaultKind::Shared, Some(anchor))?;
            Ok(json!({"account_id": account, "vault_id": created}))
        }
        "vaults" | "save_vaults" => {
            let can_create = !is_mcp && !restricted_browser && scope.is_none() && parse_vault_ids(request).is_none();
            let mut all = Vec::new();
            for acc_id in target_unlocked_account_ids(state, scope) {
                let (acc_name, acc_color) = account_meta(state, &acc_id);
                let vaults = with_account_store(state, &acc_id, |store| {
                    let list = store.list_vaults().map_err(|err| err.to_string())?;
                    Ok(list
                        .into_iter()
                        .filter(|v| vault_allowed(v.id, vault_ids.as_ref()) && (is_mcp || v.access.browser))
                        .map(|vault| {
                            json!({
                                "id": vault.id,
                                "name": vault.name,
                                "kind": vault.kind.as_str(),
                                "role": vault.role.as_str(),
                                "icon": format!("fluent:{}", vault_core::vault_icon_slug(
                                    &vault.icon, vault.id, vault.kind == vault_core::VaultKind::Personal
                                )),
                                "autofill_only": force_autofill_only || !vault.role.can_reveal_secret(),
                                "account_id": acc_id,
                                "account_name": acc_name,
                                "account_color": acc_color,
                            })
                        })
                        .collect::<Vec<_>>())
                })?;
                all.extend(vaults);
            }
            let sessions = state.sessions.lock().unwrap_or_else(|err| err.into_inner());
            let accounts_out: Vec<Value> = current_settings
                .accounts
                .iter()
                .filter(|acc| !is_mcp || all.iter().any(|v| v["account_id"] == acc.id))
                .map(|acc| {
                    json!({
                        "id": acc.id,
                        "name": acc.name,
                        "email": acc.email,
                        "color": acc.color,
                        "unlocked": sessions.contains_key(&acc.id),
                    })
                })
                .collect();
            Ok(json!({
                "vaults": all, "accounts": accounts_out, "scoped_recovery_save": !is_mcp,
                "can_create_vault": can_create,
            }))
        }
        "cache_favicon" => {
            if is_mcp {
                return Err("commande réservée à l'extension navigateur".into());
            }
            let raw_host = request
                .get("host")
                .and_then(Value::as_str)
                .or_else(|| request.get("url").and_then(Value::as_str))
                .unwrap_or("");
            let data_url = request
                .get("data_url")
                .and_then(Value::as_str)
                .unwrap_or("");
            let (host, _) = favicons::save_host_icon(raw_host, data_url)?;
            Ok(json!({ "cached": true, "host": host }))
        }
        "list_items" => {
            if force_autofill_only {
                return Ok(json!({ "items": [] }));
            }
            let vault_id = request
                .get("vault_id")
                .and_then(Value::as_str)
                .map(str::to_string);
            let favorites_only = request
                .get("favorites_only")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let kind_filter = request
                .get("kind")
                .and_then(Value::as_str)
                .map(str::to_string);
            let mut all_out = Vec::new();
            if let Some(raw) = vault_id.as_deref().filter(|value| !value.is_empty()) {
                let vid = parse_uuid(raw)?;
                if !vault_allowed(vid, vault_ids.as_ref()) {
                    return Ok(json!({ "items": [] }));
                }
                let acc_id = match scope {
                    Some(id) => id.to_owned(),
                    None => find_account_for_vault(state, vid)?,
                };
                let (items, autofill_vaults) = with_account_store(state, &acc_id, |store| {
                    Ok((ui(store.list_items(vid))?, autofill_only_vault_set(store)))
                })?;
                let (acc_name, acc_color) = account_meta(state, &acc_id);
                let filtered: Vec<Item> = items
                    .into_iter()
                    .filter(|item| vault_allowed(item.vault_id, vault_ids.as_ref()))
                    .filter(|item| !favorites_only || item.favorite)
                    .filter(|item| match kind_filter.as_deref() {
                        Some(raw) if !raw.is_empty() => ItemKind::parse(raw)
                            .is_some_and(|expected| item.kind == expected),
                        _ => true,
                    })
                    .collect();
                all_out.extend(items_public_with_policy(
                    &filtered,
                    &acc_id,
                    &acc_name,
                    &acc_color,
                    force_autofill_only,
                    &autofill_vaults,
                ));
            } else {
                for acc_id in target_unlocked_account_ids(state, scope) {
                    let (acc_name, acc_color) = account_meta(state, &acc_id);
                    let (items, autofill_vaults) =
                        with_account_store(state, &acc_id, |store| {
                            Ok((ui(store.list_all_items())?, autofill_only_vault_set(store)))
                        })?;
                    let filtered: Vec<Item> = items
                        .into_iter()
                        .filter(|item| vault_allowed(item.vault_id, vault_ids.as_ref()))
                        .filter(|item| !favorites_only || item.favorite)
                        .filter(|item| match kind_filter.as_deref() {
                            Some(raw) if !raw.is_empty() => ItemKind::parse(raw)
                                .is_some_and(|expected| item.kind == expected),
                            _ => true,
                        })
                        .collect();
                    all_out.extend(items_public_with_policy(
                        &filtered,
                        &acc_id,
                        &acc_name,
                        &acc_color,
                        force_autofill_only,
                        &autofill_vaults,
                    ));
                }
            }
            Ok(json!({ "items": all_out }))
        }
        "autofill_profiles" => {
            if force_autofill_only {
                return Ok(json!({ "identities": [], "cards": [] }));
            }
            // Skip excluded vaults before decryption. One inaccessible vault must not
            // discard the cards already read from the rest of this account.
            let mut profiles = Vec::new();
            let mut unavailable = false;
            let unlocked = target_unlocked_account_ids(state, scope);
            for acc_id in &unlocked {
                let read = with_account_store(state, acc_id, |store| {
                    for vault in ui(store.list_vaults())? {
                        if !vault.role.can_reveal_secret() || !vault_allowed(vault.id, vault_ids.as_ref()) {
                            continue;
                        }
                        match store.list_items(vault.id) {
                            Ok(items) => profiles.extend(items.into_iter().filter(|item| {
                                matches!(item.kind, ItemKind::Card | ItemKind::Identity)
                            })),
                            Err(_) => unavailable = true,
                        }
                    }
                    Ok(())
                });
                unavailable |= read.is_err();
            }
            let mut response = autofill_profiles_json(&profiles, vault_ids.as_ref());
            response["accounts_opening"] = json!(account_link::is_opening_others());
            response["profiles_unavailable"] = json!(unavailable);
            response["has_locked_accounts"] = json!(current_settings.accounts.iter().any(|account| {
                scope.is_none_or(|id| id == account.id) && !unlocked.contains(&account.id)
            }));
            Ok(response)
        }
        "search" => {
            if force_autofill_only {
                return Ok(json!({ "items": [] }));
            }
            let query = request
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let mut all = Vec::new();
            for acc_id in target_unlocked_account_ids(state, scope) {
                let (acc_name, acc_color) = account_meta(state, &acc_id);
                let items = with_account_store(state, &acc_id, |store| {
                    let af = autofill_only_vault_set(store);
                    search_items_with_policy(
                        store,
                        &query,
                        &SearchPolicy {
                            allowed_vaults: vault_ids.as_ref(),
                            account_id: &acc_id,
                            account_name: &acc_name,
                            account_color: &acc_color,
                            force_autofill_only,
                            autofill_vaults: &af,
                        },
                    )
                })?;
                all.extend(items);
            }
            Ok(json!({ "items": all }))
        }
        "matches" => {
            let url = request
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let mut all = Vec::new();
            for acc_id in target_unlocked_account_ids(state, scope) {
                let (acc_name, acc_color) = account_meta(state, &acc_id);
                let matches = with_account_store(state, &acc_id, |store| {
                    let af = autofill_only_vault_set(store);
                    match_items_by_url_with_policy(
                        store,
                        &url,
                        include_login_email,
                        &SearchPolicy {
                            allowed_vaults: vault_ids.as_ref(),
                            account_id: &acc_id,
                            account_name: &acc_name,
                            account_color: &acc_color,
                            force_autofill_only,
                            autofill_vaults: &af,
                        },
                    )
                })?;
                all.extend(matches);
            }
            // Accounts still locked (one needing its own two-factor code, say): the extension
            // says so instead of claiming nothing matches this site.
            let unlocked = target_unlocked_account_ids(state, scope);
            let locked_accounts: Vec<String> = current_settings
                .accounts
                .iter()
                .filter(|account| !unlocked.contains(&account.id))
                .map(|account| account.name.clone())
                .collect();
            Ok(json!({
                "matches": all,
                "locked_accounts": locked_accounts,
                "accounts_opening": account_link::is_opening_others(),
                "browser_show_badge": current_settings.browser_show_badge,
            }))
        }
        "autofill_fill" => {
            let item_id = request.get("item_id").and_then(Value::as_str).unwrap_or("");
            let tab_url = request
                .get("tab_url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if tab_url.is_empty() {
                return Err("URL d'onglet requise pour le remplissage sécurisé".into());
            }
            let item_uuid = parse_uuid(item_id)?;
            let (account, item, is_af_only) = with_scoped_item_store(state, scope, item_uuid, |acc_id, store| {
                let found = ui(store.get_item(item_uuid))?;
                if !vault_allowed(found.vault_id, vault_ids.as_ref()) {
                    return Err("accès refusé : coffre non autorisé pour ce navigateur".into());
                }
                if found.kind != ItemKind::Login {
                    return Err("Le remplissage de connexion nécessite un identifiant.".into());
                }
                let domain_hits = ui(store.search_by_domain(tab_url))?;
                if !domain_hits.iter().any(|hit| hit.id == found.id) {
                    return Err(
                        "remplissage refusé : cet identifiant ne correspond pas au domaine actif"
                            .into(),
                    );
                }
                let role_af = store
                    .vault_role(found.vault_id)
                    .map(|role| !role.can_reveal_secret())
                    .unwrap_or(true);
                Ok((acc_id.to_string(), found, force_autofill_only || role_af))
            })?;
            let totp = item.totp_uri.as_ref().and_then(|uri| totp_now(uri).ok());
            let effective_pw = effective_login_password(&item);
            if !is_mcp {
                let _ = with_account_store(state, &account, |store| {
                    ui(store.record_activity("browser_fill", &item.title, "", Some(item.id), Some(item.vault_id)))
                });
            }
            let mut response = json!({
                "item_id": item.id,
                "title": item.title,
                "username": item.username,
                "password": effective_pw,
                "has_passkey": !item.passkeys.is_empty(),
                "totp": totp.as_ref().map(|code| code.code.clone()),
                "totp_seconds": totp.as_ref().map(|code| code.seconds_remaining),
                "autofill_only": is_af_only,
                "hide_page_eye": is_af_only && hide_page_eye,
            });
            if include_login_email {
                response["login_email"] = json!(login_email(&item));
            }
            Ok(response)
        }
        "reveal" | "totp" => {
            let item_id = request.get("item_id").and_then(Value::as_str).unwrap_or("");
            let id = parse_uuid(item_id)?;
            let (acc_id, item, is_af_only) = with_scoped_item_store(state, scope, id, |acc_id, store| {
                let found = ui(store.get_item(id))?;
                if !vault_allowed(found.vault_id, vault_ids.as_ref()) {
                    return Err("accès refusé : coffre non autorisé pour ce navigateur".into());
                }
                let role_af = store
                    .vault_role(found.vault_id)
                    .map(|role| !role.can_reveal_secret())
                    .unwrap_or(true);
                Ok((acc_id.to_string(), found, force_autofill_only || role_af))
            })?;
            // The browser's autofill-only response may include a code for filling.
            // Never forward that response to an agent, even for a whole-item read.
            let disclosure = if is_mcp {
                if is_af_only { return Err("Coffre en remplissage seul.".into()); }
                Some(access.reveal(&item, cmd == "totp")?)
            } else {
                None
            };
            // Attribute only successful reads to the account that served the request.
            let record_read = |action: &str| {
                let limits = state.agent_limits();
                with_account_store(state, &acc_id, |store| state.record_agent_read(&acc_id, store, action, &item, limits))
            };
            if cmd == "totp" {
                let uri = item.totp_uri.as_deref().ok_or("code 2FA absent")?;
                let code = ui(totp_now(uri))?;
                if is_mcp {
                    record_read("two-factor code read by an agent")?;
                } else {
                    let _ = with_account_store(state, &acc_id, |store| {
                        ui(store.record_activity("browser_totp", &item.title, "", Some(id), Some(item.vault_id)))
                    });
                }
                Ok(json!({ "code": code.code, "seconds_remaining": code.seconds_remaining }))
            } else {
                let (acc_name, acc_color) = account_meta(state, &acc_id);
                if is_af_only {
                    item_redacted_for(&item, &acc_id, &acc_name, &acc_color)
                } else if let Some(disclosure) = disclosure {
                    let response = disclosure.filter(item_for_agent(&item, &acc_id, &acc_name, &acc_color)?);
                    record_read("item read by an agent")?;
                    Ok(response)
                } else {
                    let response = item_secret_for(&item, &acc_id, &acc_name, &acc_color)?;
                    let _ = with_account_store(state, &acc_id, |store| {
                        ui(store.record_activity("browser_read", &item.title, "", Some(id), Some(item.vault_id)))
                    });
                    Ok(response)
                }
            }
        }
        "save" => {
            if force_autofill_only {
                return Err("enregistrement désactivé en mode Remplissage seul".into());
            }
            let existing_item_id = request
                .get("item_id")
                .and_then(Value::as_str)
                .filter(|raw| !raw.is_empty())
                .map(parse_uuid)
                .transpose()?;
            let requested_vault_id = request
                .get("vault_id")
                .and_then(Value::as_str)
                .filter(|raw| !raw.is_empty())
                .map(parse_uuid)
                .transpose()?;
            if let Some(vid) = requested_vault_id
                && !vault_allowed(vid, vault_ids.as_ref())
            {
                return Err("coffre non autorisé pour ce navigateur".into());
            }
            // The same shared vault may have different rights in each account.
            let save_scope = scope.filter(|_| !is_mcp &&
                (request["recovery_codes"].is_array() || request["kind"] == "login"));
            let target_acc_id = if let Some(account) = save_scope {
                if requested_vault_id.is_none() {
                    return Err("Missing destination vault".into());
                }
                account.to_owned()
            } else if let Some(item_uuid) = existing_item_id {
                find_account_for_item(state, item_uuid)?
            } else if let Some(vid) = requested_vault_id {
                find_account_for_vault(state, vid)?
            } else {
                resolve_account_id(state, None)
            };
            with_account_store_mut(state, &target_acc_id, |store| {
                if save_scope.is_some() && !ui(store.list_vaults())?.iter().any(|vault| {
                    Some(vault.id) == requested_vault_id && vault.access.browser && vault.role.can_write()
                }) {
                    return Err("Destination unavailable".into());
                }
                let existing = match existing_item_id {
                    Some(item_uuid) => {
                        let found = ui(store.get_item(item_uuid))?;
                        if save_scope.is_some()
                            && (Some(found.vault_id) != requested_vault_id
                                || found.archived || found.purged || found.kind != ItemKind::Login)
                        {
                            return Err("Save destination changed".into());
                        }
                        if !vault_allowed(found.vault_id, vault_ids.as_ref()) {
                            return Err("coffre non autorisé pour ce navigateur".into());
                        }
                        Some(found)
                    }
                    None => None,
                };
                let vault_id = match requested_vault_id {
                    Some(vid) => vid,
                    None => match existing.as_ref() {
                        Some(item) => item.vault_id,
                        None => ui(store.ensure_personal_vault())?,
                    },
                };
                if !vault_allowed(vault_id, vault_ids.as_ref()) {
                    return Err("coffre non autorisé pour ce navigateur".into());
                }
                let kind = request
                    .get("kind")
                    .and_then(Value::as_str)
                    .and_then(ItemKind::parse)
                    .or_else(|| existing.as_ref().map(|item| item.kind))
                    .unwrap_or(ItemKind::Login);

                let title = request
                    .get("title")
                    .and_then(Value::as_str)
                    .filter(|value| !value.trim().is_empty())
                    .map(str::to_string)
                    .or_else(|| existing.as_ref().map(|item| item.title.clone()))
                    .unwrap_or_else(|| "Site".to_string());

                let urls = if let Some(url) = request
                    .get("url")
                    .and_then(Value::as_str)
                    .filter(|value| !value.trim().is_empty())
                {
                    let cleaned = vault_core::clean_login_url(url);
                    let cleaned_host = vault_core::normalize_host(&cleaned);
                    let mut list = existing
                        .as_ref()
                        .map(|item| item.urls.clone())
                        .unwrap_or_default();
                    let already_covered = list.iter().any(|u| {
                        u == &cleaned
                            || (cleaned_host.is_some()
                                && vault_core::normalize_host(u) == cleaned_host)
                    });
                    if !cleaned.is_empty() && !already_covered {
                        list.push(cleaned);
                    }
                    list
                } else {
                    existing
                        .as_ref()
                        .map(|item| item.urls.clone())
                        .unwrap_or_default()
                };

                let existing_username = existing
                    .as_ref()
                    .map(|item| item.username.clone())
                    .unwrap_or_default();
                let username = match request.get("username").and_then(Value::as_str) {
                    Some(candidate) => {
                        let trimmed = candidate.trim();
                        if !existing_username.trim().is_empty()
                            && (trimmed.is_empty() || is_suspicious_session_username(trimmed))
                        {
                            existing_username
                        } else {
                            trimmed.to_string()
                        }
                    }
                    None => existing_username,
                };

                let password = request
                    .get("password")
                    .and_then(Value::as_str)
                    .map(|value| Zeroizing::new(value.to_string()))
                    .or_else(|| existing.as_ref().map(|item| item.password.clone()))
                    .unwrap_or_else(|| Zeroizing::new(String::new()));

                let notes = request
                    .get("notes")
                    .and_then(Value::as_str)
                    .map(|value| Zeroizing::new(value.to_string()))
                    .or_else(|| existing.as_ref().map(|item| item.notes.clone()))
                    .unwrap_or_else(|| Zeroizing::new(String::new()));

                let mut custom_fields = match request.get("custom_fields").and_then(Value::as_array)
                {
                    Some(entries) => entries
                        .iter()
                        .filter_map(|entry| {
                            let name = entry.get("name").and_then(Value::as_str)?.trim();
                            if name.is_empty() {
                                return None;
                            }
                            let value = entry.get("value").and_then(Value::as_str).unwrap_or("");
                            let field_kind = entry
                                .get("kind")
                                .and_then(Value::as_str)
                                .unwrap_or("text")
                                .to_string();
                            let section = entry
                                .get("section")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            Some(CustomField {
                                name: name.to_string(),
                                value: Zeroizing::new(value.to_string()),
                                kind: field_kind,
                                section,
                            })
                        })
                        .collect(),
                    None => existing
                        .as_ref()
                        .map(|item| item.custom_fields.clone())
                        .unwrap_or_default(),
                };

                if let Some(raw_codes) = request.get("recovery_codes").and_then(Value::as_array) {
                    let mut normalized_codes: Vec<Value> = Vec::new();
                    let mut seen: HashSet<String> = HashSet::new();
                    for entry in raw_codes {
                        let (code_str, used) = if let Some(s) = entry.as_str() {
                            (s.trim().to_string(), false)
                        } else if let Some(obj) = entry.as_object() {
                            let c = obj
                                .get("code")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .trim()
                                .to_string();
                            let u = obj.get("used").and_then(Value::as_bool).unwrap_or(false);
                            (c, u)
                        } else {
                            continue;
                        };
                        if code_str.is_empty() || !seen.insert(code_str.clone()) {
                            continue;
                        }
                        normalized_codes.push(json!({ "code": code_str, "used": used }));
                    }
                    custom_fields.retain(|f| f.kind != "recovery_codes");
                    if !normalized_codes.is_empty() {
                        let serialized = serde_json::to_string(&normalized_codes)
                            .map_err(|err| err.to_string())?;
                        custom_fields.push(CustomField {
                            name: "Codes de secours 2FA".to_string(),
                            value: Zeroizing::new(serialized),
                            kind: "recovery_codes".to_string(),
                            section: "Sécurité".to_string(),
                        });
                    }
                }

                let totp_uri = if request.get("clear_totp").and_then(Value::as_bool) == Some(true) {
                    None
                } else {
                    match request
                        .get("totp_uri")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                    {
                        Some(raw) => {
                            let normalized = normalize_totp_uri(raw, &title, &username)?;
                            Some(Zeroizing::new(normalized))
                        }
                        None => existing.as_ref().and_then(|item| item.totp_uri.clone()),
                    }
                };

                let draft = ItemDraft {
                    id: existing.as_ref().map(|item| item.id),
                    kind,
                    title,
                    urls,
                    username,
                    password,
                    totp_uri,
                    notes,
                    custom_fields,
                    tags: existing
                        .as_ref()
                        .map(|item| item.tags.clone())
                        .unwrap_or_default(),
                    favorite: existing.as_ref().is_some_and(|item| item.favorite),
                    attachments: existing
                        .as_ref()
                        .map(|item| item.attachments.clone())
                        .unwrap_or_default(),
                    passkeys: existing
                        .as_ref()
                        .map(|item| item.passkeys.clone())
                        .unwrap_or_default(),
                };
                let saved = ui(store.with_origin(writer, |store| store.put_item(vault_id, draft)))?;
                let totp = saved.totp_uri.as_deref().and_then(|uri| totp_now(uri).ok());
                Ok(json!({
                    "account_id": target_acc_id,
                    "vault_id": saved.vault_id,
                    "item_id": saved.id,
                    "updated": existing.is_some(),
                    "totp": totp.as_ref().map(|c| c.code.clone()),
                    "totp_seconds": totp.as_ref().map(|c| c.seconds_remaining),
                }))
            })
        }
        "set_favorite" => {
            if force_autofill_only {
                return Err("modification désactivée en mode Remplissage seul".into());
            }
            let item_id = parse_uuid(
                request
                    .get("item_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
            )?;
            let favorite = request
                .get("favorite")
                .and_then(Value::as_bool)
                .ok_or_else(|| "paramètre favorite manquant".to_string())?;
            with_item_store_mut(state, item_id, |store| {
                let existing = ui(store.get_item(item_id))?;
                if !vault_allowed(existing.vault_id, vault_ids.as_ref()) {
                    return Err("coffre non autorisé pour ce navigateur".into());
                }
                let item = ui(store.with_origin(writer, |store| store.set_favorite(item_id, favorite)))?;
                Ok(json!({ "item_id": item.id, "favorite": item.favorite }))
            })
        }
        "archive_item" => {
            if force_autofill_only {
                return Err("modification désactivée en mode Remplissage seul".into());
            }
            let item_id = parse_uuid(
                request
                    .get("item_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
            )?;
            let archived = request
                .get("archived")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            with_item_store_mut(state, item_id, |store| {
                let existing = ui(store.get_item(item_id))?;
                if !vault_allowed(existing.vault_id, vault_ids.as_ref()) {
                    return Err("coffre non autorisé pour ce navigateur".into());
                }
                let item = ui(store.with_origin(writer, |store| store.archive_item(item_id, archived)))?;
                Ok(json!({ "item_id": item.id, "archived": item.archived }))
            })
        }
        "delete_item" => {
            if force_autofill_only {
                return Err("suppression désactivée en mode Remplissage seul".into());
            }
            let item_id = parse_uuid(
                request
                    .get("item_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
            )?;
            with_item_store_mut(state, item_id, |store| {
                let existing = ui(store.get_item(item_id))?;
                if !vault_allowed(existing.vault_id, vault_ids.as_ref()) {
                    return Err("coffre non autorisé pour ce navigateur".into());
                }
                ui(store.with_origin(writer, |store| store.delete_item(item_id)))?;
                Ok(json!({ "item_id": item_id, "deleted": true }))
            })
        }
        "passkey_list" => {
            if is_mcp {
                return Err("passkeys réservées au navigateur".into());
            }
            let rp_id = request
                .get("rp_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim();
            if rp_id.is_empty() {
                return Err("rp_id requis".into());
            }
            let allow_ids: Vec<String> = request
                .get("allow_credential_ids")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let account_ids = target_unlocked_account_ids(state, scope);
            if account_ids.is_empty() {
                return Err("coffre verrouillé".into());
            }
            // The native provider may have just saved a passkey, without a new unlock.
            if account_ids.contains(&resolve_account_id(state, None)) {
                import_pending_macos_passkeys(state);
            }
            let sessions = state.sessions.lock().unwrap_or_else(|err| err.into_inner());
            let mut results = Vec::new();
            for acc_id in account_ids {
                let Some(session) = sessions.get(&acc_id) else {
                    continue;
                };
                let (acc_name, acc_color) = account_meta(state, &acc_id);
                let store = session
                    .node
                    .store()
                    .lock()
                    .unwrap_or_else(|err| err.into_inner());
                let hits = ui(store.find_passkeys_for_rp(rp_id, &allow_ids))?;
                for (item, pk) in hits {
                    if !vault_allowed(item.vault_id, vault_ids.as_ref()) {
                        continue;
                    }
                    results.push(json!({
                        "account_id": acc_id,
                        "account_name": acc_name,
                        "account_color": acc_color,
                        "item_id": item.id,
                        "vault_id": item.vault_id,
                        "title": item.title,
                        "rp_id": pk.rp_id,
                        "rp_name": pk.rp_name,
                        "user_name": pk.user_name,
                        "user_display_name": pk.user_display_name,
                        "credential_id": pk.credential_id,
                        "user_handle_b64": pk.user_handle_b64,
                        "created_at_unix": pk.created_at_unix,
                    }));
                }
            }
            Ok(json!({ "passkeys": results }))
        }
        "passkey_create" | "passkey_register" => {
            if is_mcp {
                return Err("passkeys réservées au navigateur".into());
            }
            if force_autofill_only {
                return Err("enregistrement désactivé en mode Remplissage seul".into());
            }
            let rp_id = request
                .get("rp_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string();
            let rp_name = request
                .get("rp_name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string();
            let user_name = request
                .get("user_name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string();
            let user_display_name = request
                .get("user_display_name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string();
            let user_handle_b64 = request
                .get("user_handle_b64")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string();
            let challenge_b64 = request
                .get("challenge_b64")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string();
            let origin = request
                .get("origin")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string();
            let client_data_hash_b64 = request
                .get("client_data_hash_b64")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.trim().to_string());
            let exclude_credential_ids: Vec<String> = request
                .get("exclude_credential_ids")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();

            let requested_item_id = request
                .get("item_id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(parse_uuid)
                .transpose()?;
            let requested_vault_id = request
                .get("vault_id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(parse_uuid)
                .transpose()?;
            let email = request["email"].as_str().map(str::trim)
                .filter(|address| is_plausible_email(address)).map(str::to_owned);
            let create_new = cmd == "passkey_register" && request["new_item"].as_bool() == Some(true);
            if cmd == "passkey_register"
                && (requested_vault_id.is_none() || create_new == requested_item_id.is_some())
            {
                return Err("invalid passkey destination".into());
            }
            if let Some(vid) = requested_vault_id
                && !vault_allowed(vid, vault_ids.as_ref())
            {
                return Err("coffre non autorisé pour ce navigateur".into());
            }
            let requested_acc_id = request
                .get("account_id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty());

            let target_acc_id = if let Some(account) = scope {
                account.to_owned()
            } else if let Some(item_uuid) = requested_item_id {
                find_account_for_item(state, item_uuid)?
            } else if let Some(vid) = requested_vault_id {
                find_account_for_vault(state, vid)?
            } else {
                resolve_account_id(state, requested_acc_id)
            };

            let req = PasskeyCreateRequest {
                user_verified,
                rp_id,
                rp_name,
                user_name,
                user_display_name,
                user_handle_b64,
                challenge_b64,
                origin,
                client_data_hash_b64,
                exclude_credential_ids,
            };

            with_account_store_mut(state, &target_acc_id, |store| {
                if let Some(item_uuid) = requested_item_id {
                    let item = ui(store.get_item(item_uuid))?;
                    if !vault_allowed(item.vault_id, vault_ids.as_ref()) {
                        return Err("coffre non autorisé pour cette extension".into());
                    }
                }
                let effective_vault_id = match requested_vault_id {
                    Some(vid) => Some(vid),
                    None => match vault_ids.as_ref() {
                        Some(allowed) => store
                            .list_vaults()
                            .map_err(|e| e.to_string())?
                            .into_iter()
                            .find(|v| allowed.contains(&v.id) && v.role.can_write())
                            .map(|v| v.id),
                        None => None,
                    },
                };
                if vault_ids.is_some() && requested_item_id.is_none() && effective_vault_id.is_none()
                {
                    return Err("aucun coffre inscriptible autorisé pour ce navigateur".into());
                }
                let (saved_item, passkey, output) = if create_new {
                    let vault = requested_vault_id.ok_or("coffre requis")?;
                    ui(store.with_origin(writer, |store| store.create_passkey_in_new_login(vault, req, email)))?
                } else {
                    ui(store.with_origin(writer, |store| {
                        store.create_passkey_and_save(effective_vault_id, requested_item_id, req)
                    }))?
                };
                Ok(json!({
                    "account_id": target_acc_id,
                    "item_id": saved_item.id,
                    "vault_id": saved_item.vault_id,
                    "title": saved_item.title,
                    "rp_id": passkey.rp_id,
                    "user_name": passkey.user_name,
                    "credential_id_b64": output.credential_id_b64,
                    "attestation_object_b64": output.attestation_object_b64,
                    "authenticator_data_b64": output.authenticator_data_b64,
                    "public_key_spki_b64": output.public_key_spki_b64,
                    "public_key_algorithm": output.public_key_algorithm,
                    "client_data_json_b64": output.client_data_json_b64,
                }))
            })
            .inspect(|_| {
                sync_macos_autofill_from_sessions(state);
            })
        }
        "passkey_assert" | "passkey_sign" => {
            if is_mcp {
                return Err("passkeys réservées au navigateur".into());
            }
            let item_id = parse_uuid(
                request
                    .get("item_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
            )?;
            let credential_id = request
                .get("credential_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string();
            let rp_id = request
                .get("rp_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string();
            let challenge_b64 = request
                .get("challenge_b64")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string();
            let origin = request
                .get("origin")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string();
            let client_data_hash_b64 = request
                .get("client_data_hash_b64")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.trim().to_string());

            let req = PasskeyAssertRequest {
                user_verified,
                rp_id,
                challenge_b64,
                origin,
                client_data_hash_b64,
            };

            let account = match scope {
                Some(id) => id.to_owned(),
                None => find_account_for_item(state, item_id)?,
            };
            with_account_store_mut(state, &account, |store| {
                let existing = ui(store.get_item(item_id))?;
                if !vault_allowed(existing.vault_id, vault_ids.as_ref()) {
                    return Err("coffre non autorisé pour ce navigateur".into());
                }
                let output = ui(store.with_origin(writer, |store| store.sign_passkey_assertion(item_id, &credential_id, req)))?;
                let _ = store.record_activity("passkey_sign", &existing.title, "", Some(item_id), Some(existing.vault_id));
                Ok(json!({
                    "credential_id_b64": output.credential_id_b64,
                    "user_handle_b64": output.user_handle_b64,
                    "authenticator_data_b64": output.authenticator_data_b64,
                    "signature_b64": output.signature_b64,
                    "client_data_json_b64": output.client_data_json_b64,
                    "sign_count": output.sign_count,
                }))
            })
        }
        _ => Err("commande inconnue".to_string()),
    })();
    match result {
        Ok(mut value) => {
            if let Some(object) = value.as_object_mut() {
                object.insert("id".into(), id);
                object.entry("ok").or_insert(json!(true));
            }
            Ok(value)
        }
        Err(err) => Ok(json!({ "id": id, "ok": false, "error": err })),
    }
}

/// How a vault is being opened: created or not, with which unlock method, and the account's
/// two-factor code when this computer has never been shown it.
struct VaultOpening<'a> {
    create: bool,
    via_master_password: bool,
    ensure_personal: bool,
    totp_code: Option<&'a str>,
}

impl VaultOpening<'_> {
    fn recovered() -> Self {
        Self { create: false, via_master_password: true, ensure_personal: true, totp_code: None }
    }
}

// Pairing imports the account's existing authenticator. Keep the node private until
// the desktop has verified the first code. No session, browser access or autofill.
#[cfg(feature = "gpui-unlock")]
async fn pairing_node(state: &Arc<AppState>, id: &str, path: &Path, password: &str) -> Result<Node, String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    let mut store = ui(Store::create(path, password, &KdfParams::default()))?;
    store.set_app(vault_core::AppKind::Desktop);
    ui(store.set_device_id(&this_device_id()?))?;
    let peers = if state.persist_settings { account_peers_path(id) } else { path.with_extension("peers.db") };
    let mut options = NodeOptions::new(device_name(), peers);
    options.auto_sync = false;
    options.auto_backup = false;
    if state.persist_settings && state.settings.lock().unwrap_or_else(|e| e.into_inner()).remote_relay_sync {
        options.mode = SyncMode::Relay;
    }
    Node::bind(store, options).await.map_err(|err| err.to_string())
}

#[cfg(not(feature = "gpui-unlock"))]
async fn pairing_node(state: &Arc<AppState>, id: &str, path: &Path, password: &str) -> Result<Node, String> {
    open_account_vault(state, id, path, password, VaultOpening {
        create: true, via_master_password: true, ensure_personal: false, totp_code: None,
    }).await?;
    node_for_account(state, Some(id))
}

async fn open_account_vault(
    state: &Arc<AppState>,
    account_id: &str,
    path: &Path,
    password: &str,
    opening: VaultOpening<'_>,
) -> Result<Value, String> {
    open_account_vault_at(state, state.generation(), account_id, path, password, opening).await
}

async fn open_account_vault_at(
    state: &Arc<AppState>,
    generation: u64,
    account_id: &str,
    path: &Path,
    password: &str,
    opening: VaultOpening<'_>,
) -> Result<Value, String> {
    if generation != state.generation() {
        return Err("coffre verrouillé".into());
    }
    let VaultOpening { create, via_master_password, .. } = opening;
    // Legacy AddAccount and Unlock(create) have no authenticator challenge.
    if create && cfg!(feature = "gpui-unlock") {
        return Err("Utilisez l’inscription pour créer un compte avec la double authentification.".into());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    let store = match if create {
        Store::create(path, password, &KdfParams::default())
    } else {
        Store::open(path, password)
    } {
        Ok(store) => store,
        Err(err) => {
            if !create && matches!(err, vault_core::Error::BadPassword) {
                let ts = now_epoch_secs();
                let mut pending = state
                    .pending_failed_unlocks
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let list = pending.entry(account_id.to_string()).or_default();
                list.push((
                    ts,
                    "Tentative de déverrouillage refusée (mot de passe incorrect)".into(),
                ));
                if list.len() > 32 {
                    let excess = list.len() - 32;
                    list.drain(0..excess);
                }
            }
            return Err(err.to_string());
        }
    };
    let opened = bind_account_store(state, account_id, store, path, opening, generation).await;
    {
        let mut awaiting = state
            .touch_awaiting_code
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        if generation != state.generation() {
            return Err("coffre verrouillé".into());
        }
        match &opened {
            Err(err) if !via_master_password && err.as_str() == NEW_DEVICE_NEEDS_TOTP => {
                *awaiting = Some(TouchAwaitingCode {
                    account_id: account_id.to_string(),
                    path: path.to_path_buf(),
                    password: Zeroizing::new(password.to_string()),
                    at: Instant::now(),
                });
            }
            Ok(_) => *awaiting = None,
            Err(_) => {}
        }
    }
    // The Rust desktop requires a separate proof for every account, even
    // when an older installation has left a link on this device.
    if opened.is_ok() && !cfg!(feature = "gpui-unlock") {
        // One unlock opens every account of this device. Each opening derives that account's
        // key, which takes a while: the unlock answers first and the others open behind it.
        let _ = account_link::remember(state, account_id, password, generation);
        let handle = state
            .host
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone();
        match handle {
            Some(handle) => {
                account_link::will_open_others();
                let shared = Arc::clone(state);
                tokio::spawn(async move {
                    if account_link::open_others(&shared, generation).await {
                        handle.emit("vault-changed", Value::Null);
                    }
                });
            }
            None => {
                account_link::open_others(state, generation).await;
            }
        }
    }
    opened
}

/// The password Touch ID released moments ago for this vault, when the unlock only waits for
/// the new-device 2FA code.
fn touch_password_awaiting_code(
    state: &AppState,
    account_id: &str,
    path: &Path,
) -> Option<Zeroizing<String>> {
    let mut awaiting = state
        .touch_awaiting_code
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let fresh = awaiting.as_ref().is_some_and(|pending| {
        pending.at.elapsed() < TOUCH_AWAITING_CODE_TTL
            && pending.account_id == account_id
            && pending.path == path
    });
    if !fresh {
        *awaiting = None;
        return None;
    }
    awaiting.as_ref().map(|pending| pending.password.clone())
}

async fn bind_account_store(
    state: &AppState,
    account_id: &str,
    mut store: Store,
    path: &Path,
    opening: VaultOpening<'_>,
    generation: u64,
) -> Result<Value, String> {
    let VaultOpening { via_master_password, ensure_personal, totp_code, .. } = opening;
    store.set_app(vault_core::AppKind::Desktop);
    store
        .set_device_id(&this_device_id()?)
        .map_err(|err| err.to_string())?;
    let needs_code = ui(store.needs_totp_on_this_device())?;
    // Only the GPUI login screen can enroll or verify the first factor pair.
    #[cfg(feature = "gpui-unlock")]
    if !device::login_seen(path) || ui(store.has_account_totp())?.is_none() || needs_code {
        return Err(FIRST_LOGIN_REQUIRED.into());
    }
    if needs_code {
        let code = totp_code
            .map(str::trim)
            .filter(|code| !code.is_empty())
            .ok_or_else(|| NEW_DEVICE_NEEDS_TOTP.to_string())?;
        check_totp_guard_rate_limit(state, account_id)?;
        if !ui(store.confirm_device_with_totp(code))? {
            record_totp_guard_failure(state, account_id);
            return Err("Code 2FA incorrect ou déjà utilisé.".into());
        }
        clear_totp_guard_failures(state, account_id);
        let _ = store.record_activity(
            "device_confirmed",
            "Nouvel appareil confirmé",
            &format!("{} confirmé avec le code 2FA du compte", device_name()),
            None,
            None,
        );
    }
    if ensure_personal {
        store
            .ensure_personal_vault()
            .map_err(|err| err.to_string())?;
    }
    let _ = store.purge_expired_trash(30 * 86_400);
    {
        let pending_fails = state
            .pending_failed_unlocks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(account_id);
        if let Some(fails) = pending_fails {
            for (ts, detail) in fails {
                let _ = store.record_activity_at(
                    ts.saturating_mul(1000),
                    "unlock_failed",
                    "Échec de déverrouillage",
                    &detail,
                    None,
                    None,
                );
            }
        }
        let method = if via_master_password {
            "Mot de passe"
        } else if account_link::is_resuming() {
            "Rouvert après une mise à jour de LocalVault"
        } else if account_link::is_opening_linked(account_id) {
            "Ouvert avec un autre compte de cet appareil"
        } else {
            "Touch ID"
        };
        let _ = store.record_activity("unlock", "Coffre déverrouillé", method, None, None);
    }
    let (remote_relay_sync, lan_auto_sync, sync_folder_path, auto_backup_enabled) = {
        let s = state.settings.lock().unwrap_or_else(|err| err.into_inner());
        (
            s.remote_relay_sync,
            s.labs_lan_auto_sync,
            s.sync_folder_for_account(account_id),
            s.auto_backup_enabled,
        )
    };
    let peers_path = if state.persist_settings {
        account_peers_path(account_id)
    } else {
        path.with_extension("peers.db")
    };
    let mut options = NodeOptions::new(device_name(), peers_path);
    options.auto_backup = auto_backup_enabled;
    if state.persist_settings {
        options.local_backup_dir = options.peer_db.parent().map(PathBuf::from);
    }
    if state.persist_settings && !sync_folder_path.trim().is_empty() {
        options.sync_folder = Some(PathBuf::from(sync_folder_path.trim()));
    }
    options.auto_sync = state.persist_settings
        && (lan_auto_sync || remote_relay_sync || options.sync_folder.is_some());
    options.mode = if state.persist_settings && remote_relay_sync {
        SyncMode::Relay
    } else {
        SyncMode::LocalOnly
    };
    let node = Node::bind(store, options)
        .await
        .map_err(|err| err.to_string())?;
    let mut rx = node.subscribe_changes();
    let emit_handle = state
        .host
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clone();
    if let Some(handle) = emit_handle {
        tokio::spawn(async move {
            while rx.changed().await.is_ok() {
                let rev = *rx.borrow();
                handle.emit("vault-changed", json!(rev));
            }
        });
    }
    keep_session(state, account_id, node, path, via_master_password, generation).await?;
    if via_master_password {
        let now = now_epoch_secs();
        let mut current = state.settings.lock().unwrap_or_else(|err| err.into_inner());
        current.last_master_unlock_epoch = now;
        if state.persist_settings {
            let _ = current.save();
        }
    }
    touch(state);
    refresh_app_menu(state);
    sync_macos_autofill_from_sessions(state);
    agent_open::after_unlock(state, account_id);
    Ok(status(state))
}

fn import_pending_macos_passkeys(state: &AppState) {
    state.collect_pending_macos_passkeys(&resolve_account_id(state, None));
}

fn import_pending_for_account(state: &AppState, account_id: &str) {
    // Serialize browser lookups, window activations and macOS sync.
    static IMPORT: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = IMPORT.lock().unwrap_or_else(|err| err.into_inner());
    if let Some(pending_cxf) = macos::peek_pending_macos_passkeys() {
        let pending_cxf = Zeroizing::new(pending_cxf);
        if let Ok(stored) = apply_provider_batch(state, account_id, &pending_cxf)
            && !stored.is_empty()
        {
            macos::acknowledge_macos_passkeys(&stored);
        }
    }
}

fn apply_provider_batch(state: &AppState, account_id: &str, pending_cxf: &str) -> Result<Vec<(String, String)>, String> {
    with_account_store_mut(state, account_id, |store| {
        store.import_provider_passkeys(pending_cxf).map_err(|err| err.to_string())
    })
}

fn sync_macos_autofill_from_sessions(state: &AppState) -> usize {
    if !macos::macos_autofill_available() {
        return 0;
    }
    import_pending_macos_passkeys(state);

    // Collect all active login entries + passkeys across unlocked sessions
    let account_ids = ordered_unlocked_account_ids(state);
    if account_ids.is_empty() {
        return 0;
    }
    let sessions = state.sessions.lock().unwrap_or_else(|err| err.into_inner());
    let mut entries = Vec::new();
    let mut passkeys = Vec::new();
    for acc_id in account_ids {
        let Some(session) = sessions.get(&acc_id) else {
            continue;
        };
        let store = session
            .node
            .store()
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        let Ok(vaults) = store.list_vaults() else {
            continue;
        };
        for vault in vaults {
            let Ok(items) = store.list_items(vault.id) else {
                continue;
            };
            for item in items {
                if item.archived {
                    continue;
                }
                let effective_pw = effective_login_password(&item);
                if !effective_pw.is_empty() || item.totp_uri.is_some() {
                    let domains: Vec<String> = item
                        .urls
                        .iter()
                        .filter_map(|u| vault_core::normalize_host(u))
                        .collect();
                    if domains.is_empty() {
                        entries.push(json!({
                            "id": item.id.to_string(),
                            "title": item.title,
                            "domain": "",
                            "username": item.username,
                            "password": effective_pw,
                            "totp_secret": item.totp_uri.as_ref().map(|t| t.as_str()),
                        }));
                    } else {
                        for domain in domains {
                            entries.push(json!({
                                "id": item.id.to_string(),
                                "title": item.title,
                                "domain": domain,
                                "username": item.username,
                                "password": effective_pw,
                                "totp_secret": item.totp_uri.as_ref().map(|t| t.as_str()),
                            }));
                        }
                    }
                }
                for pk in &item.passkeys {
                    if pk.credential_id.is_empty()
                        || pk.rp_id.is_empty()
                        || pk.private_key_pkcs8_b64.trim().is_empty()
                    {
                        continue;
                    }
                    passkeys.push(json!({
                        "item_id": item.id.to_string(),
                        "title": item.title,
                        "credential_id": pk.credential_id,
                        "rp_id": pk.rp_id,
                        "rp_name": pk.rp_name,
                        "user_name": pk.user_name,
                        "user_display_name": pk.user_display_name,
                        "user_handle_b64": pk.user_handle_b64,
                        "private_key_pkcs8_b64": pk.private_key_pkcs8_b64.as_str(),
                        "sign_count": pk.sign_count,
                        "created_at_unix": pk.created_at_unix,
                    }));
                }
            }
        }
    }
    drop(sessions);

    let total = entries.len() + passkeys.len();
    let payload = json!({
        "entries": entries,
        "passkeys": passkeys,
    })
    .to_string();
    macos::sync_macos_autofill(payload);
    total
}

pub async fn lock_account(state: &AppState, account_id: Option<&str>) {
    state.cancel_openings();
    match account_id.filter(|s| !s.is_empty()) {
        Some(acc_id) => {
            agent_open::refresh_account(state, acc_id);
            let taken = state
                .sessions
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .remove(acc_id);
            if let Some(session) = taken {
                session.node.shutdown().await;
            }
            if state
                .sessions
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .is_empty()
            {
                account_link::forget_secret();
                state
                    .breached_counts
                    .lock()
                    .unwrap_or_else(|err| err.into_inner())
                    .clear();
                state
                    .keep_awake
                    .lock()
                    .unwrap_or_else(|err| err.into_inner())
                    .stop();
            }
        }
        None => {
            agent_open::refresh_unlocked(state);
            account_link::forget_secret();
            state
                .breached_counts
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .clear();
            state
                .keep_awake
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .stop();
            let taken: Vec<Session> = state
                .sessions
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .drain()
                .map(|(_, s)| s)
                .collect();
            for session in taken {
                session.node.shutdown().await;
            }
        }
    }
    refresh_app_menu(state);
}

fn write_private_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(0o600)
            .open(path)
            .map_err(|err| format!("enregistrement impossible : {err}"))?;
        f.write_all(bytes)
            .map_err(|err| format!("écriture impossible : {err}"))?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, bytes).map_err(|err| format!("enregistrement impossible : {err}"))
    }
}

fn csv_escape(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

fn resolve_account_path(state: &AppState, account_id: &str, explicit: Option<&str>) -> PathBuf {
    if let Some(raw) = explicit.filter(|s| !s.trim().is_empty()) {
        return PathBuf::from(raw);
    }
    let settings = state.settings.lock().unwrap_or_else(|err| err.into_inner());
    if let Some(acc) = settings.accounts.iter().find(|a| a.id == account_id)
        && !acc.db_path.is_empty()
    {
        return PathBuf::from(&acc.db_path);
    }
    if account_id == PRIMARY_ACCOUNT_ID || account_id.is_empty() {
        primary_db_path()
    } else {
        account_dir(account_id).join("vault.db")
    }
}

fn ordered_unlocked_account_ids(state: &AppState) -> Vec<String> {
    // Passkey lookups can read account metadata while holding sessions. Never
    // wait for sessions with settings held, including on the browser/MCP path.
    let mut ids: Vec<String> = state
        .settings
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .accounts
        .iter()
        .map(|acc| acc.id.clone())
        .collect();
    let sessions = state.sessions.lock().unwrap_or_else(|err| err.into_inner());
    ids.retain(|id| sessions.contains_key(id));
    for key in sessions.keys() {
        if !ids.contains(key) {
            ids.push(key.clone());
        }
    }
    ids
}

fn target_unlocked_account_ids(state: &AppState, requested: Option<&str>) -> Vec<String> {
    let unlocked = ordered_unlocked_account_ids(state);
    if let Some(req) = requested.filter(|s| !s.is_empty()) {
        if unlocked.iter().any(|id| id == req) {
            return vec![req.to_string()];
        }
        return Vec::new();
    }
    unlocked
}

fn resolve_account_id(state: &AppState, requested: Option<&str>) -> String {
    if let Some(id) = requested.filter(|s| !s.is_empty()) {
        return id.to_string();
    }
    if let Ok(id) = SCREEN_ACCOUNT.try_with(Clone::clone) {
        return id;
    }
    let active = state
        .settings
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .active_account_id
        .clone();
    let sessions = state.sessions.lock().unwrap_or_else(|err| err.into_inner());
    if !active.is_empty() && sessions.contains_key(&active) {
        return active;
    }
    if sessions.contains_key(PRIMARY_ACCOUNT_ID) {
        return PRIMARY_ACCOUNT_ID.to_string();
    }
    drop(sessions);
    ordered_unlocked_account_ids(state)
        .into_iter()
        .next()
        .unwrap_or_else(|| PRIMARY_ACCOUNT_ID.to_string())
}

fn account_meta(state: &AppState, account_id: &str) -> (String, String) {
    let settings = state.settings.lock().unwrap_or_else(|err| err.into_inner());
    if let Some(acc) = settings.accounts.iter().find(|a| a.id == account_id) {
        return (acc.name.clone(), acc.color.clone());
    }
    (settings.profile_name.clone(), settings.profile_color.clone())
}

fn with_account_store<T>(
    state: &AppState,
    account_id: &str,
    run: impl FnOnce(&Store) -> Result<T, String>,
) -> Result<T, String> {
    let sessions = state.sessions.lock().unwrap_or_else(|err| err.into_inner());
    let session = sessions.get(account_id).ok_or("coffre verrouillé")?;
    let store = session
        .node
        .store()
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    run(&store)
}

fn total_sync_revision(state: &AppState) -> u64 {
    let sessions = state
        .sessions
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let sum = sessions.values().fold(0u64, |acc, session| {
        acc.wrapping_add(session.node.change_revision())
    });
    (sessions.len() as u64)
        .wrapping_mul(1_000_003)
        .wrapping_add(sum)
}

// Browser creation must be anchored to a writable vault in the exact unlocked account.
fn create_account_vault(
    state: &AppState,
    account_id: &str,
    name: &str,
    kind: VaultKind,
    browser_anchor: Option<Uuid>,
) -> Result<Uuid, String> {
    let id = with_account_store_mut(state, account_id, |store| {
        if let Some(anchor) = browser_anchor {
            let vaults = ui(store.list_vaults())?;
            if !vaults.iter().any(|v| v.id == anchor && v.access.browser && v.role.can_write()) {
                return Err("Vault unavailable".into());
            }
            if vaults.iter().any(|v| v.access.browser && v.name.trim().to_lowercase() == name.to_lowercase()) {
                return Err("Duplicate vault name".into());
            }
        }
        ui(store.create_vault(name, kind))
    })?;
    let id_str = id.to_string();
    let mut settings = state.settings.lock().unwrap_or_else(|err| err.into_inner());
    let mut changed = false;
    for collection in &mut settings.collections {
        if collection.include_new_vaults && !collection.vault_ids.contains(&id_str) {
            collection.vault_ids.push(id_str.clone());
            changed = true;
        }
    }
    if changed && state.persist_settings {
        let _ = settings.save();
    }
    Ok(id)
}

fn with_account_store_mut<T>(
    state: &AppState,
    account_id: &str,
    run: impl FnOnce(&mut Store) -> Result<T, String>,
) -> Result<T, String> {
    let sessions = state.sessions.lock().unwrap_or_else(|err| err.into_inner());
    let session = sessions.get(account_id).ok_or("coffre verrouillé")?;
    let mut store = session
        .node
        .store()
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let outcome = run(&mut store);
    drop(store);
    if outcome.is_ok() {
        session.node.notify_local_change();
    }
    outcome
}

fn pending_invitation_file(state: &AppState, contents: &str) -> Result<vault_sync::InvitationFile, String> {
    let file = vault_sync::parse_invitation(contents).map_err(|err| err.to_string())?;
    let vid = parse_uuid(&file.vault_id)?;
    let pending = node_for_vault(state, vid)?.sent_invitations().map_err(|err| err.to_string())?;
    if !pending.iter().any(|row| row.token == file.token && row.vault_id == vid
        && row.email == file.email && row.role.as_str() == file.role && row.requested.is_none()) {
        return Err("Cette invitation n’est plus en attente.".into());
    }
    Ok(file)
}

/// Open a draft only on an explicit mail action or for the legacy desktop client.
fn compose_vault_invitation(
    state: &AppState,
    file: &vault_sync::InvitationFile,
    contents: &str,
    subject: String,
    body: String,
) -> Result<Value, String> {
    let file_name = invitation_file::file_name_for(&file.vault_name);
    let body = body.replace("{file}", &file_name);
    #[cfg(all(target_os = "macos", feature = "gpui-unlock", not(feature = "app-store")))]
    if let Some(result) = macos_mail_compose::courly::compose(
        &file.email, &subject, &body, Some((&file_name, contents)),
    ) {
        return Ok(match result {
            Ok(()) => json!({"composed":true, "attached":true, "file_name":file_name}),
            Err(_) => json!({"composed":false, "attached":false, "retry":true,
                "error":"Courly n’a pas confirmé l’ouverture du brouillon. Vérifiez si une fenêtre est déjà ouverte."}),
        });
    }
    let path = invitation_file::write_outgoing(&file.vault_name, &file.token, contents)?;
    let handle = state
        .host
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clone()
        .ok_or("Fenêtre LocalVault indisponible.")?;
    let composed = invitation_file::compose_email(handle.as_ref(), &file.email, &subject, &body, &path);
    // GPUI keeps the invitation and manual delivery actions visible on failure.
    #[cfg(not(feature = "gpui-unlock"))]
    if composed.is_err() {
        let _ = open_path_in_os(&path, true);
    }
    Ok(json!({
        "composed": composed.is_ok(),
        // Windows opens the message without the file: it is shown in Explorer instead.
        "attached": composed.is_ok() && !cfg!(target_os = "windows"),
        "error": composed.err(),
        "file_name": file_name,
    }))
}

/// The invitation a command names belongs to the vault whose access it confirmed.
fn require_invitation_of_vault(state: &AppState, vault_id: Uuid, token: &str) -> Result<(), String> {
    let sent = node_for_vault(state, vault_id)?
        .sent_invitations()
        .map_err(|err| err.to_string())?;
    if sent.iter().any(|invite| invite.token == token && invite.vault_id == vault_id) {
        Ok(())
    } else {
        Err("Cette invitation n'existe plus pour ce coffre.".into())
    }
}

fn require_remote_sync(state: &AppState) -> Result<(), String> {
    let on = state
        .settings
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .remote_relay_sync;
    if on {
        Ok(())
    } else {
        Err("Activez « Synchronisation à distance chiffrée » dans Réglages > Avancé, puis verrouillez et rouvrez LocalVault pour inviter ou rejoindre par e-mail.".into())
    }
}

/// The email of the account that holds a vault, shown to the person invited.
fn check_account_grant(state: &AppState, vault_id: Uuid, role: Role, all: bool) -> Result<(), String> {
    let account = find_account_for_vault(state, vault_id)?;
    settings::AccountType::load(&account).check_grant(role, all)
}

fn account_email_for_vault(state: &AppState, vault_id: Uuid) -> Result<String, String> {
    let acc_id = find_account_for_vault(state, vault_id)?;
    let settings = state.settings.lock().unwrap_or_else(|err| err.into_inner());
    let email = if acc_id == settings::PRIMARY_ACCOUNT_ID {
        settings.profile_email.clone()
    } else {
        settings
            .accounts
            .iter()
            .find(|account| account.id == acc_id)
            .map(|account| account.email.clone())
            .unwrap_or_default()
    };
    let email = email.trim().to_string();
    if email.is_empty() {
        return Err("Ajoutez votre adresse e-mail dans Réglages > Mon compte avant d'inviter.".into());
    }
    Ok(email)
}

fn find_account_for_vault(state: &AppState, vault_id: Uuid) -> Result<String, String> {
    let ids = screen_account_ids(state);
    if ids.is_empty() {
        return Err("coffre verrouillé".into());
    }
    let sessions = state.sessions.lock().unwrap_or_else(|err| err.into_inner());
    for acc_id in ids {
        if let Some(session) = sessions.get(&acc_id) {
            let store = session
                .node
                .store()
                .lock()
                .unwrap_or_else(|err| err.into_inner());
            if let Ok(vaults) = store.list_vaults()
                && vaults.iter().any(|v| v.id == vault_id)
            {
                return Ok(acc_id);
            }
        }
    }
    Err("coffre introuvable".into())
}

fn find_account_for_item(state: &AppState, item_id: Uuid) -> Result<String, String> {
    let ids = screen_account_ids(state);
    if ids.is_empty() {
        return Err("coffre verrouillé".into());
    }
    let sessions = state.sessions.lock().unwrap_or_else(|err| err.into_inner());
    for acc_id in ids {
        if let Some(session) = sessions.get(&acc_id) {
            let store = session
                .node
                .store()
                .lock()
                .unwrap_or_else(|err| err.into_inner());
            if store.get_item_any(item_id).is_ok() {
                return Ok(acc_id);
            }
        }
    }
    Err("élément introuvable".into())
}

fn with_vault_store<T>(
    state: &AppState,
    vault_id: Uuid,
    run: impl FnOnce(&str, &Store) -> Result<T, String>,
) -> Result<T, String> {
    let acc_id = find_account_for_vault(state, vault_id)?;
    with_account_store(state, &acc_id, |store| run(&acc_id, store))
}

fn with_vault_store_mut<T>(
    state: &AppState,
    vault_id: Uuid,
    run: impl FnOnce(&mut Store) -> Result<T, String>,
) -> Result<T, String> {
    let acc_id = find_account_for_vault(state, vault_id)?;
    with_account_store_mut(state, &acc_id, run)
}

fn with_vault_store_mut_tagged<T>(
    state: &AppState,
    vault_id: Uuid,
    run: impl FnOnce(&str, &mut Store) -> Result<T, String>,
) -> Result<T, String> {
    let acc_id = find_account_for_vault(state, vault_id)?;
    with_account_store_mut(state, &acc_id, |store| run(&acc_id, store))
}

fn with_scoped_item_store<T>(
    state: &AppState,
    scope: Option<&str>,
    item_id: Uuid,
    run: impl FnOnce(&str, &Store) -> Result<T, String>,
) -> Result<T, String> {
    match scope {
        Some(id) => with_account_store(state, id, |store| run(id, store)),
        None => with_item_store(state, item_id, run),
    }
}

fn with_item_store<T>(
    state: &AppState,
    item_id: Uuid,
    run: impl FnOnce(&str, &Store) -> Result<T, String>,
) -> Result<T, String> {
    let acc_id = find_account_for_item(state, item_id)?;
    with_account_store(state, &acc_id, |store| run(&acc_id, store))
}

fn with_item_store_mut<T>(
    state: &AppState,
    item_id: Uuid,
    run: impl FnOnce(&mut Store) -> Result<T, String>,
) -> Result<T, String> {
    let acc_id = find_account_for_item(state, item_id)?;
    with_account_store_mut(state, &acc_id, run)
}

fn with_item_store_mut_tagged<T>(
    state: &AppState,
    item_id: Uuid,
    run: impl FnOnce(&str, &mut Store) -> Result<T, String>,
) -> Result<T, String> {
    let acc_id = find_account_for_item(state, item_id)?;
    with_account_store_mut(state, &acc_id, |store| run(&acc_id, store))
}

fn node_for_account(state: &AppState, requested: Option<&str>) -> Result<Node, String> {
    let acc_id = resolve_account_id(state, requested);
    state
        .sessions
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .get(&acc_id)
        .map(|session| session.node.clone())
        .ok_or("coffre verrouillé".to_string())
}

fn node_for_vault(state: &AppState, vault_id: Uuid) -> Result<Node, String> {
    let acc_id = find_account_for_vault(state, vault_id)?;
    node_for_account(state, Some(&acc_id))
}

fn screen_nodes(state: &AppState) -> Vec<Node> {
    screen_account_ids(state).into_iter().filter_map(|id| state.session_node(&id)).collect()
}

fn all_unlocked_nodes(state: &AppState) -> Vec<Node> {
    let ids = ordered_unlocked_account_ids(state);
    let sessions = state.sessions.lock().unwrap_or_else(|err| err.into_inner());
    ids.into_iter()
        .filter_map(|id| sessions.get(&id).map(|s| s.node.clone()))
        .collect()
}

fn device_unlock_policy_for(state: &AppState, account_id: &str) -> DeviceUnlockPolicy {
    let settings = state
        .settings
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clone();
    let master_done = state
        .master_unlocked_this_run
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .contains(account_id);
    evaluate_device_unlock(
        &settings,
        touch::is_enabled_for(account_id),
        master_done,
        now_epoch_secs(),
    )
}

const TOTP_GUARD_MAX_ATTEMPTS: usize = 3;
const TOTP_GUARD_WINDOW: Duration = Duration::from_secs(60);

fn check_totp_guard_rate_limit(state: &AppState, account_id: &str) -> Result<(), String> {
    let now = Instant::now();
    let mut map = state
        .totp_guard_failures
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let entry = map.entry(account_id.to_string()).or_default();
    entry.retain(|t| now.saturating_duration_since(*t) < TOTP_GUARD_WINDOW);
    if entry.len() >= TOTP_GUARD_MAX_ATTEMPTS {
        return Err(
            "Trop de tentatives de code 2FA. Patientez une minute avant de réessayer.".into(),
        );
    }
    Ok(())
}

fn record_totp_guard_failure(state: &AppState, account_id: &str) {
    let now = Instant::now();
    let mut map = state
        .totp_guard_failures
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let entry = map.entry(account_id.to_string()).or_default();
    entry.retain(|t| now.saturating_duration_since(*t) < TOTP_GUARD_WINDOW);
    entry.push(now);
}

fn clear_totp_guard_failures(state: &AppState, account_id: &str) {
    let mut map = state
        .totp_guard_failures
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    map.remove(account_id);
}

fn verify_sensitive_action(
    state: &AppState,
    account_id: &str,
    current_password: &str,
    totp_code: Option<&str>,
) -> Result<(), String> {
    if current_password.is_empty() {
        return Err("Mot de passe actuel requis.".into());
    }
    let has_totp = with_account_store(state, account_id, |store| {
        if !ui(store.verify_master_password(current_password))? {
            return Err("Mot de passe actuel incorrect.".into());
        }
        Ok(ui(store.has_account_totp())?.is_some())
    })?;
    if !has_totp {
        return Ok(());
    }
    check_totp_guard_rate_limit(state, account_id)?;
    let code = totp_code.map(str::trim).unwrap_or("");
    if code.is_empty() {
        return Err("Code 2FA à 6 chiffres (Google Authenticator) requis.".into());
    }
    let ok = with_account_store_mut(state, account_id, |store| {
        ui(store.verify_account_totp(code))
    })?;
    if ok {
        clear_totp_guard_failures(state, account_id);
        Ok(())
    } else {
        record_totp_guard_failure(state, account_id);
        Err("Code 2FA incorrect ou déjà utilisé.".into())
    }
}

fn transfer_of_vault(state: &AppState, vault_id: Uuid, transfer_id: Uuid) -> Result<(), String> {
    let account_id = find_account_for_vault(state, vault_id)?;
    let known = with_account_store(state, &account_id, |store| {
        Ok(ui(store.list_vault_transfers())?
            .iter()
            .any(|transfer| transfer.transfer_id == transfer_id && transfer.vault_id == vault_id))
    })?;
    if known {
        Ok(())
    } else {
        Err("Transfert introuvable pour ce coffre.".into())
    }
}

struct MemberChangeProof<'a> {
    totp_code: Option<&'a str>,
    /// Stands in for Touch ID / Windows Hello where the computer has neither.
    current_password: Option<&'a str>,
    require_totp: bool,
}

/// Who may join, leave or run a vault is decided by three locks: being its principal
/// administrator (checked first, by the vault itself), the account's two-factor code, and the
/// person at the computer (Touch ID, Windows Hello, or else the master password).
async fn confirm_member_change(
    state: &AppState,
    vault_id: Uuid,
    proof: MemberChangeProof<'_>,
    reason: &str,
) -> Result<(), String> {
    let account_id = find_account_for_vault(state, vault_id)?;
    let manages = with_account_store(state, &account_id, |store| ui(store.can_manage(vault_id)))?;
    if proof.require_totp && !manages {
        return Err("Seuls le propriétaire et les administrateurs de ce coffre peuvent gérer ses membres.".into());
    }
    confirm_account_proof(state, &account_id, proof, reason).await
}

/// The account's two-factor code (when required) and the person at the computer.
async fn confirm_account_proof(
    state: &AppState,
    account_id: &str,
    proof: MemberChangeProof<'_>,
    reason: &str,
) -> Result<(), String> {
    let account_id = account_id.to_string();
    let has_totp =
        with_account_store(state, &account_id, |store| Ok(ui(store.has_account_totp())?.is_some()))?;
    if proof.require_totp && !has_totp {
        return Err("Activez d'abord la double authentification du compte (Réglages > Sécurité) : elle protège les membres et les transferts de coffre.".into());
    }
    let code = proof.totp_code.map(str::trim).unwrap_or("");
    if proof.require_totp {
        check_totp_guard_rate_limit(state, &account_id)?;
        if code.len() != 6 || !code.chars().all(|c| c.is_ascii_digit()) {
            return Err("Code 2FA à 6 chiffres requis.".into());
        }
    }
    if touch::is_supported() && (!cfg!(feature = "gpui-unlock") || touch::is_enabled_for(&account_id)) {
        let _guard = state.touch_unlock_lock.lock().await;
        touch::confirm_presence(&format!("LocalVault veut {reason}."))
            .await
            .map_err(|err| format!("Action non confirmée sur l'ordinateur : {err}"))?;
    } else {
        let password = proof.current_password.unwrap_or("");
        if password.is_empty() {
            return Err("Mot de passe requis pour confirmer.".into());
        }
        check_totp_guard_rate_limit(state, &account_id)?;
        let ok = with_account_store(state, &account_id, |store| {
            ui(store.verify_master_password(password))
        })?;
        if !ok {
            record_totp_guard_failure(state, &account_id);
            return Err("Mot de passe incorrect.".into());
        }
    }
    if !proof.require_totp {
        return Ok(());
    }
    let ok = with_account_store_mut(state, &account_id, |store| {
        ui(store.verify_account_totp(code))
    })?;
    if ok {
        clear_totp_guard_failures(state, &account_id);
        Ok(())
    } else {
        record_totp_guard_failure(state, &account_id);
        Err("Code 2FA incorrect ou déjà utilisé.".into())
    }
}

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn status(state: &AppState) -> Value {
    let current_settings = state
        .settings
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clone();
    let master_set = state
        .master_unlocked_this_run
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clone();
    let now = now_epoch_secs();

    let sessions = state.sessions.lock().unwrap_or_else(|err| err.into_inner());
    let mut accounts_json = Vec::new();
    for acc in &current_settings.accounts {
        let session = sessions.get(&acc.id);
        let path = session
            .map(|s| s.path.clone())
            .unwrap_or_else(|| PathBuf::from(&acc.db_path));
        let recovery_created_at = session.and_then(|s| {
            s.node
                .store()
                .lock()
                .ok()
                .and_then(|store| store.has_recovery_code().ok().flatten())
        });
        let totp_guard_created_at = session.and_then(|s| {
            s.node
                .store()
                .lock()
                .ok()
                .and_then(|store| store.has_account_totp().ok().flatten())
        });
        let has_recovery = if session.is_some() {
            recovery_created_at.is_some()
        } else {
            Store::has_recovery_code_on_disk(&path)
        };
        let touch_enabled = touch::is_enabled_for(&acc.id);
        let policy = evaluate_device_unlock(
            &current_settings,
            touch_enabled,
            master_set.contains(&acc.id),
            now,
        );
        accounts_json.push(json!({
            "id": acc.id,
            "account_type": settings::AccountType::load(&acc.id),
            "name": acc.name,
            "email": acc.email,
            "color": acc.color,
            "path": path.display().to_string(),
            "exists": path.exists(),
            "unlocked": session.is_some(),
            "touch_id": touch_enabled,
            "can_device_unlock": policy.allowed,
            "device_unlock_reason": policy.reason,
            "has_recovery_code": has_recovery,
            "recovery_code_created_at": recovery_created_at,
            "has_totp_guard": totp_guard_created_at.is_some(),
            "totp_guard_created_at": totp_guard_created_at,
            "sync_folder_path": current_settings.sync_folder_for_account(&acc.id),
        }));
    }

    let unlocked = !sessions.is_empty();
    drop(sessions);

    let primary = accounts_json.first().cloned().unwrap_or_else(|| {
        let path = primary_db_path();
        json!({
            "id": PRIMARY_ACCOUNT_ID,
            "path": path.display().to_string(),
            "exists": path.exists(),
            "unlocked": false,
            "touch_id": touch::is_enabled_for(PRIMARY_ACCOUNT_ID),
            "can_device_unlock": false,
            "device_unlock_reason": Value::Null,
            "has_recovery_code": Store::has_recovery_code_on_disk(&path),
            "recovery_code_created_at": Value::Null,
        })
    });

    json!({
        "unlocked": unlocked,
        "path": primary["path"],
        "exists": primary["exists"],
        "touch_id": primary["touch_id"],
        "can_device_unlock": primary["can_device_unlock"],
        "device_unlock_reason": primary["device_unlock_reason"],
        "has_recovery_code": primary["has_recovery_code"],
        "recovery_code_created_at": primary["recovery_code_created_at"],
        "accounts": accounts_json,
        "screen_account_id": SCREEN_ACCOUNT.try_with(Clone::clone).ok(),
        "pending_host": state.server.pending_key(),
        "trusted_hosts_count": state.server.trusted_count(),
        "host_path": suggested_binary_path("vault-native-host"),
        "mcp_path": suggested_binary_path("vault-mcp"),
        "cli_path": suggested_binary_path("vault-cli"),
        "macos_autofill_available": macos::macos_autofill_available(),
        "edition": if cfg!(feature = "app-store") { "app_store" } else { "direct" },
        "biometric_supported": touch::is_supported(),
        "embedded_touch_id_available": touch_embedded::is_available(),
        "biometric_label": touch::platform_label(),
        "biometric_short_label": touch::short_label(),
        "platform": touch::os_name(),
        "version": state.app_version,
        "settings": current_settings,
    })
}

/// When LocalVault was last used, by its window or the browser extension (seconds since epoch).
static LAST_USE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Someone used LocalVault just now: an update waits before restarting it.
pub fn note_use() {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    LAST_USE.store(now, std::sync::atomic::Ordering::Relaxed);
}

/// True while the other accounts of this device are being opened behind an unlock: a shell
/// that shows one account at a time waits for it before closing the ones it does not show.
pub fn linked_accounts_opening() -> bool {
    account_link::is_opening_others()
}

/// Whether an opening failed only because the account wants its two-factor code on this device.
pub fn needs_new_device_code(message: &str) -> bool {
    message == NEW_DEVICE_NEEDS_TOTP
}

/// When LocalVault was last used (seconds since epoch, 0 when never in this run).
pub fn last_use_epoch_secs() -> u64 {
    LAST_USE.load(std::sync::atomic::Ordering::Relaxed)
}

fn touch(state: &AppState) {
    *state
        .last_activity
        .lock()
        .unwrap_or_else(|err| err.into_inner()) = Instant::now();
}

fn copy_secret(state: &Arc<AppState>, text: String) -> Result<(), String> {
    let (clear_enabled, clear_seconds, allow_universal) = {
        let s = state.settings.lock().unwrap_or_else(|err| err.into_inner());
        (
            s.clipboard_clear_enabled,
            s.clipboard_clear_seconds,
            s.use_universal_clipboard,
        )
    };
    macos::copy_to_clipboard(&text, allow_universal)?;
    let generation = {
        let mut counter = state
            .copy_generation
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        *counter = counter.saturating_add(1);
        *counter
    };
    *state.copied.lock().unwrap_or_else(|err| err.into_inner()) = Copied {
        text: Zeroizing::new(text),
        generation,
    };
    if !clear_enabled || clear_seconds == 0 {
        return Ok(());
    }
    let state = Arc::clone(state);
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(clear_seconds)).await;
        let current = state.copied.lock().unwrap_or_else(|err| err.into_inner());
        if current.generation != generation {
            return;
        }
        let expected = current.text.clone();
        drop(current);
        let Ok(mut clipboard) = arboard::Clipboard::new() else {
            return;
        };
        if clipboard.get_text().ok().as_deref() == Some(expected.as_str()) {
            let _ = clipboard.set_text("");
        }
    });
    Ok(())
}

// Both settings pages edit the same signed record. Never replay a stale copy of other rights.
fn patch_vault_access(
    state: &AppState,
    vault_id: &str,
    change: impl FnOnce(&mut vault_core::VaultAccess) -> Result<(), String>,
) -> Result<Value, String> {
    let id = parse_uuid(vault_id)?;
    with_vault_store_mut(state, id, |store| {
        let mut access = ui(store.list_vaults())?.into_iter()
            .find(|vault| vault.id == id).ok_or("Vault unavailable")?.access;
        change(&mut access)?;
        ui(store.set_vault_access(id, access))?;
        Ok(json!({ "id": id, "access": access_json(&access) }))
    })
}

fn access_json(access: &vault_core::VaultAccess) -> Value {
    json!({
        "desktop": access.desktop,
        "mobile": access.mobile,
        "browser": access.browser,
        "cli": access.cli,
        "agents": access.agents.as_str(),
    })
}

fn vaults_json_for(
    store: &Store,
    account_id: &str,
    account_name: &str,
    account_color: &str,
) -> Result<Vec<Value>, String> {
    let shared = ui(store.vaults_shared_with_others())?;
    store
        .list_vaults()
        .map_err(|err| err.to_string())?
        .into_iter()
        .map(|vault| {
            Ok(json!({
                "id": vault.id,
                "name": vault.name,
                "icon": vault.icon,
                "description": vault.description,
                "access": access_json(&vault.access),
                "kind": vault.kind.as_str(),
                "role": vault.role.as_str(),
                "can_manage": ui(store.can_manage(vault.id))?,
                "shared": shared.contains(&vault.id),
                "account_id": account_id,
                "account_name": account_name,
                "account_color": account_color,
            }))
        })
        .collect()
}

fn items_public_for_with_dates(
    items: &[Item],
    account_id: &str,
    account_name: &str,
    account_color: &str,
    created_map: Option<&HashMap<Uuid, u64>>,
) -> Vec<Value> {
    items
        .iter()
        .map(|item| {
            let updated_at = item.updated.ts;
            let created_at = created_map
                .and_then(|map| map.get(&item.id).copied())
                .unwrap_or(updated_at);
            // What the list shows under the title: never more of a card than its two ends.
            let line = vault_core::list_line(item);
            json!({
                "id": item.id,
                "vault_id": item.vault_id,
                "account_id": account_id,
                "account_name": account_name,
                "account_color": account_color,
                "kind": item.kind.as_str(),
                "title": item.title,
                "subtitle": line.subtitle,
                "card_network": line.card_network.map(vault_core::CardNetwork::as_str),
                "card_network_label": line.card_network.map(vault_core::CardNetwork::label),
                "username": item.username,
                "urls": item.urls,
                "tags": item.tags,
                "favorite": item.favorite,
                "archived": item.archived,
                "deleted": item.deleted,
                "deleted_at": item.deleted_at,
                "updated_at": updated_at,
                "created_at": created_at,
                "has_password": !effective_login_password(item).is_empty(),
                "has_totp": item.totp_uri.is_some(),
                "has_passkey": !item.passkeys.is_empty()
            })
        })
        .collect()
}

fn item_secret_for(
    item: &Item,
    account_id: &str,
    account_name: &str,
    account_color: &str,
) -> Result<Value, String> {
    let mut details = item_for_agent(item, account_id, account_name, account_color)?;
    details["totp_uri"] = json!(item.totp_uri.as_ref().map(|value| value.as_str()));
    Ok(details)
}

// A current code is part of get_item. Its reusable enrollment key must stay in the app.
fn item_for_agent(
    item: &Item,
    account_id: &str,
    account_name: &str,
    account_color: &str,
) -> Result<Value, String> {
    let (totp, totp_error) = match item.totp_uri.as_ref() {
        Some(uri) => match totp_now(uri) {
            Ok(code) => (Some(code), None),
            Err(err) => (None, Some(err.to_string())),
        },
        None => (None, None),
    };
    let custom_fields: Vec<Value> = item
        .custom_fields
        .iter()
        .map(|field| {
            json!({
                "name": field.name,
                "value": field.value.as_str(),
                "kind": field.kind,
                "section": field.section,
            })
        })
        .collect();
    let attachments: Vec<Value> = item
        .attachments
        .iter()
        .map(|att| {
            json!({
                "id": att.id,
                "name": att.name,
                "mime": att.mime,
                "size": att.size,
            })
        })
        .collect();
    let passkeys: Vec<Value> = item
        .passkeys
        .iter()
        .map(|pk| {
            json!({
                "credential_id": pk.credential_id,
                "rp_id": pk.rp_id,
                "rp_name": pk.rp_name,
                "user_name": pk.user_name,
                "user_display_name": pk.user_display_name,
                "created_at_unix": pk.created_at_unix,
            })
        })
        .collect();
    Ok(json!({
        "id": item.id,
        "item_id": item.id,
        "vault_id": item.vault_id,
        "account_id": account_id,
        "account_name": account_name,
        "account_color": account_color,
        "kind": item.kind.as_str(),
        "title": item.title,
        "username": item.username,
        "password": item.password.as_str(),
        "urls": item.urls,
        "notes": item.notes.as_str(),
        "custom_fields": custom_fields,
        "attachments": attachments,
        "attachment_count": item.attachments.len(),
        "passkeys": passkeys,
        "has_passkey": !item.passkeys.is_empty(),
        "tags": item.tags,
        "favorite": item.favorite,
        "archived": item.archived,
        "deleted": item.deleted,
        "deleted_at": item.deleted_at,
        "totp": totp.as_ref().map(|code| code.code.clone()),
        "totp_seconds": totp.as_ref().map(|code| code.seconds_remaining),
        "totp_period": totp.as_ref().map(|code| code.period),
        "totp_error": totp_error,
    }))
}

fn normalize_totp_uri(raw: &str, title: &str, username: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("clé 2FA vide".to_string());
    }
    let uri = if trimmed.to_ascii_lowercase().starts_with("otpauth://") {
        trimmed.to_string()
    } else {
        let cleaned: String = trimmed
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '-')
            .map(|c| c.to_ascii_uppercase())
            .collect();
        let valid_b32 = cleaned.len() >= 16
            && cleaned
                .chars()
                .all(|c| matches!(c, 'A'..='Z' | '2'..='7' | '='));
        if !valid_b32 {
            return Err("clé 2FA invalide (format Base32 ou otpauth:// attendu)".to_string());
        }
        let issuer = if title.trim().is_empty() {
            "LocalVault"
        } else {
            title.trim()
        };
        let account = if username.trim().is_empty() {
            "Compte"
        } else {
            username.trim()
        };
        let enc_issuer = encode_uri_component(issuer);
        let enc_account = encode_uri_component(account);
        format!("otpauth://totp/{enc_issuer}:{enc_account}?secret={cleaned}&issuer={enc_issuer}")
    };
    totp_now(&uri).map_err(|_| "clé 2FA invalide".to_string())?;
    Ok(uri)
}

fn encode_uri_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b'_' | b'.' | b'~') {
            out.push(*byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The unlocked vaults a browser extension, or an AI agent when `is_mcp`, may reach.
fn vaults_admitted_to_client(state: &AppState, is_mcp: bool, scope: Option<&str>) -> HashSet<Uuid> {
    let mut admitted = HashSet::new();
    for acc_id in target_unlocked_account_ids(state, scope) {
        let _ = with_account_store(state, &acc_id, |store| {
            for vault in store.list_vaults().map_err(|err| err.to_string())? {
                let open = if is_mcp {
                    mcp_tools::agents_may_read(store, vault.id)
                } else {
                    vault.access.browser
                };
                if open {
                    admitted.insert(vault.id);
                }
            }
            Ok(())
        });
    }
    admitted
}

fn effective_browser_vault_ids(
    restricted: bool,
    allowed_raw: &[String],
    requested: Option<HashSet<Uuid>>,
) -> Option<HashSet<Uuid>> {
    if !restricted {
        return requested;
    }
    let allowed: HashSet<Uuid> = allowed_raw
        .iter()
        .filter_map(|raw| Uuid::parse_str(raw).ok())
        .collect();
    match requested {
        Some(req) => Some(allowed.intersection(&req).copied().collect()),
        None => Some(allowed),
    }
}

fn autofill_only_vault_set(store: &Store) -> HashSet<Uuid> {
    store
        .list_vaults()
        .unwrap_or_default()
        .into_iter()
        .filter(|v| !v.role.can_reveal_secret())
        .map(|v| v.id)
        .collect()
}

fn any_unlocked_autofill_only_vault(state: &AppState, allowed: Option<&HashSet<Uuid>>) -> bool {
    for acc_id in ordered_unlocked_account_ids(state) {
        if let Ok(found) = with_account_store(state, &acc_id, |store| {
            let list = store.list_vaults().map_err(|err| err.to_string())?;
            Ok(list
                .into_iter()
                .filter(|v| vault_allowed(v.id, allowed))
                .any(|v| !v.role.can_reveal_secret()))
        }) && found
        {
            return true;
        }
    }
    false
}

fn all_unlocked_vaults_autofill_only(state: &AppState, allowed: Option<&HashSet<Uuid>>) -> bool {
    let mut total = 0usize;
    let mut restricted = 0usize;
    for acc_id in ordered_unlocked_account_ids(state) {
        if let Ok(counts) = with_account_store(state, &acc_id, |store| {
            let list = store.list_vaults().map_err(|err| err.to_string())?;
            let mut t = 0usize;
            let mut r = 0usize;
            for v in list {
                if vault_allowed(v.id, allowed) {
                    t += 1;
                    if !v.role.can_reveal_secret() {
                        r += 1;
                    }
                }
            }
            Ok((t, r))
        }) {
            total += counts.0;
            restricted += counts.1;
        }
    }
    total > 0 && total == restricted
}

/// An API key or a token stored in a login item: never a website password.
fn is_api_secret_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    ["clé api", "cle api", "api key", "jeton", "token"]
        .iter()
        .any(|word| lower.contains(word))
}

// Only the login's own email slot, never a grouped contact or a secret field.
fn login_email(item: &Item) -> Option<&str> {
    let username = item.username.trim();
    if is_plausible_email(username) {
        return Some(username);
    }
    item.custom_fields.iter().find_map(|field| {
        let label = field.name.trim();
        let email_slot = field.kind == "email"
            || (matches!(field.kind.as_str(), "text" | "")
                && (label.eq_ignore_ascii_case("email") || label.eq_ignore_ascii_case("e-mail")));
        let address = field.value.trim();
        (email_slot && field.section.trim().is_empty() && is_plausible_email(address))
            .then_some(address)
    })
}

fn effective_login_password(item: &Item) -> &str {
    if !item.password.is_empty() {
        return item.password.as_str();
    }
    if item.kind != ItemKind::Login {
        return "";
    }
    // Fallback for logins imported from 1PUX where a web form password field had field_type="P"
    // without designation="password" and landed in custom_fields ("Formulaire web").
    if let Some(cf) = item.custom_fields.iter().find(|cf| {
        cf.kind == "password"
            && !cf.value.is_empty()
            && cf.section.eq_ignore_ascii_case("Formulaire web")
            && !is_api_secret_name(&cf.name)
    }) {
        return cf.value.as_str();
    }
    if let Some(cf) = item.custom_fields.iter().find(|cf| {
        if cf.kind != "password" || cf.value.is_empty() {
            return false;
        }
        let lower = cf.name.to_lowercase();
        let excluded = lower.contains("cvv")
            || lower.contains("cvc")
            || lower.contains("pin")
            || lower.contains("secours")
            || lower.contains("recovery")
            || lower.contains("backup")
            || lower.contains("wi-fi")
            || lower.contains("wifi");
        !excluded
            && (lower == "pass"
                || lower == "password"
                || lower.contains("password")
                || lower.contains("mot de passe"))
    }) {
        return cf.value.as_str();
    }
    ""
}

fn items_public_with_policy(
    items: &[Item],
    account_id: &str,
    account_name: &str,
    account_color: &str,
    force_autofill_only: bool,
    autofill_vaults: &HashSet<Uuid>,
) -> Vec<Value> {
    items
        .iter()
        .map(|item| {
            json!({
                "id": item.id,
                "vault_id": item.vault_id,
                "account_id": account_id,
                "account_name": account_name,
                "account_color": account_color,
                "kind": item.kind.as_str(),
                "title": item.title,
                "username": item.username,
                "urls": item.urls,
                "tags": item.tags,
                "favorite": item.favorite,
                "archived": item.archived,
                "deleted": item.deleted,
                "deleted_at": item.deleted_at,
                "updated_at": item.updated.ts,
                "has_password": !effective_login_password(item).is_empty(),
                "has_passkey": !item.passkeys.is_empty(),
                "has_totp": item.totp_uri.is_some(),
                "attachment_count": item.attachments.len(),
                "autofill_only": force_autofill_only || autofill_vaults.contains(&item.vault_id),
            })
        })
        .collect()
}

fn item_redacted_for(
    item: &Item,
    account_id: &str,
    account_name: &str,
    account_color: &str,
) -> Result<Value, String> {
    let totp = item.totp_uri.as_ref().and_then(|uri| totp_now(uri).ok());
    let custom_fields: Vec<Value> = item
        .custom_fields
        .iter()
        .filter(|field| {
            let kind = field.kind.to_ascii_lowercase();
            let name = field.name.to_ascii_lowercase();
            kind != "password"
                && kind != "security"
                && kind != "concealed"
                && kind != "recovery_codes"
                && kind != "card_number"
                && !name.contains("secret")
                && !name.contains("password")
                && !name.contains("mot de passe")
                && !name.contains("cvv")
                && !name.contains("cvc")
                && !name.contains("pin")
                && !name.contains("iban")
                && !(item.kind == ItemKind::Card
                    && (name.contains("num") || name.contains("card") || name.contains("carte")))
        })
        .map(|field| {
            json!({
                "name": field.name,
                "value": field.value.as_str(),
                "kind": field.kind,
                "section": field.section,
            })
        })
        .collect();
    let passkeys: Vec<Value> = item
        .passkeys
        .iter()
        .map(|pk| {
            json!({
                "credential_id": pk.credential_id,
                "rp_id": pk.rp_id,
                "rp_name": pk.rp_name,
                "user_name": pk.user_name,
                "user_display_name": pk.user_display_name,
                "created_at_unix": pk.created_at_unix,
            })
        })
        .collect();
    Ok(json!({
        "id": item.id,
        "item_id": item.id,
        "vault_id": item.vault_id,
        "account_id": account_id,
        "account_name": account_name,
        "account_color": account_color,
        "kind": item.kind.as_str(),
        "title": item.title,
        "username": item.username,
        "password": "",
        "has_password": !effective_login_password(item).is_empty(),
        "urls": item.urls,
        "notes": "",
        "custom_fields": custom_fields,
        "attachments": [],
        "attachment_count": item.attachments.len(),
        "passkeys": passkeys,
        "has_passkey": !item.passkeys.is_empty(),
        "tags": item.tags,
        "favorite": item.favorite,
        "archived": item.archived,
        "deleted": item.deleted,
        "deleted_at": item.deleted_at,
        "totp_uri": Value::Null,
        "has_totp": item.totp_uri.is_some(),
        "totp": totp.as_ref().map(|code| code.code.clone()),
        "totp_seconds": totp.as_ref().map(|code| code.seconds_remaining),
        "totp_period": totp.as_ref().map(|code| code.period),
        "autofill_only": true,
    }))
}

struct SearchPolicy<'a> {
    allowed_vaults: Option<&'a HashSet<Uuid>>,
    account_id: &'a str,
    account_name: &'a str,
    account_color: &'a str,
    force_autofill_only: bool,
    autofill_vaults: &'a HashSet<Uuid>,
}

fn strip_url_prefix(raw: &str) -> &str {
    let s = raw.trim();
    let s = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))
        .unwrap_or(s);
    s.strip_prefix("www.").unwrap_or(s)
}

fn extract_host_clean(raw: &str) -> String {
    let stripped = strip_url_prefix(raw);
    stripped
        .split(['/', '?', '#', ':'])
        .next()
        .unwrap_or("")
        .to_lowercase()
}

fn score_token_against_item(item: &Item, token: &str) -> u32 {
    let title = item.title.trim().to_lowercase();
    let title_clean = strip_url_prefix(&title);
    let mut best: u32 = 0;

    if !title.is_empty() {
        if title == token || title_clean == token {
            best = best.max(1000);
        } else if title.starts_with(token) || title_clean.starts_with(token) {
            best = best.max(880);
        } else if title_clean
            .split(|c: char| !c.is_alphanumeric())
            .any(|word| !word.is_empty() && word.starts_with(token))
        {
            best = best.max(640);
        } else if title.contains(token) {
            best = best.max(460);
        }
    }

    for raw_url in &item.urls {
        let host = extract_host_clean(raw_url);
        let root_label = host.split('.').next().unwrap_or("");
        if !host.is_empty() {
            if host == token || root_label == token {
                best = best.max(960);
            } else if host.starts_with(token) || root_label.starts_with(token) {
                best = best.max(820);
            } else if host.contains(token) {
                best = best.max(580);
            } else if raw_url.to_lowercase().contains(token) {
                best = best.max(320);
            }
        }
    }

    let user = item.username.trim().to_lowercase();
    if !user.is_empty() {
        if user == token {
            best = best.max(520);
        } else if user.starts_with(token) {
            best = best.max(380);
        } else if user.contains(token) {
            best = best.max(260);
        }
    }

    for tag in &item.tags {
        let t = tag.trim().to_lowercase();
        if t == token {
            best = best.max(300);
        } else if t.starts_with(token) {
            best = best.max(220);
        } else if t.contains(token) {
            best = best.max(140);
        }
    }

    for field in &item.custom_fields {
        let name = field.name.trim().to_lowercase();
        if name.contains(token) {
            best = best.max(40);
        }
    }

    best
}

fn score_item_for_query(item: &Item, query: &str) -> Option<u32> {
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(|part| part.trim().to_lowercase())
        .filter(|part| !part.is_empty())
        .collect();
    if tokens.is_empty() {
        return None;
    }
    let mut total: u32 = 0;
    for token in &tokens {
        let score = score_token_against_item(item, token);
        if score == 0 {
            return None;
        }
        total = total.saturating_add(score);
    }
    if item.favorite {
        total = total.saturating_add(20);
    }
    Some(total)
}

fn normalized_alpha_title(raw: &str) -> String {
    let cleaned = strip_url_prefix(&raw.trim().to_lowercase())
        .trim_end_matches('/')
        .to_string();
    if let Some((stem, tld)) = cleaned.rsplit_once('.') {
        let valid_stem = !stem.is_empty()
            && !stem.contains('.')
            && stem
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-');
        let valid_tld = tld.len() >= 2 && tld.bytes().all(|b| b.is_ascii_alphabetic());
        if valid_stem && valid_tld {
            return stem.to_string();
        }
    }
    cleaned
}

fn rank_search_items(items: Vec<Item>, query: &str) -> Vec<Item> {
    let mut scored: Vec<(u32, Item)> = items
        .into_iter()
        .filter_map(|item| score_item_for_query(&item, query).map(|score| (score, item)))
        .collect();
    scored.sort_by(|(score_a, a), (score_b, b)| {
        score_b
            .cmp(score_a)
            .then_with(|| normalized_alpha_title(&a.title).cmp(&normalized_alpha_title(&b.title)))
            .then_with(|| a.username.to_lowercase().cmp(&b.username.to_lowercase()))
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
    });
    scored.into_iter().map(|(_, item)| item).collect()
}

fn match_items_by_url_with_policy(
    store: &Store,
    url: &str,
    include_login_email: bool,
    policy: &SearchPolicy<'_>,
) -> Result<Vec<Value>, String> {
    let url = url.trim();
    if url.is_empty() {
        return Ok(Vec::new());
    }
    let domain_matches: Vec<Item> = store
        .search_by_domain(url)
        .map_err(|err| err.to_string())?
        .into_iter()
        .filter(|item| item.kind == ItemKind::Login && vault_allowed(item.vault_id, policy.allowed_vaults))
        .collect();
    let mut matches = items_public_with_policy(
        &domain_matches,
        policy.account_id,
        policy.account_name,
        policy.account_color,
        policy.force_autofill_only,
        policy.autofill_vaults,
    );
    if include_login_email {
        for (row, item) in matches.iter_mut().zip(&domain_matches) {
            row["login_email"] = json!(login_email(item));
        }
    }
    Ok(matches)
}

fn search_items_with_policy(
    store: &Store,
    query: &str,
    policy: &SearchPolicy<'_>,
) -> Result<Vec<Value>, String> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }
    if query.contains('.') || query.contains("://") {
        let domain_matches: Vec<Item> = store
            .search_by_domain(query)
            .map_err(|err| err.to_string())?
            .into_iter()
            .filter(|item| vault_allowed(item.vault_id, policy.allowed_vaults))
            .collect();
        if !domain_matches.is_empty() {
            return Ok(items_public_with_policy(
                &domain_matches,
                policy.account_id,
                policy.account_name,
                policy.account_color,
                policy.force_autofill_only,
                policy.autofill_vaults,
            ));
        }
    }
    let allowed_items: Vec<Item> = store
        .list_all_items()
        .map_err(|err| err.to_string())?
        .into_iter()
        .filter(|item| vault_allowed(item.vault_id, policy.allowed_vaults))
        .collect();
    let found = rank_search_items(allowed_items, query);
    Ok(items_public_with_policy(
        &found,
        policy.account_id,
        policy.account_name,
        policy.account_color,
        policy.force_autofill_only,
        policy.autofill_vaults,
    ))
}

fn is_suspicious_session_username(raw: &str) -> bool {
    let val = raw.trim();
    if val.is_empty() || val.contains('@') {
        return false;
    }
    let lower = val.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "true" | "false" | "on" | "off" | "yes" | "no" | "null" | "undefined" | "active" | "session" | "default"
    ) {
        return true;
    }
    let parts: Vec<&str> = lower.split('_').collect();
    parts.len() >= 3
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric()))
}

fn parse_vault_ids(request: &Value) -> Option<HashSet<Uuid>> {
    let list = request.get("vault_ids").and_then(Value::as_array)?;
    let parsed: HashSet<Uuid> = list
        .iter()
        .filter_map(Value::as_str)
        .filter_map(|raw| Uuid::parse_str(raw).ok())
        .collect();
    // Only an explicitly empty filter means all authorized vaults.
    (!list.is_empty()).then_some(parsed)
}

fn vault_allowed(vault_id: Uuid, allowed: Option<&HashSet<Uuid>>) -> bool {
    match allowed {
        Some(set) => set.contains(&vault_id),
        None => true,
    }
}

fn card_brand_from_digits(digits: &str) -> &'static str {
    if digits.starts_with('4') {
        "Visa"
    } else if digits.starts_with("34") || digits.starts_with("37") {
        "Amex"
    } else if digits.starts_with("51")
        || digits.starts_with("52")
        || digits.starts_with("53")
        || digits.starts_with("54")
        || digits.starts_with("55")
        || digits
            .get(0..4)
            .and_then(|s| s.parse::<u16>().ok())
            .is_some_and(|n| (2221..=2720).contains(&n))
    {
        "Mastercard"
    } else if digits.starts_with("6011") || digits.starts_with("65") {
        "Discover"
    } else {
        "Carte"
    }
}

fn find_field_value<'a>(item: &'a Item, patterns: &[&str], exclude: &[&str]) -> Option<&'a str> {
    let matches_field = |name: &str, exact_only: bool| -> bool {
        if exclude.iter().any(|ex| name.contains(ex)) {
            return false;
        }
        if exact_only {
            patterns.contains(&name)
        } else {
            patterns.iter().any(|p| name.contains(p))
        }
    };
    item.custom_fields
        .iter()
        .find(|field| matches_field(&field.name.trim().to_lowercase(), true))
        .or_else(|| {
            item.custom_fields
                .iter()
                .find(|field| matches_field(&field.name.trim().to_lowercase(), false))
        })
        .map(|field| field.value.as_str().trim())
        .filter(|value| !value.is_empty())
}

/// Keep in sync with parseIdentityRecord in the browser extension.
/// Other secrets in the same profile (e.g. PINs) must never be suggested.
pub fn is_usual_password_field(field: &CustomField) -> bool {
    field.kind == "password"
        && matches!(
            field.name.trim().to_ascii_lowercase().as_str(),
            "mot de passe habituel" | "usual password"
        )
}

fn autofill_profiles_json(items: &[Item], allowed_vaults: Option<&HashSet<Uuid>>) -> Value {
    let mut identities = Vec::new();
    let mut cards = Vec::new();
    for item in items {
        if item.archived || item.deleted || !vault_allowed(item.vault_id, allowed_vaults) {
            continue;
        }
        match item.kind {
            ItemKind::Identity => {
                let first =
                    find_field_value(item, &["prénom", "prenom", "first name", "given"], &[]);
                let last = find_field_value(
                    item,
                    &["nom", "nom de famille", "last name", "family", "surname"],
                    &["prénom", "prenom", "first", "utilisateur", "user", "titulaire"],
                );
                let email = find_field_value(item, &["e-mail", "email", "courriel", "mail"], &[])
                    .or_else(|| {
                        let u = item.username.trim();
                        (!u.is_empty() && u.contains('@')).then_some(u)
                    });
                let pseudo = find_field_value(
                    item,
                    &[
                        "identifiant / pseudo",
                        "identifiant",
                        "pseudo",
                        "nom d'utilisateur",
                        "username",
                        "handle",
                    ],
                    &["e-mail", "email", "mail"],
                )
                .or_else(|| {
                    let u = item.username.trim();
                    (!u.is_empty() && !u.contains('@')).then_some(u)
                });
                let full_name = match (first, last) {
                    (Some(f), Some(l)) if f != l => format!("{f} {l}"),
                    (Some(f), _) => f.to_string(),
                    (_, Some(l)) => l.to_string(),
                    (None, None) => String::new(),
                };
                let contact = email.or(pseudo);
                let subtitle = if let Some(info) = contact {
                    if !full_name.is_empty() && full_name != item.title {
                        format!("{full_name} · {info}")
                    } else {
                        info.to_string()
                    }
                } else {
                    full_name
                };
                identities.push(json!({
                    "id": item.id,
                    "vault_id": item.vault_id,
                    "kind": "identity",
                    "title": item.title,
                    "subtitle": subtitle,
                    "has_usual_password": item.custom_fields.iter().any(|field| {
                        is_usual_password_field(field) && !field.value.is_empty()
                    }),
                    "favorite": item.favorite,
                }));
            }
            ItemKind::Card => {
                let number = find_field_value(
                    item,
                    &["numéro", "numero", "number", "ccnum", "card number"],
                    &["vérification", "verification", "cvv", "cvc", "téléphone", "phone", "pin"],
                )
                .unwrap_or("");
                let digits: String = number.chars().filter(char::is_ascii_digit).collect();
                let last4 = if digits.len() >= 4 {
                    digits[digits.len() - 4..].to_string()
                } else {
                    String::new()
                };
                let explicit_brand =
                    find_field_value(item, &["type", "réseau", "brand", "network"], &[]);
                let brand = explicit_brand
                    .unwrap_or_else(|| card_brand_from_digits(&digits))
                    .to_string();
                let expiry = find_field_value(
                    item,
                    &["expiration", "expiry", "expire", "exp"],
                    &[],
                )
                .unwrap_or("");
                let subtitle = if !last4.is_empty() && !expiry.is_empty() {
                    format!("{brand} •••• {last4} · {expiry}")
                } else if !last4.is_empty() {
                    format!("{brand} •••• {last4}")
                } else {
                    brand.clone()
                };
                cards.push(json!({
                    "id": item.id,
                    "vault_id": item.vault_id,
                    "kind": "card",
                    "title": item.title,
                    "brand": brand,
                    "last4": last4,
                    "subtitle": subtitle,
                    "favorite": item.favorite,
                }));
            }
            _ => {}
        }
    }
    let sort_profile = |a: &Value, b: &Value| {
        let fa = a.get("favorite").and_then(Value::as_bool).unwrap_or(false);
        let fb = b.get("favorite").and_then(Value::as_bool).unwrap_or(false);
        let ta = a.get("title").and_then(Value::as_str).unwrap_or("").to_lowercase();
        let tb = b.get("title").and_then(Value::as_str).unwrap_or("").to_lowercase();
        fb.cmp(&fa).then_with(|| ta.cmp(&tb))
    };
    identities.sort_by(&sort_profile);
    cards.sort_by(&sort_profile);
    json!({
        "identities": identities,
        "cards": cards,
    })
}

fn search_items_filtered_for(
    store: &Store,
    query: &str,
    allowed_vaults: Option<&HashSet<Uuid>>,
    account_id: &str,
    account_name: &str,
    account_color: &str,
) -> Result<Vec<Value>, String> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let created = store.item_created_timestamps().unwrap_or_default();
    if query.contains('.') || query.contains("://") {
        let domain_matches: Vec<Item> = store
            .search_by_domain(query)
            .map_err(|err| err.to_string())?
            .into_iter()
            .filter(|item| vault_allowed(item.vault_id, allowed_vaults))
            .collect();
        if !domain_matches.is_empty() {
            return Ok(items_public_for_with_dates(
                &domain_matches,
                account_id,
                account_name,
                account_color,
                Some(&created),
            ));
        }
    }
    let allowed_items: Vec<Item> = store
        .list_all_items()
        .map_err(|err| err.to_string())?
        .into_iter()
        .filter(|item| vault_allowed(item.vault_id, allowed_vaults))
        .collect();
    let found = rank_search_items(allowed_items, query);
    Ok(items_public_for_with_dates(
        &found,
        account_id,
        account_name,
        account_color,
        Some(&created),
    ))
}

pub fn install_host(host_path: &Path, extension_id: &str) -> Result<(), String> {
    if cfg!(feature = "app-store") {
        return Err(
            "Le lien avec l'extension Chrome n'existe pas encore dans l'édition Mac App Store."
                .into(),
        );
    }
    if !host_path.is_file() {
        return Err("binaire de l'hôte introuvable".into());
    }
    let manifest = native_manifest(host_path, extension_id)
        .map_err(|_| "identifiant d'extension invalide".to_string())?;
    // Firefox reads its own manifest, naming the add-on by id: written where Firefox is installed.
    let firefox_manifest =
        native_manifest_firefox(host_path).map_err(|_| "manifeste Firefox invalide".to_string())?;

    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or("dossier personnel introuvable")?;
        let targets = [
            "Google/Chrome",
            "BraveSoftware/Brave-Browser",
            "Chromium",
            "Microsoft Edge",
        ];
        let mut wrote = false;
        for browser in targets {
            let dir = home
                .join("Library/Application Support")
                .join(browser)
                .join("NativeMessagingHosts");
            if browser != "Google/Chrome" && !dir.parent().is_some_and(|parent| parent.exists()) {
                continue;
            }
            std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
            std::fs::write(dir.join("com.localvault.host.json"), &manifest)
                .map_err(|err| err.to_string())?;
            wrote = true;
        }
        let mozilla = home.join("Library/Application Support/Mozilla");
        if mozilla.exists() {
            let dir = mozilla.join("NativeMessagingHosts");
            std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
            std::fs::write(dir.join("com.localvault.host.json"), &firefox_manifest)
                .map_err(|err| err.to_string())?;
            wrote = true;
        }
        if !wrote {
            return Err("aucun dossier de navigateur".into());
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or("dossier personnel introuvable")?;
        let targets = [
            ".config/google-chrome",
            ".config/BraveSoftware/Brave-Browser",
            ".config/chromium",
            ".config/microsoft-edge",
        ];
        let mut wrote = false;
        for browser in targets {
            let dir = home.join(browser).join("NativeMessagingHosts");
            if browser != ".config/google-chrome"
                && !dir.parent().is_some_and(|parent| parent.exists())
            {
                continue;
            }
            std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
            std::fs::write(dir.join("com.localvault.host.json"), &manifest)
                .map_err(|err| err.to_string())?;
            wrote = true;
        }
        let mozilla = home.join(".mozilla");
        if mozilla.exists() {
            let dir = mozilla.join("native-messaging-hosts");
            std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
            std::fs::write(dir.join("com.localvault.host.json"), &firefox_manifest)
                .map_err(|err| err.to_string())?;
            wrote = true;
        }
        if !wrote {
            return Err("aucun dossier de navigateur".into());
        }
        Ok(())
    }

    #[cfg(target_os = "windows")]
    {
        let manifest_path = localvault_dir().join("com.localvault.host.json");
        if let Some(parent) = manifest_path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        std::fs::write(&manifest_path, &manifest).map_err(|err| err.to_string())?;
        let manifest_str = manifest_path.display().to_string();
        let keys = [
            r"HKCU\Software\Google\Chrome\NativeMessagingHosts\com.localvault.host",
            r"HKCU\Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\com.localvault.host",
            r"HKCU\Software\Chromium\NativeMessagingHosts\com.localvault.host",
            r"HKCU\Software\Microsoft\Edge\NativeMessagingHosts\com.localvault.host",
        ];
        let register = |key: &str, path: &str| -> Result<(), String> {
            let output = std::process::Command::new("reg")
                .args(["add", key, "/ve", "/t", "REG_SZ", "/d", path, "/f"])
                .output()
                .map_err(|_| "Impossible d’ouvrir le registre Windows.")?;
            if !output.status.success() {
                return Err("Impossible d’enregistrer l’hôte du navigateur dans le registre Windows.".into());
            }
            Ok(())
        };
        for key in keys {
            register(key, &manifest_str)?;
        }
        let firefox_path = localvault_dir().join("com.localvault.host.firefox.json");
        std::fs::write(&firefox_path, &firefox_manifest).map_err(|err| err.to_string())?;
        let firefox_str = firefox_path.display().to_string();
        register(r"HKCU\Software\Mozilla\NativeMessagingHosts\com.localvault.host", &firefox_str)
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = (manifest, firefox_manifest);
        Err("système non pris en charge".into())
    }
}

/// Keep the restored vault closed. Only publish a complete database, without
/// replacing a local account, even if another registration won the race.
fn restore_on_new_device(
    dest: &Path,
    source: &Path,
    password: &str,
    recovery: Option<String>,
    device: &str,
    totp_code: &str,
) -> Result<(), String> {
    use std::fs;
    let io = |error: std::io::Error| error.to_string();
    if dest.try_exists().map_err(io)? {
        return Err("Un coffre existe déjà sur cet appareil. Il a été conservé.".into());
    }
    let base = dest.parent().ok_or("Emplacement du coffre introuvable.")?;
    fs::create_dir_all(base).map_err(io)?;
    let dir = base.join(format!(".restore-{}", Uuid::new_v4()));
    fs::create_dir(&dir).map_err(io)?;
    let staged = dir.join("vault.db");
    let result = (|| {
        let bytes = fs::read(source).map_err(io)?;
        if let Some(recovery) = recovery {
            let key = Zeroizing::new(recovery);
            if password.chars().count() < 12 {
                return Err("Utilisez au moins 12 caractères.".into());
            }
            ui(Store::restore_kit_snapshot(&staged, &key, password, &bytes, totp_code))?;
        } else {
            ui(Store::restore_password_snapshot(&staged, password, &bytes, totp_code))?;
        }
        {
            let mut store = ui(Store::open(&staged, password))?;
            ui(store.set_device_id(device))?;
            ui(store.trust_this_device())?;
        }
        fs::hard_link(&staged, dest).map_err(io)?;
        #[cfg(feature = "gpui-unlock")]
        device::remember_login(dest);
        Ok(())
    })();
    let _ = fs::remove_dir_all(dir);
    result
}

async fn restore_vault_bytes_and_open(
    state: &Arc<AppState>,
    (generation, proof): (u64, Option<&str>),
    bytes: &[u8],
    passphrase: Option<String>,
    recovery_code: Option<String>,
    new_master_password: Option<String>,
    target_path: Option<String>,
) -> Result<Value, String> {
    if state.generation() != generation {
        return Err("coffre verrouillé".into());
    }
    if cfg!(feature = "gpui-unlock") && proof.is_none() {
        return Err("Code 2FA du compte requis.".into());
    }
    if proof.is_some() {
        check_totp_guard_rate_limit(state, PRIMARY_ACCOUNT_ID)?;
    }
    let dest = resolve_account_path(state, PRIMARY_ACCOUNT_ID, target_path.as_deref());

    // Close any open session on primary account before replacing the DB file.
    let old_session = state
        .sessions
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .remove(PRIMARY_ACCOUNT_ID);
    if let Some(old_session) = old_session {
        old_session.node.shutdown().await;
    }

    // Restore into a staging file first so an invalid passphrase/code never touches an existing vault.
    let staging = dest.with_extension(format!("restore-{}.db", now_epoch_secs()));
    let unlock_password: Zeroizing<String>;

    if let Some(code) = recovery_code.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let new_pw = new_master_password
            .as_deref()
            .unwrap_or("")
            .to_string();
        let res = if let Some(otp) = proof {
            if new_pw.chars().count() < 12 {
                return Err("Utilisez au moins 12 caractères.".into());
            }
            Store::restore_kit_snapshot(&staging, code, &new_pw, bytes, otp)
        } else {
            Store::restore_backup_with_recovery_code(&staging, code, &new_pw, bytes)
        };
        if let Err(err) = res {
            if proof.is_some() { record_totp_guard_failure(state, PRIMARY_ACCOUNT_ID); }
            let _ = std::fs::remove_file(&staging);
            return Err(ui::<()>(Err(err)).unwrap_err());
        }
        unlock_password = Zeroizing::new(new_pw);
    } else {
        let pass = passphrase.unwrap_or_default();
        if pass.is_empty() {
            return Err("mot de passe ou code de récupération requis".into());
        }
        let res = Store::restore_backup(&staging, &pass, bytes);
        if let Err(err) = res {
            if proof.is_some() { record_totp_guard_failure(state, PRIMARY_ACCOUNT_ID); }
            let _ = std::fs::remove_file(&staging);
            return Err(ui::<()>(Err(err)).unwrap_err());
        }
        unlock_password = Zeroizing::new(pass);
    }

    if let Some(otp) = proof {
        let checked = (|| -> Result<(), String> {
            let mut store = ui(Store::open(&staging, &unlock_password))?;
            ui(store.set_device_id(&this_device_id()?))?;
            // The kit path already consumed this code before writing the staged database.
            if recovery_code.as_deref().is_none_or(|key| key.trim().is_empty())
                && (ui(store.has_account_totp())?.is_none() || !ui(store.verify_account_totp(otp))?) {
                return Err("Code 2FA incorrect, expiré ou indisponible.".into());
            }
            ui(store.trust_this_device())
        })();
        if let Err(error) = checked {
            record_totp_guard_failure(state, PRIMARY_ACCOUNT_ID);
            let _ = std::fs::remove_file(&staging);
            return Err(error);
        }
    }
    if state.generation() != generation {
        let _ = std::fs::remove_file(&staging);
        return Err("coffre verrouillé".into());
    }
    // Keep an automatic safety copy if a DB already existed at destination.
    if dest.exists() {
        let backup_old = dest.with_extension(format!("pre-restore-{}.db", now_epoch_secs()));
        if let Err(err) = std::fs::rename(&dest, &backup_old) {
            let _ = std::fs::remove_file(&staging);
            return Err(format!("sauvegarde de l'ancien coffre impossible : {err}"));
        }
    }
    if let Err(err) = std::fs::rename(&staging, &dest) {
        let _ = std::fs::remove_file(&staging);
        return Err(format!("installation du coffre restauré impossible : {err}"));
    }

    let store = ui(Store::open(&dest, &unlock_password))?;
    #[cfg(feature = "gpui-unlock")]
    device::remember_login(&dest);
    bind_account_store(state, PRIMARY_ACCOUNT_ID, store, &dest, VaultOpening::recovered(), generation).await
}

fn civil_date_from_unix(secs: u64) -> (i64, u32, u32) {
    // Howard Hinnant's civil-from-days algorithm (UTC calendar date without external date crate).
    let z = (secs / 86_400) as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let year = if m <= 2 { y + 1 } else { y };
    (year, m, d)
}

pub fn suggested_binary_path(name: &str) -> String {
    let bin_name = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let candidate = dir.join(&bin_name);
        if candidate.is_file() {
            return candidate.display().to_string();
        }
    }
    String::new()
}

fn detect_cloud_sync_folders() -> Vec<Value> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return Vec::new();
    };
    detect_cloud_sync_folders_in(&home)
}

fn detect_cloud_sync_folders_in(home: &Path) -> Vec<Value> {
    let mut providers = Vec::new();

    let icloud_root = home.join("Library/Mobile Documents/com~apple~CloudDocs");
    if icloud_root.is_dir() {
        providers.push(json!({
            "id": "icloud",
            "label": "iCloud Drive",
            "root": icloud_root.display().to_string(),
            "path": icloud_root.join("LocalVault/Sync").display().to_string(),
        }));
    }

    let mut gdrive_roots: Vec<(String, PathBuf)> = Vec::new();
    let mut dropbox_roots: Vec<(String, PathBuf)> = Vec::new();
    let mut onedrive_roots: Vec<(String, PathBuf)> = Vec::new();

    let cloud_storage = home.join("Library/CloudStorage");
    if let Ok(entries) = std::fs::read_dir(&cloud_storage) {
        let mut names: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        names.sort();
        for entry_path in names {
            if !entry_path.is_dir() {
                continue;
            }
            let Some(name) = entry_path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if let Some(suffix) = name.strip_prefix("GoogleDrive-") {
                let root = if entry_path.join("My Drive").is_dir() {
                    entry_path.join("My Drive")
                } else if entry_path.join("Mon Drive").is_dir() {
                    entry_path.join("Mon Drive")
                } else {
                    entry_path.clone()
                };
                gdrive_roots.push((suffix.trim().to_string(), root));
            } else if name.starts_with("Dropbox") {
                let suffix = name
                    .strip_prefix("Dropbox-")
                    .unwrap_or("")
                    .trim()
                    .to_string();
                dropbox_roots.push((suffix, entry_path));
            } else if name.starts_with("OneDrive") {
                let suffix = name
                    .strip_prefix("OneDrive-")
                    .unwrap_or("")
                    .trim()
                    .to_string();
                onedrive_roots.push((suffix, entry_path));
            }
        }
    }

    if dropbox_roots.is_empty() && home.join("Dropbox").is_dir() {
        dropbox_roots.push((String::new(), home.join("Dropbox")));
    }

    let push_group = |out: &mut Vec<Value>,
                      id_prefix: &str,
                      base_label: &str,
                      items: Vec<(String, PathBuf)>| {
        let multiple = items.len() > 1;
        for (idx, (suffix, root)) in items.into_iter().enumerate() {
            let label = if multiple && !suffix.is_empty() {
                format!("{base_label} ({suffix})")
            } else if multiple {
                format!("{base_label} ({})", idx + 1)
            } else {
                base_label.to_string()
            };
            let id = if idx == 0 {
                id_prefix.to_string()
            } else {
                format!("{id_prefix}_{}", idx + 1)
            };
            out.push(json!({
                "id": id,
                "label": label,
                "root": root.display().to_string(),
                "path": root.join("LocalVault/Sync").display().to_string(),
            }));
        }
    };

    push_group(&mut providers, "google_drive", "Google Drive", gdrive_roots);
    push_group(&mut providers, "dropbox", "Dropbox", dropbox_roots);
    push_group(&mut providers, "onedrive", "OneDrive", onedrive_roots);

    providers
}

const FIRST_LOGIN_REQUIRED: &str =
    "Terminez la première connexion et la double authentification dans LocalVault.";

/// Refusal of a vault opened on a computer that has never been shown the account's two-factor
/// code; the app's unlock screens recognise it and ask for the code.
const NEW_DEVICE_NEEDS_TOTP: &str =
    "Nouvel appareil : saisissez le code 2FA du compte pour l'ouvrir ici.";

fn ui<T>(result: vault_core::Result<T>) -> Result<T, String> {
    result.map_err(|err| err.to_string())
}

fn wifi_escape(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace(';', "\\;")
        .replace(',', "\\,")
        .replace(':', "\\:")
        .replace('"', "\\\"")
}

fn wifi_qr_payload(ssid: &str, password: &str, security: &str) -> String {
    let sec_upper = security.trim().to_ascii_uppercase();
    let kind = if password.is_empty() || sec_upper == "NONE" || sec_upper == "OPEN" || sec_upper == "OUVERT" {
        "nopass"
    } else if sec_upper.contains("WEP") {
        "WEP"
    } else {
        "WPA"
    };
    format!(
        "WIFI:T:{kind};S:{};P:{};;",
        wifi_escape(ssid.trim()),
        wifi_escape(password),
    )
}

fn qr_svg(payload: &str) -> Result<String, String> {
    let code = qrcode::QrCode::new(payload.as_bytes()).map_err(|err| err.to_string())?;
    Ok(code
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(220, 220)
        .build())
}

fn default_true() -> bool {
    true
}

fn parse_uuid(value: &str) -> Result<Uuid, String> {
    Uuid::parse_str(value).map_err(|_| "identifiant invalide".to_string())
}

pub fn autolock_due(idle: Duration, auto_lock_minutes: u64) -> bool {
    if auto_lock_minutes == 0 {
        return false;
    }
    idle >= Duration::from_secs(auto_lock_minutes.saturating_mul(60))
}

fn resolve_downloads_dir(host: &dyn Host) -> Option<PathBuf> {
    if let Some(dir) = host.downloads_dir()
        && dir.is_dir()
    {
        return Some(dir);
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)?;
    let fallback = home.join("Downloads");
    fallback.is_dir().then_some(fallback)
}

fn scan_downloads_for_imports(downloads_dir: Option<&Path>, since_ms: Option<u64>) -> Value {
    let Some(dir) = downloads_dir else {
        return json!({ "downloads_dir": null, "candidates": [] });
    };
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    // Default lookback: 30 minutes so recently exported files appear immediately without surfacing old files.
    let cutoff_ms = since_ms.unwrap_or_else(|| now_ms.saturating_sub(30 * 60 * 1000));

    let Ok(entries) = std::fs::read_dir(dir) else {
        return json!({
            "downloads_dir": dir.display().to_string(),
            "candidates": [],
        });
    };

    let mut recent_files: Vec<(u64, PathBuf, String, String)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() || meta.len() == 0 || meta.len() > 25 * 1024 * 1024 {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()).map(str::to_string) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let Some(ext) = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
        else {
            continue;
        };
        if !matches!(ext.as_str(), "csv" | "1pux" | "cxf" | "json" | "zip") {
            continue;
        }
        let modified_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        if modified_ms < cutoff_ms {
            continue;
        }
        recent_files.push((modified_ms, path, name, ext));
    }

    recent_files.sort_by_key(|a| std::cmp::Reverse(a.0));
    recent_files.truncate(24);

    let mut candidates = Vec::new();
    for (modified_ms, path, name, ext) in recent_files {
        match ext.as_str() {
            "1pux" => {
                if let Ok(prev) = preview_1password_1pux_file(&path)
                    && prev.total_items > 0
                {
                    candidates.push(json!({
                        "kind": "1pux",
                        "path": path.display().to_string(),
                        "name": name,
                        "modified_ms": modified_ms,
                        "source_id": "1password",
                        "source_label": "1Password (.1pux)",
                        "total_items": prev.total_items,
                        "with_totp": 0,
                        "passkeys_count": prev.passkeys_count,
                    }));
                }
            }
            "cxf" | "json" => {
                if let Ok(prev) = preview_cxf_file(&path)
                    && prev.total_items > 0
                {
                    let label = if prev.exporter.trim().is_empty() {
                        "Apple / Passkeys (CXF)".to_string()
                    } else {
                        format!("{} (CXF)", prev.exporter)
                    };
                    candidates.push(json!({
                        "kind": "cxf",
                        "path": path.display().to_string(),
                        "name": name,
                        "modified_ms": modified_ms,
                        "source_id": "cxf",
                        "source_label": label,
                        "total_items": prev.total_items,
                        "with_totp": 0,
                        "passkeys_count": prev.passkeys_count,
                    }));
                }
            }
            "csv" => {
                if let Ok(prev) = preview_csv_file(&path)
                    && prev.total_items > 0
                {
                    candidates.push(json!({
                        "kind": "csv",
                        "path": path.display().to_string(),
                        "name": name,
                        "modified_ms": modified_ms,
                        "source_id": prev.source_id,
                        "source_label": prev.source_label,
                        "total_items": prev.total_items,
                        "with_totp": prev.with_totp,
                        "passkeys_count": 0,
                    }));
                }
            }
            "zip" => {
                if let Ok(prev) = preview_cxf_file(&path)
                    && prev.total_items > 0
                {
                    let label = if prev.exporter.trim().is_empty() {
                        "Apple / Passkeys (CXF)".to_string()
                    } else {
                        format!("{} (CXF)", prev.exporter)
                    };
                    candidates.push(json!({
                        "kind": "cxf",
                        "path": path.display().to_string(),
                        "name": name,
                        "modified_ms": modified_ms,
                        "source_id": "cxf",
                        "source_label": label,
                        "total_items": prev.total_items,
                        "with_totp": 0,
                        "passkeys_count": prev.passkeys_count,
                    }));
                } else if let Ok(prev) = preview_csv_file(&path)
                    && prev.total_items > 0
                {
                    candidates.push(json!({
                        "kind": "csv",
                        "path": path.display().to_string(),
                        "name": name,
                        "modified_ms": modified_ms,
                        "source_id": prev.source_id,
                        "source_label": prev.source_label,
                        "total_items": prev.total_items,
                        "with_totp": prev.with_totp,
                        "passkeys_count": 0,
                    }));
                }
            }
            _ => {}
        }
    }

    json!({
        "downloads_dir": dir.display().to_string(),
        "candidates": candidates,
    })
}

fn copy_text_to_clipboard(text: &str) -> bool {
    arboard::Clipboard::new()
        .and_then(|mut cb| cb.set_text(text.to_string()))
        .is_ok()
}

#[cfg(feature = "gpui-unlock")]
fn multi_import_allowed(store: &Store) -> Result<bool, String> {
    let vaults = ui(store.member_vaults())?;
    Ok(!vaults.is_empty() && vaults.iter().all(|v| v.access.desktop && v.role.can_write()))
}

#[cfg(feature = "gpui-unlock")]
fn check_import_destination(store: &Store, id: Uuid) -> Result<(), String> {
    if ui(store.list_vaults())?.iter().any(|v| v.id == id && v.access.desktop && v.role.can_write()) {
        Ok(())
    } else {
        Err("Vous ne pouvez pas importer dans ce coffre depuis cet ordinateur.".into())
    }
}

#[cfg(feature = "gpui-unlock")]
fn authenticator_preview(store: &Store, payload: &str) -> Result<(Value, Uuid, Vec<vault_core::GoogleAuthDecision>), String> {
    if payload.len() > 8192 { return Err("Code QR trop volumineux.".into()) }
    let batch = vault_core::parse_google_auth_qr(payload).map_err(|_| "Ce code QR ne contient pas d’export compatible.".to_string())?;
    let personal = ui(store.list_vaults())?.into_iter().find(|v| v.kind == vault_core::VaultKind::Personal && v.access.desktop && v.role.can_write())
        .ok_or("Coffre Personnel introuvable.")?.id;
    let mut labels = Vec::new();
    let mut decisions = Vec::new();
    for row in ui(store.preview_google_auth_entries(&batch.entries))? {
        // Never overwrite, attach to a guessed login or put a second factor in a shared vault.
        if row.is_hotp || row.suggested_action == "skip_duplicate"
            || row.issuer.trim().eq_ignore_ascii_case("LocalVault")
            || row.account.to_ascii_lowercase().starts_with("localvault:") { continue }
        let title = if row.issuer.is_empty() { row.account.clone() } else { row.issuer };
        labels.push(json!({"title": title, "account": row.account}));
        decisions.push(vault_core::GoogleAuthDecision {
            action: "create".into(), target_item_id: None, vault_id: None,
            title, username: row.account, totp_uri: row.totp_uri,
        });
    }
    Ok((json!({"entries":labels, "total":batch.entries.len(), "part":batch.batch_index.saturating_add(1), "parts":batch.batch_size}), personal, decisions))
}

fn open_browser_export_target(source: &str) -> Value {
    let key = source.trim().to_ascii_lowercase();
    // Pass only a fixed, browser-internal settings URL. Chrome keeps control of
    // authentication and export. A running Chrome forwards this to its own window.
    #[cfg(all(feature = "gpui-unlock", target_os = "macos"))]
    if key == "chrome" {
        use std::process::{Command as Process, Stdio};
        let chrome = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
        if let Ok(mut child) = Process::new(chrome).arg("chrome://password-manager/settings")
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
            std::thread::spawn(move || { let _ = child.wait(); });
            return json!({"launched":true,"direct":true});
        }
    }
    let (clipboard_url, launched) = match key.as_str() {
        "apple" | "safari" => {
            #[cfg(target_os = "macos")]
            let ok = std::process::Command::new("open")
                .args(["-a", "Passwords"])
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
                || std::process::Command::new("open")
                    .arg("x-apple.systempreferences:com.apple.Passwords-Settings.extension")
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false);
            #[cfg(not(target_os = "macos"))]
            let ok = false;
            (None, ok)
        }
        "chrome" => {
            let url = "chrome://password-manager/settings";
            let _ = copy_text_to_clipboard(url);
            #[cfg(target_os = "macos")]
            let ok = std::process::Command::new("open")
                .args(["-a", "Google Chrome"])
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            #[cfg(target_os = "windows")]
            let ok = std::process::Command::new("cmd")
                .args(["/C", "start", "", "chrome"])
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            #[cfg(all(unix, not(target_os = "macos")))]
            let ok = std::process::Command::new("google-chrome")
                .spawn()
                .is_ok();
            (Some(url), ok)
        }
        "brave" => {
            let url = "brave://password-manager/settings";
            let _ = copy_text_to_clipboard(url);
            #[cfg(target_os = "macos")]
            let ok = std::process::Command::new("open")
                .args(["-a", "Brave Browser"])
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            #[cfg(target_os = "windows")]
            let ok = std::process::Command::new("cmd")
                .args(["/C", "start", "", "brave"])
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            #[cfg(all(unix, not(target_os = "macos")))]
            let ok = std::process::Command::new("brave-browser")
                .spawn()
                .is_ok();
            (Some(url), ok)
        }
        "edge" => {
            let url = "edge://wallet/passwords";
            let _ = copy_text_to_clipboard(url);
            #[cfg(target_os = "macos")]
            let ok = std::process::Command::new("open")
                .args(["-a", "Microsoft Edge"])
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            #[cfg(target_os = "windows")]
            let ok = std::process::Command::new("cmd")
                .args(["/C", "start", "", "msedge"])
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            #[cfg(all(unix, not(target_os = "macos")))]
            let ok = std::process::Command::new("microsoft-edge")
                .spawn()
                .is_ok();
            (Some(url), ok)
        }
        "arc" => {
            let url = "arc://settings/passwords";
            let _ = copy_text_to_clipboard(url);
            #[cfg(target_os = "macos")]
            let ok = std::process::Command::new("open")
                .args(["-a", "Arc"])
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            #[cfg(not(target_os = "macos"))]
            let ok = false;
            (Some(url), ok)
        }
        "firefox" => {
            let url = "about:logins";
            let _ = copy_text_to_clipboard(url);
            #[cfg(target_os = "macos")]
            let ok = std::process::Command::new("open")
                .args(["-a", "Firefox"])
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            #[cfg(target_os = "windows")]
            let ok = std::process::Command::new("cmd")
                .args(["/C", "start", "", "firefox"])
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            #[cfg(all(unix, not(target_os = "macos")))]
            let ok = std::process::Command::new("firefox").spawn().is_ok();
            (Some(url), ok)
        }
        "1password" => {
            #[cfg(target_os = "macos")]
            let ok = std::process::Command::new("open")
                .args(["-a", "1Password"])
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            #[cfg(not(target_os = "macos"))]
            let ok = false;
            (None, ok)
        }
        _ => (None, false),
    };

    json!({
        "launched": launched,
        "clipboard_url": clipboard_url,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_unlock_request_settles_once() {
        let now = Instant::now();
        let request = |needs_verify: bool, approved: Option<bool>| BrowserUnlock {
            account_id: "acc".into(),
            created: now,
            needs_verify,
            approved,
        };
        let mut requests = HashMap::new();
        requests.insert("locked".to_string(), request(false, None));
        requests.insert("verify".to_string(), request(true, None));
        requests.insert("denied".to_string(), request(true, Some(false)));

        // A locked account settles as soon as the person unlocks it in the app.
        assert_eq!(
            poll_browser_unlock(&mut requests, "locked", now, |_| false),
            BrowserUnlockPoll::Pending
        );
        assert_eq!(
            poll_browser_unlock(&mut requests, "locked", now, |_| true),
            BrowserUnlockPoll::Unlocked("acc".into())
        );
        assert_eq!(
            poll_browser_unlock(&mut requests, "locked", now, |_| true),
            BrowserUnlockPoll::Expired
        );

        // An unlocked account still needs an explicit approval.
        assert_eq!(
            poll_browser_unlock(&mut requests, "verify", now, |_| true),
            BrowserUnlockPoll::Pending
        );
        requests.get_mut("verify").expect("request").approved = Some(true);
        assert_eq!(
            poll_browser_unlock(&mut requests, "verify", now, |_| true),
            BrowserUnlockPoll::Unlocked("acc".into())
        );

        assert_eq!(
            poll_browser_unlock(&mut requests, "denied", now, |_| true),
            BrowserUnlockPoll::Denied
        );

        requests.insert("old".to_string(), request(false, None));
        let later = now + BROWSER_UNLOCK_TTL;
        assert_eq!(
            poll_browser_unlock(&mut requests, "old", later, |_| true),
            BrowserUnlockPoll::Expired
        );
    }

    #[test]
    fn api_key_and_token_fields_are_never_used_as_login_password() {
        let field_in = |name: &str, section: &str| {
            json!({ "name": name, "value": "secret", "kind": "password", "section": section })
        };
        let field = |name: &str| field_in(name, "");
        let login = |fields: Value| -> Item {
            serde_json::from_value(json!({
                "id": Uuid::nil(), "vault_id": Uuid::nil(), "kind": "login", "title": "Site",
                "urls": [], "username": "", "password": "", "totp_uri": null, "notes": "",
                "custom_fields": fields, "deleted": false,
                "updated": { "ts": 0, "counter": 0, "actor": vec![0u8; 32] }, "key_version": 1
            }))
            .expect("item")
        };
        let keys = login(json!([
            field("Clé API"),
            field("Jeton d'accès"),
            field("Clé API ou jeton")
        ]));
        assert_eq!(effective_login_password(&keys), "");
        let imported = login(json!([
            field_in("Clé API", "Formulaire web"),
            field_in("Jeton d'accès", "Formulaire web")
        ]));
        assert_eq!(effective_login_password(&imported), "");
        let imported_password = login(json!([field_in("pwd", "Formulaire web")]));
        assert_eq!(effective_login_password(&imported_password), "secret");
        let with_password = login(json!([field("Clé API"), field("Mot de passe")]));
        assert_eq!(effective_login_password(&with_password), "secret");
    }

    fn test_state(settings: Settings) -> AppState {
        AppState {
            app_version: env!("CARGO_PKG_VERSION"),
            sessions: Mutex::new(HashMap::new()),
            lock_generation: std::sync::atomic::AtomicU64::new(0),
            last_activity: Mutex::new(Instant::now()),
            server: IpcServer::new(Default::default()),
            copied: Mutex::new(Copied {
                text: Zeroizing::new(String::new()),
                generation: 0,
            }),
            copy_generation: Mutex::new(0),
            settings: Mutex::new(settings.normalized()),
            master_unlocked_this_run: Mutex::new(HashSet::new()),
            ipc_unlock_failures: Mutex::new(Vec::new()),
            touch_awaiting_code: Mutex::new(None),
            totp_guard_failures: Mutex::new(HashMap::new()),
            touch_unlock_lock: tokio::sync::Mutex::new(()),
            host: Mutex::new(None),
            persist_settings: false,
            keep_awake: Mutex::new(macos::KeepAwake::default()),
            breached_counts: Mutex::new(HashMap::new()),
            hibp_last_checked_epoch: Mutex::new(0),
            tfa_overlay: Mutex::new(None),
            pending_failed_unlocks: Mutex::new(HashMap::new()),
            browser_unlocks: Mutex::new(HashMap::new()),
            projects: Arc::default(),
            agent_keys_memory: Mutex::new(HashMap::new()),
            locked_agent_reads: Mutex::new(Vec::new()),
            agent_guard: Default::default(),
        }
    }

    #[test]
    fn browser_account_order_does_not_deadlock_with_session_metadata() {
        let state = std::sync::Arc::new(test_state(Settings::default()));
        let start = std::sync::Arc::new(std::sync::Barrier::new(2));
        let (done, completed) = std::sync::mpsc::channel();
        let mut readers = Vec::new();
        for metadata in [true, false] {
            let state = state.clone();
            let start = start.clone();
            let done = done.clone();
            readers.push(std::thread::spawn(move || {
                start.wait();
                for _ in 0..256 {
                    if metadata {
                        let _sessions = state.sessions.lock().unwrap();
                        std::thread::yield_now();
                        account_meta(&state, PRIMARY_ACCOUNT_ID);
                    } else {
                        assert!(ordered_unlocked_account_ids(&state).is_empty());
                    }
                }
                done.send(()).unwrap();
            }));
        }
        drop(done);
        for _ in &readers {
            completed.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        for reader in readers {
            reader.join().unwrap();
        }
    }

    #[test]
    fn autolock_respects_minutes_and_never() {
        assert!(!autolock_due(Duration::from_secs(99_999), 0));
        assert!(!autolock_due(Duration::from_secs(299), 5));
        assert!(autolock_due(Duration::from_secs(300), 5));
    }

    #[test]
    fn device_unlock_policy_enforces_mode_and_periodic_master() {
        let mut settings = Settings::default();
        assert!(evaluate_device_unlock(&settings, true, false, 10_000).allowed);

        settings.unlock_with_device = "never".into();
        assert!(!evaluate_device_unlock(&settings, true, true, 10_000).allowed);

        settings.unlock_with_device = "after_master".into();
        assert!(!evaluate_device_unlock(&settings, true, false, 10_000).allowed);
        assert!(evaluate_device_unlock(&settings, true, true, 10_000).allowed);

        settings.unlock_with_device = "always".into();
        settings.require_master_password_days = 7;
        settings.last_master_unlock_epoch = 1_000;
        assert!(evaluate_device_unlock(&settings, true, false, 1_000 + 6 * 86_400).allowed);
        assert!(!evaluate_device_unlock(&settings, true, false, 1_000 + 7 * 86_400).allowed);
    }

    #[test]
    fn wifi_qr_escapes_special_chars() {
        assert_eq!(
            wifi_qr_payload("Maison;5G", "a:b\\c", "WPA3"),
            "WIFI:T:WPA;S:Maison\\;5G;P:a\\:b\\\\c;;"
        );
        assert_eq!(
            wifi_qr_payload("Invite", "", "WPA2"),
            "WIFI:T:nopass;S:Invite;P:;;"
        );
    }

    #[test]
    fn ipc_refuses_secrets_while_locked() {
        let state = test_state(Settings::default());
        let reply = handle_ipc(&state, json!({"id": 7, "cmd": "reveal", "item_id": "x"})).unwrap();
        assert_eq!(reply["ok"], false);
        assert_eq!(reply["unlocked"], false);
        assert!(reply.get("password").is_none());
    }

    #[test]
    fn ipc_refuses_mcp_when_disabled_in_settings() {
        let state = test_state(Settings {
            mcp_enabled: false,
            ..Settings::default()
        });
        let reply = handle_ipc(
            &state,
            json!({"id": 8, "client": "mcp", "cmd": "vaults"}),
        )
        .unwrap();
        assert_eq!(reply["ok"], false);
        assert!(
            reply["error"]
                .as_str()
                .unwrap_or("")
                .contains("désactivée")
        );
    }

    #[test]
    fn import_commands_deserialize_with_exact_ui_tags() {
        let payloads = [
            json!({ "cmd": "pick_import_file" }),
            json!({ "cmd": "preview_1pux", "path": "/tmp/export.1pux" }),
            json!({
                "cmd": "import_1pux",
                "path": "/tmp/export.1pux",
                "mode": "preserve",
                "vault_id": null,
                "delete_source": false
            }),
            json!({
                "cmd": "import_csv",
                "vault_id": "00000000-0000-0000-0000-000000000000",
                "csv": "title,password\nA,B"
            }),
            json!({
                "cmd": "import_csv_file",
                "vault_id": "00000000-0000-0000-0000-000000000000",
                "path": "/tmp/export.csv",
                "delete_source": true
            }),
            json!({ "cmd": "preview_csv", "path": "/tmp/export.csv" }),
            json!({ "cmd": "preview_csv", "csv": "name,url,username,password\nA,https://a.com,u,p" }),
            json!({ "cmd": "scan_downloads_imports", "since_ms": 1700000000000u64 }),
            json!({ "cmd": "open_browser_export", "source": "chrome" }),
        ];
        for payload in payloads {
            serde_json::from_value::<Command>(payload.clone())
                .unwrap_or_else(|err| panic!("échec désérialisation {payload}: {err}"));
        }

        // Verify scan_downloads_for_imports detects password CSVs and ignores random CSVs.
        let tmp = std::env::temp_dir().join(format!("localvault-dl-scan-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(
            tmp.join("chrome-passwords.csv"),
            "name,url,username,password,note\nStripe,https://stripe.com,me@example.com,pass123,\n",
        )
        .unwrap();
        std::fs::write(
            tmp.join("releve-banque.csv"),
            "Date,Montant,Libelle\n2026-12-01,-12.00,Cafe\n",
        )
        .unwrap();
        let scanned = scan_downloads_for_imports(Some(&tmp), Some(0));
        let candidates = scanned["candidates"].as_array().unwrap();
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0]["name"], "chrome-passwords.csv");
        assert_eq!(candidates[0]["source_id"], "chrome");
        assert_eq!(candidates[0]["total_items"], 1);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn autofill_profiles_redacts_secrets_and_filters_vaults() {
        let db_path =
            std::env::temp_dir().join(format!("localvault-profiles-{}.db", Uuid::new_v4()));
        let mut store = Store::create(
            &db_path,
            "mot-de-passe-test",
            &KdfParams {
                memory_kib: 8 * 1024,
                iterations: 1,
                parallelism: 1,
            },
        )
        .unwrap();
        let personal = store.ensure_personal_vault().unwrap();
        let other = store.create_vault("Équipe", VaultKind::Shared).unwrap();
        store
            .put_item(
                personal,
                ItemDraft {
                    id: None,
                    kind: ItemKind::Card,
                    title: "Carte Principale".into(),
                    urls: Vec::new(),
                    username: String::new(),
                    password: Zeroizing::new(String::new()),
                    totp_uri: None,
                    notes: Zeroizing::new(String::new()),
                    custom_fields: vec![
                        CustomField {
                            name: "Numéro".into(),
                            value: Zeroizing::new("4111 2222 3333 4242".into()),
                            kind: "text".into(),
                            section: String::new(),
                        },
                        CustomField {
                            name: "N° de vérification".into(),
                            value: Zeroizing::new("987".into()),
                            kind: "password".into(),
                            section: String::new(),
                        },
                        CustomField {
                            name: "Date d'expiration".into(),
                            value: Zeroizing::new("08 / 2029".into()),
                            kind: "text".into(),
                            section: String::new(),
                        },
                    ],
                    tags: Vec::new(),
                    favorite: true,
                    attachments: Vec::new(),
                    passkeys: Vec::new(),
                },
            )
            .unwrap();
        store
            .put_item(
                other,
                ItemDraft {
                    id: None,
                    kind: ItemKind::Identity,
                    title: "Profil Demo".into(),
                    urls: Vec::new(),
                    username: String::new(),
                    password: Zeroizing::new(String::new()),
                    totp_uri: None,
                    notes: Zeroizing::new(String::new()),
                    custom_fields: vec![
                        CustomField {
                            name: "Prénom".into(),
                            value: Zeroizing::new("Alex".into()),
                            kind: "text".into(),
                            section: String::new(),
                        },
                        CustomField {
                            name: "Nom".into(),
                            value: Zeroizing::new("Martin".into()),
                            kind: "text".into(),
                            section: String::new(),
                        },
                        CustomField {
                            name: "E-mail".into(),
                            value: Zeroizing::new("alex@example.com".into()),
                            kind: "email".into(),
                            section: String::new(),
                        },
                    ],
                    tags: Vec::new(),
                    favorite: false,
                    attachments: Vec::new(),
                    passkeys: Vec::new(),
                },
            )
            .unwrap();

        let mut all = store.list_all_items().unwrap();
        let identity = all.iter_mut().find(|i| i.kind == ItemKind::Identity).unwrap();
        identity.custom_fields.push(CustomField {
            name: "Code PIN".into(),
            value: Zeroizing::new("hidden-pin".into()),
            kind: "password".into(),
            section: String::new(),
        });
        identity.custom_fields.push(CustomField {
            name: "Mot de passe habituel".into(),
            value: Zeroizing::new(String::new()),
            kind: "password".into(),
            section: String::new(),
        });
        assert_eq!(autofill_profiles_json(&all, None)["identities"][0]["has_usual_password"], false);
        let identity = all.iter_mut().find(|i| i.kind == ItemKind::Identity).unwrap();
        identity.custom_fields.last_mut().unwrap().value = Zeroizing::new("private-test-value".into());
        let profiles = autofill_profiles_json(&all, None);
        let serialized = profiles.to_string();
        assert_eq!(profiles["identities"][0]["has_usual_password"], true);
        assert!(!serialized.contains("private-test-value"));
        assert!(!serialized.contains("hidden-pin"));
        assert!(!serialized.contains("4111 2222"));
        assert!(!serialized.contains("\"987\""));
        assert!(profiles["cards"][0].get("cvv").is_none());
        assert!(profiles["cards"][0].get("custom_fields").is_none());
        assert_eq!(profiles["cards"][0]["brand"], "Visa");
        assert_eq!(profiles["cards"][0]["last4"], "4242");
        assert_eq!(profiles["identities"][0]["subtitle"], "Alex Martin · alex@example.com");

        let only_personal: HashSet<Uuid> = [personal].into_iter().collect();
        let filtered = autofill_profiles_json(&all, Some(&only_personal));
        assert_eq!(filtered["cards"].as_array().unwrap().len(), 1);
        assert!(filtered["identities"].as_array().unwrap().is_empty());
        let _ = std::fs::remove_file(&db_path);
    }

    #[test]
    fn normalize_totp_uri_accepts_base32_and_otpauth() {
        let from_b32 = normalize_totp_uri("jbsw y3dp ehpk 3pxp", "MonApp", "alice@example.com")
            .expect("Base32 valid");
        assert!(from_b32.starts_with("otpauth://totp/MonApp:alice%40example.com?secret=JBSWY3DPEHPK3PXP"));
        assert_eq!(totp_now(&from_b32).unwrap().code.len(), 6);

        let from_uri = normalize_totp_uri(
            "otpauth://totp/MonApp:alice@example.com?secret=JBSWY3DPEHPK3PXP&issuer=MonApp",
            "MonApp",
            "alice@example.com",
        )
        .expect("otpauth valid");
        assert!(from_uri.starts_with("otpauth://totp/"));
        assert!(normalize_totp_uri("pas-valide", "MonApp", "").is_err());
    }

    #[tokio::test]
    async fn ipc_save_and_reveal_preserve_item_id_without_request_id_collision() {
        let db_path = std::env::temp_dir().join(format!("lv-ipc-id-{}.db", Uuid::new_v4()));
        let peers_path = std::env::temp_dir().join(format!("lv-ipc-peers-{}.db", Uuid::new_v4()));
        let mut store =
            Store::create(&db_path, "master-pass-1234", &KdfParams::default()).unwrap();
        let vault_id = store.ensure_personal_vault().unwrap();
        let mut options = NodeOptions::new("test-mac", peers_path.clone());
        options.auto_sync = false;
        let node = Node::bind(store, options).await.unwrap();
        let state = test_state(Settings::default());
        state.sessions.lock().unwrap().insert(
            PRIMARY_ACCOUNT_ID.to_string(),
            Session {
                node,
                path: db_path.clone(),
            },
        );

        let saved = handle_ipc(
            &state,
            json!({
                "id": 999999,
                "cmd": "save",
                "vault_id": vault_id.to_string(),
                "kind": "login",
                "title": "MonSite",
                "username": "alice@example.com",
                "password": "secret-password",
                "totp_uri": "JBSWY3DPEHPK3PXP",
            }),
        )
        .unwrap();
        assert_eq!(saved["id"], 999999);
        let item_id = saved["item_id"].as_str().expect("item_id UUID");
        assert!(Uuid::parse_str(item_id).is_ok());
        assert_eq!(saved["totp"].as_str().unwrap().len(), 6);

        let revealed = handle_ipc(
            &state,
            json!({
                "id": 888888,
                "cmd": "reveal",
                "item_id": item_id,
            }),
        )
        .unwrap();
        assert_eq!(revealed["id"], 888888);
        assert_eq!(revealed["item_id"].as_str().unwrap(), item_id);
        assert_eq!(revealed["totp"].as_str().unwrap().len(), 6);

        let wrong_account = handle_ipc(
            &state,
            json!({
                "cmd": "save", "scope_account_id": "unavailable",
                "vault_id": vault_id, "item_id": item_id, "recovery_codes": [],
            }),
        )
        .unwrap();
        assert_eq!(wrong_account["ok"], false);
        let scoped = handle_ipc(
            &state,
            json!({
                "cmd": "save", "scope_account_id": PRIMARY_ACCOUNT_ID,
                "vault_id": vault_id, "item_id": item_id, "recovery_codes": [],
            }),
        )
        .unwrap();
        assert_eq!(scoped["ok"], true);
        assert_eq!(scoped["account_id"], PRIMARY_ACCOUNT_ID);
        assert_eq!(scoped["vault_id"], vault_id.to_string());

        // Save recovery codes without clobbering existing fields
        let with_codes = handle_ipc(
            &state,
            json!({
                "id": 777777,
                "cmd": "save",
                "item_id": item_id,
                "recovery_codes": [
                    { "code": "AAAA1-BBBB2", "used": false },
                    { "code": "CCCC3-DDDD4", "used": true },
                ],
            }),
        )
        .unwrap();
        assert_eq!(with_codes["ok"], true);
        let revealed2 = handle_ipc(
            &state,
            json!({ "id": 777778, "cmd": "reveal", "item_id": item_id }),
        )
        .unwrap();
        assert_eq!(revealed2["username"], "alice@example.com");
        let rec_field = revealed2["custom_fields"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["kind"] == "recovery_codes")
            .expect("recovery_codes field present");
        assert!(rec_field["value"].as_str().unwrap().contains("AAAA1-BBBB2"));

        // Favorite, archive, delete IPC actions
        let fav = handle_ipc(
            &state,
            json!({ "id": 777779, "cmd": "set_favorite", "item_id": item_id, "favorite": true }),
        )
        .unwrap();
        assert_eq!(fav["favorite"], true);

        let arch = handle_ipc(
            &state,
            json!({ "id": 777780, "cmd": "archive_item", "item_id": item_id, "archived": true }),
        )
        .unwrap();
        assert_eq!(arch["archived"], true);

        let del = handle_ipc(
            &state,
            json!({ "id": 777781, "cmd": "delete_item", "item_id": item_id }),
        )
        .unwrap();
        assert_eq!(del["deleted"], true);

        let _ = std::fs::remove_file(&db_path);
        let _ = std::fs::remove_file(&peers_path);
    }

    #[tokio::test]
    async fn multi_account_copy_preserves_original_in_personal_and_reaches_other_account() {
        let dir = std::env::temp_dir().join(format!("lv-multi-acc-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db1 = dir.join("acc1.db");
        let peers1 = dir.join("acc1.peers.db");
        let db2 = dir.join("acc2.db");
        let peers2 = dir.join("acc2.peers.db");

        let mut store1 = Store::create(&db1, "pass-one-1234", &KdfParams::default()).unwrap();
        let personal1 = store1.ensure_personal_vault().unwrap();
        let shared1 = store1.create_vault("Équipe Alpha", VaultKind::Shared).unwrap();
        let orig = store1
            .put_item(
                personal1,
                ItemDraft {
                    id: None,
                    kind: ItemKind::Login,
                    title: "GitHub".into(),
                    urls: vec!["https://github.com".into()],
                    username: "dev@example.com".into(),
                    password: Zeroizing::new("super-secret-42".into()),
                    totp_uri: Some(Zeroizing::new(
                        "otpauth://totp/GitHub:dev@example.com?secret=JBSWY3DPEHPK3PXP&issuer=GitHub"
                            .into(),
                    )),
                    notes: Zeroizing::new("Accès principal".into()),
                    custom_fields: vec![CustomField {
                        name: "Clé API".into(),
                        value: Zeroizing::new("tok_test_123".into()),
                        kind: "concealed".into(),
                        section: String::new(),
                    }],
                    tags: vec!["dev".into()],
                    favorite: true,
                    attachments: Vec::new(),
                    passkeys: Vec::new(),
                },
            )
            .unwrap();

        let mut store2 = Store::create(&db2, "pass-two-1234", &KdfParams::default()).unwrap();
        let _personal2 = store2.ensure_personal_vault().unwrap();
        let shared2 = store2.create_vault("Partenaire", VaultKind::Shared).unwrap();

        let mut opts1 = NodeOptions::new("mac-1", peers1);
        opts1.auto_sync = false;
        let node1 = Node::bind(store1, opts1).await.unwrap();

        let mut opts2 = NodeOptions::new("mac-2", peers2);
        opts2.auto_sync = false;
        let node2 = Node::bind(store2, opts2).await.unwrap();

        let settings = Settings {
            accounts: vec![
                AccountRecord {
                    id: PRIMARY_ACCOUNT_ID.into(),
                    name: "Compte Principal".into(),
                    email: "principal@example.com".into(),
                    color: "blue".into(),
                    db_path: db1.display().to_string(),
                    sync_folder_path: String::new(),
                },
                AccountRecord {
                    id: "acc-partner".into(),
                    name: "Compte Partenaire".into(),
                    email: "partner@example.com".into(),
                    color: "emerald".into(),
                    db_path: db2.display().to_string(),
                    sync_folder_path: String::new(),
                },
            ],
            ..Settings::default()
        };
        let state = test_state(settings);
        state.sessions.lock().unwrap().insert(
            PRIMARY_ACCOUNT_ID.into(),
            Session {
                node: node1,
                path: db1.clone(),
            },
        );
        state.sessions.lock().unwrap().insert(
            "acc-partner".into(),
            Session {
                node: node2,
                path: db2.clone(),
            },
        );

        // Verify IPC sees vaults across both unlocked accounts
        let vaults_reply = handle_ipc(&state, json!({ "id": 1, "cmd": "vaults" })).unwrap();
        assert_eq!(vaults_reply["vaults"].as_array().unwrap().len(), 4);

        // Copy item from personal1 -> shared1 (same account) and shared2 (other account)
        let (_, source_item) = with_item_store(&state, orig.id, |acc, s| {
            Ok((acc.to_string(), ui(s.get_item_any(orig.id))?))
        })
        .unwrap();
        for target_vid in [shared1, shared2] {
            let draft = ItemDraft {
                id: None,
                kind: source_item.kind,
                title: source_item.title.clone(),
                urls: source_item.urls.clone(),
                username: source_item.username.clone(),
                password: source_item.password.clone(),
                totp_uri: source_item.totp_uri.clone(),
                notes: source_item.notes.clone(),
                custom_fields: source_item.custom_fields.clone(),
                tags: source_item.tags.clone(),
                favorite: source_item.favorite,
                attachments: source_item.attachments.clone(),
                passkeys: source_item.passkeys.clone(),
            };
            with_vault_store_mut(&state, target_vid, |s| {
                ui(s.put_item(target_vid, draft))
            })
            .unwrap();
        }

        // Original is still in personal1
        let orig_items = with_vault_store(&state, personal1, |_, s| ui(s.list_items(personal1))).unwrap();
        assert_eq!(orig_items.len(), 1);
        assert_eq!(orig_items[0].id, orig.id);

        // Both target vaults received full copies including TOTP & custom fields
        for target_vid in [shared1, shared2] {
            let copied = with_vault_store(&state, target_vid, |_, s| ui(s.list_items(target_vid))).unwrap();
            assert_eq!(copied.len(), 1);
            assert_ne!(copied[0].id, orig.id);
            assert_eq!(copied[0].title, "GitHub");
            assert_eq!(copied[0].password.as_str(), "super-secret-42");
            assert!(copied[0].totp_uri.is_some());
            assert_eq!(copied[0].custom_fields.len(), 1);
        }

        // Verify new multi-account commands deserialize cleanly
        for payload in [
            json!({ "cmd": "add_account", "name": "Organisation", "password": "secret-password" }),
            json!({ "cmd": "join_account", "name": "Partenaire", "password": "secret-password", "payload": "{}" }),
            json!({ "cmd": "copy_item_to_vaults", "item_id": orig.id.to_string(), "target_vault_ids": [shared1.to_string()] }),
            json!({ "cmd": "lock", "account_id": "acc-partner" }),
            json!({ "cmd": "lock" }),
        ] {
            serde_json::from_value::<Command>(payload.clone())
                .unwrap_or_else(|err| panic!("échec désérialisation {payload}: {err}"));
        }

        lock_account(&state, None).await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn agents_read_a_vault_left_open_to_them_while_the_app_is_locked() {
        let dir = std::env::temp_dir().join(format!("lv-agent-open-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("vault.db");
        let mut store = Store::create(&db, "master-pass-1234", &KdfParams::default()).unwrap();
        let personal = store.ensure_personal_vault().unwrap();
        let agents = store.create_vault("Agents", VaultKind::Shared).unwrap();
        let draft = |title: &str, url: &str, password: &str| ItemDraft {
            id: None,
            kind: ItemKind::Login,
            title: title.into(),
            urls: vec![url.into()],
            username: "admin@example.com".into(),
            password: Zeroizing::new(password.into()),
            totp_uri: None,
            notes: Zeroizing::new(String::new()),
            custom_fields: Vec::new(),
            tags: Vec::new(),
            favorite: false,
            attachments: Vec::new(),
            passkeys: Vec::new(),
        };
        let mut entry = draft("Site admin", "https://admin.example.com", "agent-secret");
        let seed = vault_core::generate_totp_secret().unwrap();
        entry.totp_uri = Some(Zeroizing::new(vault_core::build_totp_otpauth_uri("Example", "test", &seed)));
        let shared = store.put_item(agents, entry).unwrap();
        let private = store
            .put_item(personal, draft("Banque", "https://bank.example.com", "private"))
            .unwrap();
        let mut opts = NodeOptions::new("mac-test", dir.join("peers.db"));
        opts.auto_sync = false;
        let node = Node::bind(store, opts).await.unwrap();
        let settings = Settings {
            mcp_enabled: true,
            accounts: vec![AccountRecord {
                id: PRIMARY_ACCOUNT_ID.into(),
                name: "Compte".into(),
                email: "owner@example.com".into(),
                color: "blue".into(),
                db_path: db.display().to_string(),
                sync_folder_path: String::new(),
            }],
            ..Settings::default()
        };
        let state = test_state(settings);
        state
            .sessions
            .lock()
            .unwrap()
            .insert(PRIMARY_ACCOUNT_ID.into(), Session { node, path: db.clone() });

        let check_code_only = |reply: &Value| {
            assert!(reply.get("totp_uri").is_none());
            assert!(!reply.to_string().contains(seed.as_str()));
            assert_eq!(reply["totp"].as_str().unwrap().len(), 6);
        };
        use mcp_policy::{Access, Decision, Permission, Policy};
        let check_permissions = |locked: bool| {
            let call = |cmd: &str, field: &str, access: &mut Access| {
                handle_ipc_inner(&state, &json!({
                    "id": 8, "client": "mcp", "cmd": cmd, "field": field, "item_id": shared.id,
                    "confirm": true, "approved": true
                }), access).unwrap()
            };
            let mut policy = Policy::default();
            let mut attempt = Access::new(policy.clone());
            assert_eq!(call("reveal", "", &mut attempt)["ok"], false);
            let prompt = attempt.prompt().unwrap();
            assert!(prompt.contains("2FA") && prompt.contains("mots de passe"));
            attempt.approve();
            let confirmed = call("reveal", "", &mut attempt);
            check_code_only(&confirmed);
            assert_eq!(confirmed["password"], "agent-secret");
            let scope = agents.to_string();
            policy.set(Some(&scope), Permission::Totp, Decision::Deny);
            policy.set(None, Permission::Password, Decision::Allow);
            let mut no_code = Access::new(policy.clone());
            let details = call("reveal", "", &mut no_code);
            assert_eq!(details["password"], "agent-secret");
            assert!(details.as_object().unwrap().keys().all(|key| !key.starts_with("totp")));
            assert_eq!(call("totp", "", &mut no_code)["ok"], false);
            if !locked {
                assert_eq!(call("mcp_get_field", "totp", &mut no_code)["ok"], false);
                assert_eq!(call("mcp_get_field", "password", &mut no_code)["value"], "agent-secret");
            }
            assert!(no_code.prompt().is_none());
            policy.set(Some(&scope), Permission::Password, Decision::Deny);
            policy.set(Some(&scope), Permission::Totp, Decision::Allow);
            let mut no_password = Access::new(policy.clone());
            let details = call("reveal", "", &mut no_password);
            check_code_only(&details);
            assert!(!details.to_string().contains("agent-secret"));
            for key in ["password", "custom_fields", "notes"] { assert!(details.get(key).is_none()); }
            if !locked {
                for name in ["password","notes","custom"] {
                    assert_eq!(call("mcp_get_field", name, &mut no_password)["ok"], false);
                }
            }
            policy.set(Some(&scope), Permission::Search, Decision::Deny);
            let mut restricted = Access::new(policy);
            let list = handle_ipc_inner(&state, &json!({
                "id": 8, "client":"mcp", "cmd":"search", "query":"admin"
            }), &mut restricted).unwrap();
            let ids: Vec<_> = list["items"].as_array().unwrap().iter().map(|row| row["id"].clone()).collect();
            // The same username appears in the personal vault. Only that vault
            // should match while unlocked, and it closes along with the app.
            let expected = if locked { Vec::new() } else { vec![json!(private.id)] };
            assert_eq!(ids, expected);
        };
        check_permissions(false);
        let without_code = with_account_store_mut(&state, PRIMARY_ACCOUNT_ID, |store| {
            let mut plain = draft("Example", "https://example.org", "test-only");
            plain.username.clear();
            ui(store.put_item(agents, plain))
        }).unwrap();
        let missing_code = || {
            let answer = agent_call(&state, json!({ "cmd": "totp", "item_id": without_code.id }));
            assert_eq!(answer["error"], "code 2FA absent");
        };
        missing_code();
        with_account_store(&state, PRIMARY_ACCOUNT_ID, |store| {
            let events = ui(store.list_activity(500))?;
            let id = without_code.id.to_string();
            assert!(!events.iter().any(|event| event.kind == mcp_tools::AGENT_ACTIVITY_KIND
                && event.item_id.as_ref() == Some(&id)));
            Ok(())
        }).unwrap();
        let open_reply = handle_ipc(
            &state,
            json!({ "id": 0, "client": "mcp", "cmd": "reveal", "item_id": shared.id.to_string() }),
        ).unwrap();
        check_code_only(&open_reply);
        assert!(agent_open::set_open(&state, personal, true).is_err());
        agent_open::set_open(&state, agents, true).unwrap();
        state.settings.lock().unwrap().mcp_block_when_locked = true;
        missing_code(); // The switch does not affect an unlocked session.
        lock_account(&state, None).await;
        for cmd in ["vaults", "list_items", "search", "reveal", "totp"] {
            let denied = agent_call(&state, json!({ "cmd": cmd, "item_id": shared.id }));
            assert_eq!(denied["ok"], false, "{cmd}");
            assert_eq!(denied["error"], "coffre verrouillé");
        }
        assert!(state.locked_agent_reads.lock().unwrap().is_empty());
        state.settings.lock().unwrap().mcp_block_when_locked = false;
        // A locked vault may be readable, but never delegates a project POST.
        let mut project = json!({"cmd":"project_run","client":"mcp","vault_id":agents,"project":"sample","action":"test"});
        project[vault_native_host::PEER_KEY_FIELD]=json!("b".repeat(64));
        assert!(projects::dispatch(&state,&project).await.is_err());
        missing_code();
        assert!(state.locked_agent_reads.lock().unwrap().is_empty());

        let found = handle_ipc(
            &state,
            json!({ "id": 1, "client": "mcp", "cmd": "search", "query": "admin.example.com" }),
        )
        .unwrap();
        let items = found["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["id"], shared.id.to_string());
        let revealed = handle_ipc(
            &state,
            json!({ "id": 2, "client": "mcp", "cmd": "reveal", "item_id": shared.id.to_string() }),
        )
        .unwrap();
        assert_eq!(revealed["password"], "agent-secret");
        check_code_only(&revealed);
        let refused = handle_ipc(
            &state,
            json!({ "id": 3, "client": "mcp", "cmd": "reveal", "item_id": private.id.to_string() }),
        )
        .unwrap();
        assert_eq!(refused["ok"], false);
        let browser = handle_ipc(&state, json!({ "id": 4, "cmd": "list_items" })).unwrap();
        assert_eq!(browser["error"], "coffre verrouillé");
        assert_eq!(state.locked_agent_reads.lock().unwrap().len(), 1);
        check_permissions(true);
        // Only the three successful reads above should add audit events.
        assert_eq!(state.locked_agent_reads.lock().unwrap().len(), 4);

        agent_open::forget_account(&state, PRIMARY_ACCOUNT_ID).unwrap();
        assert!(state.settings.lock().unwrap().agent_open_vaults.is_empty());
        let closed = handle_ipc(
            &state,
            json!({ "id": 5, "client": "mcp", "cmd": "list_items" }),
        )
        .unwrap();
        assert_eq!(closed["error"], "coffre verrouillé");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn provider_batch_updates_the_login_and_keeps_unresolved_keys_for_retry() {
        let dir = std::env::temp_dir().join(format!("lv-provider-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("vault.db");
        let mut store = Store::create(&db, &Uuid::new_v4().to_string(), &KdfParams::default()).unwrap();
        let personal = store.ensure_personal_vault().unwrap();
        let login = ItemDraft {
            id: None, kind: ItemKind::Login, title: "MonApp".into(),
            urls: vec!["https://accounts.monapp.example".into()], username: "member@example.org".into(),
            password: Zeroizing::new(Uuid::new_v4().to_string()), totp_uri: None, notes: Default::default(),
            custom_fields: Vec::new(), tags: Vec::new(), favorite: false, attachments: Vec::new(), passkeys: Vec::new(),
        };
        let item = store.put_item(personal, login.clone()).unwrap();
        let mut opts = NodeOptions::new("provider-test", dir.join("peers.db"));
        opts.auto_sync = false;
        let node = Node::bind(store, opts).await.unwrap();
        let state = test_state(Settings::default());
        let id = PRIMARY_ACCOUNT_ID;
        assert!(!state.accepts_provider_queue(id));
        state.sessions.lock().unwrap().insert(id.into(), Session { node, path: db });
        assert!(state.accepts_provider_queue(id));
        assert!(!state.accepts_provider_queue("another"));
        let material = Uuid::new_v4().simple().to_string();
        let batch = |credential: &str| json!({
            "version": {"major": 1, "minor": 0}, "exporter": "LocalVault macOS AutoFill",
            "accounts": [{"id": "localvault-macos-autofill", "items": [{
                "id": credential, "title": "MonApp", "scope": {"urls": ["https://monapp.example"]},
                "credentials": [{"type":"passkey", "rpId":"monapp.example", "rpName":"MonApp",
                    "userName":"member@example.org", "userHandle":"AQ", "credentialId":credential, "key":material}]
            }]}]
        }).to_string();
        assert!(apply_provider_batch(&state, "another", &batch("AQ")).is_err());
        assert!(apply_provider_batch(&state, id, "invalid").is_err());
        let metadata = batch("AQ").replace(&material, "");
        assert!(apply_provider_batch(&state, id, &metadata).unwrap().is_empty());
        let incomplete = batch("AQ").replace(r#""userHandle":"AQ""#, r#""userHandle":"""#);
        assert!(apply_provider_batch(&state, id, &incomplete).unwrap().is_empty());
        let known = vec![("monapp.example".to_owned(), "AQ".to_owned())];
        assert_eq!(apply_provider_batch(&state, id, &batch("AQ")).unwrap(), known);
        assert_eq!(apply_provider_batch(&state, id, &batch("AQ")).unwrap(), known);
        let conflict = batch("AQ").replace(&material, &Uuid::new_v4().simple().to_string());
        assert!(apply_provider_batch(&state, id, &conflict).unwrap().is_empty());
        with_account_store_mut(&state, id, |store| {
            let saved = store.get_item(item.id).unwrap();
            assert_eq!(saved.passkeys.len(), 1);
            assert!(saved.password == item.password);
            store.put_item(personal, login).unwrap();
            Ok(())
        }).unwrap();
        assert!(apply_provider_batch(&state, id, &batch("Ag")).unwrap().is_empty());
        let mut mixed: Value = serde_json::from_str(&batch("Ag")).unwrap();
        let other: Value = serde_json::from_str(&batch("Aw").replace("member@", "other@")).unwrap();
        mixed["accounts"][0]["items"].as_array_mut().unwrap().push(other["accounts"][0]["items"][0].clone());
        let accepted = apply_provider_batch(&state, id, &mixed.to_string()).unwrap();
        assert_eq!(accepted, vec![("monapp.example".to_owned(), "Aw".to_owned())]);
        {
            let mut settings = state.settings.lock().unwrap();
            let mut other = settings.accounts[0].clone();
            other.id = "another".into();
            settings.accounts.push(other);
        }
        assert!(!state.accepts_provider_queue(id));
        lock_account(&state, None).await;
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn browser_creates_a_vault_only_in_the_confirmed_writable_account() {
        let dir = std::env::temp_dir().join(format!("lv-create-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("vault.db");
        let mut store = Store::create(&db, &Uuid::new_v4().to_string(), &KdfParams::default()).unwrap();
        let personal = store.ensure_personal_vault().unwrap();
        let mut opts = NodeOptions::new("mac-test", dir.join("peers.db"));
        opts.auto_sync = false;
        let node = Node::bind(store, opts).await.unwrap();
        let state = test_state(Settings::default());
        state.sessions.lock().unwrap().insert(
            PRIMARY_ACCOUNT_ID.into(), Session { node, path: db },
        );
        let request = json!({"cmd":"create_save_vault", "account_id":PRIMARY_ACCOUNT_ID,
            "vault_id":personal, "title":"  Project  "});
        for (key, value) in [
            ("account_id", json!("locked")), ("vault_id", json!(Uuid::new_v4())),
            ("scope_account_id", json!(PRIMARY_ACCOUNT_ID)), ("vault_ids", json!([personal])),
            ("title", json!("  ")), ("title", json!("a".repeat(101))), ("client", json!("mcp")),
        ] {
            let mut refused = request.clone();
            refused[key] = value;
            assert_eq!(handle_ipc(&state, refused).unwrap()["ok"], false, "{key}");
        }
        state.settings.lock().unwrap().browser_restricted_mode = true;
        assert_eq!(handle_ipc(&state, request.clone()).unwrap()["ok"], false);
        state.settings.lock().unwrap().browser_restricted_mode = false;
        let reply = handle_ipc(&state, request.clone()).unwrap();
        assert_eq!(reply["ok"], true);
        assert_eq!(reply["account_id"], PRIMARY_ACCOUNT_ID);
        assert_eq!(handle_ipc(&state, request).unwrap()["ok"], false);
        let catalog = handle_ipc(&state, json!({"cmd":"save_vaults"})).unwrap();
        assert_eq!(catalog["can_create_vault"], true);
        let vaults = catalog["vaults"].as_array().unwrap();
        assert_eq!(vaults.len(), 2);
        assert!(vaults.iter().any(|v| v["id"] == reply["vault_id"] && v["name"] == "Project"));
        let mut login = json!({"cmd":"save", "kind":"login", "scope_account_id":"locked",
            "vault_id":reply["vault_id"], "title":"Demo", "username":"demo@example.org",
            "url":"https://example.org", "password":"Test-Entry"});
        assert_eq!(handle_ipc(&state, login.clone()).unwrap()["ok"], false);
        login["scope_account_id"] = json!(PRIMARY_ACCOUNT_ID);
        assert_eq!(handle_ipc(&state, login).unwrap()["ok"], true);
        lock_account(&state, None).await;
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn touch_id_over_the_browser_settles_only_the_live_request() {
        let state = test_state(Settings::default());
        let settle = |outcome: Result<(), String>, generation: u64| {
            state.browser_unlocks.lock().unwrap().insert("demo".into(), BrowserUnlock {
                account_id: PRIMARY_ACCOUNT_ID.into(),
                created: Instant::now(),
                needs_verify: true,
                approved: None,
            });
            let mut window = false;
            settle_browser_verification(&state, "demo", generation, outcome, || window = true);
            (state.browser_unlocks.lock().unwrap()["demo"].approved, window)
        };
        let now = state.generation();
        assert_eq!(settle(Ok(()), now), (Some(true), false));
        assert_eq!(settle(Err("Touch ID annulé. Saisissez votre mot de passe.".into()), now), (Some(false), false));
        assert_eq!(settle(Err("Saisissez votre mot de passe.".into()), now), (None, true));
        // The app was locked while the prompt was open.
        assert_eq!(settle(Ok(()), now.wrapping_add(1)), (Some(false), false));
        // The page gave up: nothing to approve, no window.
        state.browser_unlocks.lock().unwrap().clear();
        let mut window = false;
        settle_browser_verification(&state, "demo", now, Err("Saisissez votre mot de passe.".into()), || window = true);
        assert!(!window && state.browser_unlocks.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn browser_registers_and_signs_in_the_selected_vault() {
        let dir = std::env::temp_dir().join(format!("lv-passkey-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("vault.db");
        let mut store = Store::create(&db, &Uuid::new_v4().to_string(), &KdfParams::default()).unwrap();
        let personal = store.ensure_personal_vault().unwrap();
        let shared = store.create_vault("Demo", VaultKind::Shared).unwrap();
        let mut opts = NodeOptions::new("mac-test", dir.join("peers.db"));
        opts.auto_sync = false;
        let node = Node::bind(store, opts).await.unwrap();
        let state = test_state(Settings::default());
        state.sessions.lock().unwrap().insert(
            PRIMARY_ACCOUNT_ID.into(), Session { node, path: db },
        );
        let mut request = json!({
            "cmd":"passkey_register", "account_id":PRIMARY_ACCOUNT_ID,
            "rp_id":"monapp.example", "origin":"https://accounts.monapp.example",
            "rp_name":"MonApp", "user_name":"member@example.org",
            "user_handle_b64":"AQ", "challenge_b64":"Ag", "new_item":true,
            "vault_id":shared, "vault_ids":[personal]
        });
        assert_eq!(handle_ipc(&state, request.clone()).unwrap()["ok"], false);
        request["vault_ids"] = json!([shared]);
        request["scope_account_id"] = json!("unrelated");
        assert_eq!(handle_ipc(&state, request.clone()).unwrap()["ok"], false);
        request["scope_account_id"] = json!(PRIMARY_ACCOUNT_ID);
        let first = handle_ipc(&state, request.clone()).unwrap();
        assert_eq!(first["ok"], true);
        assert_eq!(first["vault_id"], json!(shared));
        let mut signup = request.clone();
        signup["user_name"] = json!("member_0001");
        for (email, saved) in [("demo@example.org", Some("demo@example.org")), ("not an address", None)] {
            signup["email"] = json!(email);
            let reply = handle_ipc(&state, signup.clone()).unwrap();
            let id = parse_uuid(reply["item_id"].as_str().unwrap()).unwrap();
            let item = with_account_store(&state, PRIMARY_ACCOUNT_ID, |store| ui(store.get_item(id))).unwrap();
            assert_eq!(item.username, "member_0001");
            assert_eq!(login_email(&item), saved);
            with_account_store_mut(&state, PRIMARY_ACCOUNT_ID, |store| ui(store.delete_item(id))).unwrap();
        }
        request["item_id"] = first["item_id"].clone();
        assert_eq!(handle_ipc(&state, request.clone()).unwrap()["ok"], false);
        request["new_item"] = json!(false);
        let second = handle_ipc(&state, request.clone()).unwrap();
        assert_eq!(second["ok"], true);
        assert_eq!(second["item_id"], first["item_id"]);
        assert_ne!(second["credential_id_b64"], first["credential_id_b64"]);
        request["cmd"] = json!("passkey_list");
        let list = handle_ipc(&state, request.clone()).unwrap();
        assert_eq!(list["passkeys"].as_array().unwrap().len(), 2);
        let flags = |response: &Value| {
            vault_core::decode_b64_flexible(response["authenticator_data_b64"].as_str().unwrap()).unwrap()[32]
        };
        assert_eq!(flags(&first) & 0x04, 0);
        request["cmd"] = json!("passkey_sign");
        request["credential_id"] = second["credential_id_b64"].clone();
        request["verification_required"] = json!(true);
        request["verification_id"] = json!("demo");
        request["user_verified"] = json!(true);
        assert_eq!(handle_ipc(&state, request.clone()).unwrap()["ok"], false);
        state.browser_unlocks.lock().unwrap().insert("demo".into(), BrowserUnlock {
            account_id: PRIMARY_ACCOUNT_ID.into(),
            created: Instant::now(),
            needs_verify: true,
            approved: None,
        });
        assert_eq!(handle_ipc(&state, request.clone()).unwrap()["pending"], true);
        approve_browser_unlock(&state, "demo").unwrap();
        let signed = handle_ipc(&state, request.clone()).unwrap();
        assert_ne!(flags(&signed) & 0x04, 0);
        assert_eq!(handle_ipc(&state, request).unwrap()["ok"], false);
        assert_eq!(signed["ok"], true);
        assert_eq!(signed["credential_id_b64"], second["credential_id_b64"]);
        lock_account(&state, None).await;
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn ipc_browser_restriction_and_autofill_fill_enforce_domain_and_hide_secrets() {
        let dir = std::env::temp_dir().join(format!("lv-restrict-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("vault.db");
        let peers = dir.join("peers.db");

        let mut store = Store::create(&db, "master-pass-1234", &KdfParams::default()).unwrap();
        let personal = store.ensure_personal_vault().unwrap();
        let team_vault = store.create_vault("Poste Équipe", VaultKind::Shared).unwrap();

        let personal_item = store
            .put_item(
                personal,
                ItemDraft {
                    id: None,
                    kind: ItemKind::Login,
                    title: "Banque Privée".into(),
                    urls: vec!["https://banque.example.org".into()],
                    username: "owner@example.org".into(),
                    password: Zeroizing::new("secret-banque".into()),
                    totp_uri: None,
                    notes: Zeroizing::new(String::new()),
                    custom_fields: Vec::new(),
                    tags: Vec::new(),
                    favorite: false,
                    attachments: Vec::new(),
                    passkeys: Vec::new(),
                },
            )
            .unwrap();

        let team_item = store
            .put_item(
                team_vault,
                ItemDraft {
                    id: None,
                    kind: ItemKind::Login,
                    title: "Portail Réservations".into(),
                    urls: vec!["https://resa.example.com/login".into()],
                    username: "equipe@example.com".into(),
                    password: Zeroizing::new("secret-equipe".into()),
                    totp_uri: None,
                    notes: Zeroizing::new("Confidentiel".into()),
                    custom_fields: vec![
                        CustomField {
                            name: "Reference".into(),
                            value: Zeroizing::new("public".into()),
                            kind: "text".into(),
                            section: String::new(),
                        },
                        CustomField {
                            name: "Answer".into(),
                            value: Zeroizing::new("private-answer".into()),
                            kind: "security".into(),
                            section: String::new(),
                        },
                    ],
                    tags: Vec::new(),
                    favorite: false,
                    attachments: Vec::new(),
                    passkeys: Vec::new(),
                },
            )
            .unwrap();

        let mut opts = NodeOptions::new("mac-test", peers);
        opts.auto_sync = false;
        let node = Node::bind(store, opts).await.unwrap();

        let settings = Settings {
            browser_restricted_mode: true,
            browser_allowed_vault_ids: vec![team_vault.to_string()],
            browser_autofill_only: true,
            browser_hide_page_eye: true,
            ..Settings::default()
        };
        let state = test_state(settings);
        state.sessions.lock().unwrap().insert(
            PRIMARY_ACCOUNT_ID.into(),
            Session {
                node,
                path: db.clone(),
            },
        );

        // Vaults list only exposes allowed vault even if extension requests personal
        let vaults = handle_ipc(
            &state,
            json!({ "id": 1, "cmd": "vaults", "vault_ids": [personal.to_string(), team_vault.to_string()] }),
        )
        .unwrap();
        assert_eq!(vaults["vaults"].as_array().unwrap().len(), 1);
        assert_eq!(vaults["scoped_recovery_save"], true);
        assert_eq!(vaults["vaults"][0]["id"], team_vault.to_string());

        // list_items returns empty in autofill_only mode
        let listed = handle_ipc(&state, json!({ "id": 2, "cmd": "list_items" })).unwrap();
        assert!(listed["items"].as_array().unwrap().is_empty());

        // matches returns only team_item for its domain, never personal_item
        let matches_bank = handle_ipc(
            &state,
            json!({ "id": 3, "cmd": "matches", "url": "https://banque.example.org" }),
        )
        .unwrap();
        assert!(matches_bank["matches"].as_array().unwrap().is_empty());

        let matches_team = handle_ipc(
            &state,
            json!({ "id": 4, "cmd": "matches", "url": "https://resa.example.com/login" }),
        )
        .unwrap();
        assert_eq!(matches_team["matches"].as_array().unwrap().len(), 1);
        assert_eq!(matches_team["matches"][0]["autofill_only"], true);

        for (account, vault, count) in [
            (PRIMARY_ACCOUNT_ID, team_vault.to_string(), 1),
            ("disconnected", team_vault.to_string(), 0),
            (PRIMARY_ACCOUNT_ID, personal.to_string(), 0),
            (PRIMARY_ACCOUNT_ID, "invalid".into(), 0),
        ] {
            let result = handle_ipc(&state, json!({
                "cmd": "matches", "id": 40, "url": "https://resa.example.com/login",
                "scope_account_id": account, "vault_ids": [vault]
            })).unwrap();
            assert_eq!(result["matches"].as_array().unwrap().len(), count);
        }

        // reveal NEVER leaks password in autofill_only mode, and refuses unauthorized vault
        let reveal_personal = handle_ipc(
            &state,
            json!({ "id": 5, "cmd": "reveal", "item_id": personal_item.id.to_string() }),
        )
        .unwrap();
        assert_eq!(reveal_personal["ok"], false);

        let reveal_team = handle_ipc(
            &state,
            json!({ "id": 6, "cmd": "reveal", "item_id": team_item.id.to_string() }),
        )
        .unwrap();
        assert_eq!(reveal_team["ok"], true);
        assert_eq!(reveal_team["password"], "");
        assert_eq!(reveal_team["notes"], "");
        assert_eq!(reveal_team["autofill_only"], true);
        assert_eq!(reveal_team["custom_fields"].as_array().unwrap().len(), 1);
        assert_eq!(reveal_team["custom_fields"][0]["name"], "Reference");
        assert!(!reveal_team.to_string().contains("private-answer"));

        // autofill_fill refuses wrong domain and succeeds on matching domain
        let fill_wrong = handle_ipc(
            &state,
            json!({
                "id": 7,
                "cmd": "autofill_fill",
                "item_id": team_item.id.to_string(),
                "tab_url": "https://evil.example.net/login",
            }),
        )
        .unwrap();
        assert_eq!(fill_wrong["ok"], false);

        let fill_ok = handle_ipc(
            &state,
            json!({
                "id": 8,
                "cmd": "autofill_fill",
                "item_id": team_item.id.to_string(),
                "tab_url": "https://resa.example.com/login",
            }),
        )
        .unwrap();
        assert_eq!(fill_ok["ok"], true);
        assert_eq!(fill_ok["password"], "secret-equipe");
        assert_eq!(fill_ok["autofill_only"], true);
        assert_eq!(fill_ok["hide_page_eye"], true);

        lock_account(&state, None).await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_lock_during_guardian_download_leaves_the_destination_untouched() {
        let state = Arc::new(test_state(Settings::default()));
        let generation = state.generation();
        let path = std::env::temp_dir().join(format!("lv-restore-{}.db", Uuid::new_v4()));
        lock_account(&state, None).await;
        let result = restore_vault_bytes_and_open(
            &state, (generation, None), &[], None, None, None, Some(path.display().to_string()),
        ).await;
        assert_eq!(result, Err("coffre verrouillé".into()));
        assert!(!path.exists());
    }

    #[cfg(feature = "gpui-unlock")]
    #[tokio::test]
    async fn independent_browser_unlock_does_not_accept_another_session() {
        let (state, _, dir) = agent_test_state().await;
        state.settings.lock().unwrap().accounts.push(settings::AccountRecord {
            id: "another".into(), name: "Camille".into(), email: String::new(),
            color: "blue".into(), db_path: String::new(), sync_folder_path: String::new(),
        });
        let requested = browser_unlock_target(&state, &json!({ "account_id": "another" }));
        assert_eq!(requested, Some(("another".into(), false)));
        SCREEN_ACCOUNT.scope("another".into(), async {
            assert!(screen_nodes(&state).is_empty());
            assert_eq!(all_unlocked_nodes(&state).len(), 1);
        }).await;
        assert!(browser_unlock_target(&state, &json!({ "account_id": "unknown" })).is_none());
        assert!(!account_link::open_others(&state, state.generation()).await);
        assert!(state.session_node("another").is_none());
        lock_account(&state, None).await;
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn a_lock_during_a_browser_unlock_rejects_the_late_session() {
        let state = test_state(Settings::default());
        let generation = state.generation();
        let dir = std::env::temp_dir().join(format!("lv-ipc-lock-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("vault.db");
        let params = KdfParams { memory_kib: 8 * 1024, iterations: 1, parallelism: 1 };
        let store = Store::create(&path, "test-password", &params).unwrap();
        let mut options = NodeOptions::new("Test", dir.join("peers.db"));
        options.auto_sync = false;
        let node = Node::bind(store, options).await.unwrap();
        lock_account(&state, None).await;
        let late = keep_session(&state, PRIMARY_ACCOUNT_ID, node, &path, true, generation).await;
        assert_eq!(late, Err("coffre verrouillé".into()));
        assert!(state.session_node(PRIMARY_ACCOUNT_ID).is_none());
        assert!(state.master_unlocked_this_run.lock().unwrap().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(feature = "gpui-unlock")]
    #[tokio::test]
    async fn pairing_does_not_publish_a_session_before_the_first_code() {
        let dir = std::env::temp_dir().join(format!("lv-join-{}", Uuid::new_v4()));
        let path = dir.join("vault.db");
        let state = Arc::new(test_state(Settings::default()));
        let node = pairing_node(&state, PRIMARY_ACCOUNT_ID, &path, "test-password-only").await.unwrap();
        assert!(state.sessions.lock().unwrap().is_empty());
        assert!(!device::login_seen(&path));
        node.shutdown().await;
        drop(node);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn ipc_unlock_password_and_rate_limit_work() {
        let dir = std::env::temp_dir().join(format!("lv-ipc-unlock-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("vault.db");

        // Create vault then lock it
        {
            let mut store = Store::create(
                &db_path,
                "mon-mdp-maitre",
                &KdfParams {
                    memory_kib: 8 * 1024,
                    iterations: 1,
                    parallelism: 1,
                },
            )
            .unwrap();
            let _ = store.ensure_personal_vault().unwrap();
        }

        let mut settings = Settings::default();
        settings.accounts = vec![settings::AccountRecord {
            id: PRIMARY_ACCOUNT_ID.to_string(),
            name: "Principal".to_string(),
            email: String::new(),
            color: "#1A6DFF".to_string(),
            db_path: db_path.display().to_string(),
            sync_folder_path: String::new(),
        }];
        let state = Arc::new(test_state(settings));

        // Locked status exposes exists + touch_id_available + non-secret accounts preview
        let locked_status = handle_ipc_async(state.clone(), None, json!({ "id": 1, "cmd": "status" }))
            .await
            .unwrap();
        assert_eq!(locked_status["ok"], true);
        assert_eq!(locked_status["unlocked"], false);
        assert_eq!(locked_status["exists"], true);
        let accounts = locked_status["accounts"].as_array().expect("accounts array");
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0]["id"], PRIMARY_ACCOUNT_ID);
        assert_eq!(accounts[0]["name"], "Compte personnel");
        assert_eq!(accounts[0]["unlocked"], false);

        // A toolbar click cannot enroll a new computer or bring up system auth.
        #[cfg(feature = "gpui-unlock")]
        {
            let first_touch = handle_ipc_async(
                state.clone(),
                None,
                json!({ "id": 3, "cmd": "unlock_touch_id", "biometric_only": true }),
            )
            .await
            .unwrap();
            assert_eq!(first_touch["error"], FIRST_LOGIN_REQUIRED);
            assert_eq!(first_touch["unlocked"], false);
            assert!(state.session_node(PRIMARY_ACCOUNT_ID).is_none());
        }

        // MCP is refused for browser unlock commands
        let mcp_try = handle_ipc_async(
            state.clone(),
            None,
            json!({ "id": 2, "cmd": "unlock_password", "client": "mcp", "password": "mon-mdp-maitre" }),
        )
        .await
        .unwrap();
        assert_eq!(mcp_try["ok"], false);

        // Wrong password fails and hits rate limit after 5 attempts
        for attempt in 0..IPC_UNLOCK_MAX_ATTEMPTS {
            let bad = handle_ipc_async(
                state.clone(),
                None,
                json!({ "id": 10 + attempt, "cmd": "unlock_password", "password": "mauvais" }),
            )
            .await
            .unwrap();
            assert_eq!(bad["ok"], false);
        }
        let limited = handle_ipc_async(
            state.clone(),
            None,
            json!({ "id": 20, "cmd": "unlock_password", "password": "mon-mdp-maitre" }),
        )
        .await
        .unwrap();
        assert_eq!(limited["ok"], false);
        assert!(limited["error"].as_str().unwrap_or("").contains("Trop de tentatives"));

        // Reset failure window and verify real unlock works
        state.ipc_unlock_failures.lock().unwrap().clear();
        #[cfg(feature = "gpui-unlock")]
        {
            let refused = handle_ipc_async(
                state.clone(), None, json!({ "id": 21, "cmd": "unlock_password", "password": "mon-mdp-maitre" }),
            ).await.unwrap();
            assert_eq!(refused["error"], FIRST_LOGIN_REQUIRED);
            assert!(state.ipc_unlock_failures.lock().unwrap().is_empty());
            assert!(state.sessions.lock().unwrap().is_empty());
            let mut store = Store::open(&db_path, "mon-mdp-maitre").unwrap();
            store.set_device_id(&this_device_id().unwrap()).unwrap();
            let secret = generate_totp_secret().unwrap();
            let code = totp_now(&secret).unwrap().code;
            store.enable_account_totp("mon-mdp-maitre", &secret, &code).unwrap();
            device::remember_login(&db_path);
        }
        let ok = handle_ipc_async(
            state.clone(),
            None,
            json!({ "id": 21, "cmd": "unlock_password", "password": "mon-mdp-maitre" }),
        )
        .await
        .unwrap();
        assert_eq!(ok["ok"], true);
        assert_eq!(ok["unlocked"], true);

        // Even while Desktop is unlocked, force_verify must reject a wrong password (independent Chrome lock)
        let force_bad = handle_ipc_async(
            state.clone(),
            None,
            json!({ "id": 22, "cmd": "unlock_password", "password": "wrong", "force_verify": true }),
        )
        .await
        .unwrap();
        assert_eq!(force_bad["ok"], false);
        assert_eq!(force_bad["unlocked"], false);

        let force_ok = handle_ipc_async(
            state.clone(),
            None,
            json!({ "id": 23, "cmd": "unlock_password", "password": "mon-mdp-maitre", "force_verify": true }),
        )
        .await
        .unwrap();
        assert_eq!(force_ok["ok"], true);
        assert_eq!(force_ok["unlocked"], true);

        // IPC lock locks the desktop vault immediately
        let lock_res = handle_ipc_async(state.clone(), None, json!({ "id": 24, "cmd": "lock" }))
            .await
            .unwrap();
        assert_eq!(lock_res["ok"], true);
        assert_eq!(lock_res["unlocked"], false);
        let status_after_lock = handle_ipc_async(state.clone(), None, json!({ "id": 25, "cmd": "status" }))
            .await
            .unwrap();
        assert_eq!(status_after_lock["unlocked"], false);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn search_ranking_prioritizes_title_and_host_over_weak_matches() {
        let dir = std::env::temp_dir().join(format!("lv-search-rank-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut store = Store::create(
            &dir.join("vault.db"),
            "test-password",
            &KdfParams {
                memory_kib: 8 * 1024,
                iterations: 1,
                parallelism: 1,
            },
        )
        .unwrap();
        let personal = store.ensure_personal_vault().unwrap();

        let make_draft = |title: &str, url: &str, user: &str, field_name: &str| ItemDraft {
            id: None,
            kind: ItemKind::Login,
            title: title.into(),
            urls: if url.is_empty() {
                Vec::new()
            } else {
                vec![url.into()]
            },
            username: user.into(),
            password: Zeroizing::new("secret".into()),
            totp_uri: None,
            notes: Zeroizing::new(String::new()),
            custom_fields: if field_name.is_empty() {
                Vec::new()
            } else {
                vec![CustomField {
                    name: field_name.into(),
                    value: Zeroizing::new("val".into()),
                    kind: "text".into(),
                    section: String::new(),
                }]
            },
            attachments: Vec::new(),
            passkeys: Vec::new(),
            tags: Vec::new(),
            favorite: false,
        };

        store
            .put_item(
                personal,
                make_draft("global · Setup", "https://example.org", "u1", "Installation"),
            )
            .unwrap();
        store
            .put_item(
                personal,
                make_draft("http://alpha.example", "https://alpha.example/install", "u2", ""),
            )
            .unwrap();
        store
            .put_item(
                personal,
                make_draft("www.instagram.com", "https://www.instagram.com", "alex", ""),
            )
            .unwrap();
        store
            .put_item(
                personal,
                make_draft("www.instagram.com", "https://www.instagram.com", "compte2", ""),
            )
            .unwrap();
        store
            .put_item(
                personal,
                make_draft("Instagram", "https://instagram.com/login", "compte1", ""),
            )
            .unwrap();

        let all = store.list_all_items().unwrap();
        let ranked = rank_search_items(all, "insta");
        let pairs: Vec<(String, String)> = ranked
            .into_iter()
            .map(|it| (it.title, it.username))
            .collect();

        assert_eq!(pairs.len(), 5);
        assert_eq!(pairs[0], ("www.instagram.com".into(), "alex".into()));
        assert_eq!(pairs[1], ("Instagram".into(), "compte1".into()));
        assert_eq!(pairs[2], ("www.instagram.com".into(), "compte2".into()));
        assert_eq!(pairs[3].0, "http://alpha.example");
        assert_eq!(pairs[4].0, "global · Setup");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn url_matching_never_falls_back_to_text_search() {
        let dir = std::env::temp_dir().join(format!("lv-url-match-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut store = Store::create(
            &dir.join("vault.db"),
            "test-password",
            &KdfParams {
                memory_kib: 8 * 1024,
                iterations: 1,
                parallelism: 1,
            },
        )
        .unwrap();
        let personal = store.ensure_personal_vault().unwrap();

        store
            .put_item(
                personal,
                ItemDraft {
                    id: None,
                    kind: ItemKind::Login,
                    title: "https://github.com/org/repo".into(),
                    urls: vec!["https://other.example.com".into()],
                    username: "user".into(),
                    password: Zeroizing::new("secret".into()),
                    totp_uri: None,
                    notes: Zeroizing::new(String::new()),
                    custom_fields: Vec::new(),
                    attachments: Vec::new(),
                    passkeys: Vec::new(),
                    tags: Vec::new(),
                    favorite: false,
                },
            )
            .unwrap();
        store
            .put_item(
                personal,
                ItemDraft {
                    id: None,
                    kind: ItemKind::Login,
                    title: "GitHub".into(),
                    urls: vec!["https://github.com/login".into()],
                    username: "dev".into(),
                    password: Zeroizing::new("secret".into()),
                    totp_uri: None,
                    notes: Zeroizing::new(String::new()),
                    custom_fields: Vec::new(),
                    attachments: Vec::new(),
                    passkeys: Vec::new(),
                    tags: Vec::new(),
                    favorite: false,
                },
            )
            .unwrap();

        store
            .put_item(
                personal,
                ItemDraft {
                    id: None,
                    kind: ItemKind::Api,
                    title: "API".into(),
                    urls: vec!["https://github.com/login".into()],
                    username: "dev".into(),
                    password: Zeroizing::new("secret".into()),
                    totp_uri: None,
                    notes: Zeroizing::new(String::new()),
                    custom_fields: Vec::new(),
                    attachments: Vec::new(),
                    passkeys: Vec::new(),
                    tags: Vec::new(),
                    favorite: false,
                },
            )
            .unwrap();

        let empty_af = HashSet::new();
        let policy = SearchPolicy {
            allowed_vaults: None,
            account_id: "primary",
            account_name: "Perso",
            account_color: "blue",
            force_autofill_only: false,
            autofill_vaults: &empty_af,
        };

        let unmatched = match_items_by_url_with_policy(
            &store,
            "https://unrelated.example.net/https://github.com/org/repo",
            false,
            &policy,
        )
        .unwrap();
        assert!(unmatched.is_empty());

        let matched = match_items_by_url_with_policy(
            &store,
            "https://github.com/org/repo",
            false,
            &policy,
        )
        .unwrap();
        assert_eq!(matched.len(), 1);
        assert_eq!(matched[0]["title"], "GitHub");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn browser_email_is_scoped_to_the_matching_login_and_does_not_replace_its_handle() {
        let dir = std::env::temp_dir().join(format!("lv-email-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("test.db");
        let mut store = Store::create(&db, "test-fixture", &KdfParams::default()).unwrap();
        let personal = store.ensure_personal_vault().unwrap();
        let url = "https://portal.example.org/login";
        let field = |kind: &str, section: &str, value: &str| CustomField {
            name: "E-mail".into(),
            value: Zeroizing::new(value.into()),
            kind: kind.into(),
            section: section.into(),
        };
        let mut login = store.put_item(personal, ItemDraft {
            id: None,
            kind: ItemKind::Login,
            title: "Portal".into(),
            urls: vec![url.into()],
            username: "00123".into(),
            password: Zeroizing::new(String::new()),
            custom_fields: vec![
                field("password", "", "hidden@example.org"),
                field("email", "Contacts", "other@example.org"),
                field("email", "", "invalid"),
                field("email", "", " demo@example.org "),
            ],
            totp_uri: None,
            notes: Zeroizing::new(String::new()),
            tags: Vec::new(),
            favorite: false,
            attachments: Vec::new(),
            passkeys: Vec::new(),
        }).unwrap();
        login.custom_fields.pop();
        assert_eq!(login_email(&login), None);
        login.custom_fields.push(field("text", "", "legacy@example.org"));
        assert_eq!(login_email(&login), Some("legacy@example.org"));
        login.username = "primary@example.org".into();
        assert_eq!(login_email(&login), Some("primary@example.org"));

        let mut opts = NodeOptions::new("Test", dir.join("peers.db"));
        opts.auto_sync = false;
        let node = Node::bind(store, opts).await.unwrap();
        let state = test_state(Settings::default());
        state.sessions.lock().unwrap().insert(
            PRIMARY_ACCOUNT_ID.into(), Session { node, path: db },
        );
        for cmd in ["matches", "autofill_fill"] {
            let mut request = json!({
                "id": 1, "cmd": cmd, "url": url, "tab_url": url, "item_id": login.id
            });
            let regular = handle_ipc(&state, request.clone()).unwrap();
            assert!(!regular.to_string().contains("login_email"));
            request["include_login_email"] = json!(true);
            let reply = handle_ipc(&state, request).unwrap();
            let row = if cmd == "matches" { &reply["matches"][0] } else { &reply };
            assert_eq!(row["username"], "00123");
            assert_eq!(row["login_email"], "demo@example.org");
            assert!(row.get("custom_fields").is_none());
        }
        lock_account(&state, None).await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn ipc_save_cleans_url_dedups_host_and_preserves_existing_fields_and_attachments() {
        let dir = std::env::temp_dir().join(format!("lv-save-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("save-test.db");
        let mut store = Store::create(&db, "master-password-42", &KdfParams::default()).unwrap();
        let personal = store.ensure_personal_vault().unwrap();
        let orig = store
            .put_item(
                personal,
                ItemDraft {
                    id: None,
                    kind: ItemKind::Login,
                    title: "MonApp Perso".into(),
                    urls: vec!["https://www.monapp.example".into()],
                    username: "user@monapp.example".into(),
                    password: Zeroizing::new("old-secret".into()),
                    totp_uri: Some(Zeroizing::new(
                        "otpauth://totp/MonApp:user@monapp.example?secret=JBSWY3DPEHPK3PXP".into(),
                    )),
                    notes: Zeroizing::new("Note importante".into()),
                    custom_fields: Vec::new(),
                    tags: vec!["Perso".into()],
                    favorite: true,
                    attachments: vec![Attachment {
                        id: Uuid::new_v4(),
                        name: "recovery.pdf".into(),
                        mime: "application/pdf".into(),
                        size: 8,
                        data_b64: Zeroizing::new("JVBERi0xLjQ=".into()),
                    }],
                    passkeys: Vec::new(),
                },
            )
            .unwrap();

        let mut opts = NodeOptions::new("Mac Test", dir.join("peers.db"));
        opts.auto_sync = false;
        let node = Node::bind(store, opts).await.unwrap();
        let state = test_state(Settings::default());
        state.sessions.lock().unwrap().insert(
            PRIMARY_ACCOUNT_ID.into(),
            Session {
                node,
                path: db.clone(),
            },
        );

        let reply = handle_ipc(
            &state,
            json!({
                "id": 1,
                "cmd": "save",
                "item_id": orig.id.to_string(),
                "username": "example_active_session",
                "password": "new-secret-password",
                "url": "https://www.monapp.example/?crypted_string=volatile_token#frag"
            }),
        )
        .unwrap();
        assert_eq!(reply["updated"], true);

        let updated = with_item_store(&state, orig.id, |_, s| ui(s.get_item(orig.id))).unwrap();
        assert_eq!(updated.title, "MonApp Perso");
        assert_eq!(updated.username, "user@monapp.example");
        assert_eq!(updated.password.as_str(), "new-secret-password");
        assert_eq!(updated.urls, vec!["https://www.monapp.example".to_string()]);
        assert_eq!(updated.attachments.len(), 1);
        assert_eq!(updated.attachments[0].name, "recovery.pdf");
        assert!(updated.favorite);
        assert!(updated.totp_uri.is_some());

        let _ = handle_ipc(
            &state,
            json!({
                "id": 2,
                "cmd": "save",
                "item_id": orig.id.to_string(),
                "password": "new-secret-password-2",
                "url": "https://auth.monapp.example/oauth?state=xyz"
            }),
        )
        .unwrap();
        let updated2 = with_item_store(&state, orig.id, |_, s| ui(s.get_item(orig.id))).unwrap();
        assert_eq!(
            updated2.urls,
            vec![
                "https://www.monapp.example".to_string(),
                "https://auth.monapp.example".to_string(),
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn detect_cloud_sync_folders_lists_all_accounts_and_roots() {
        let dir = std::env::temp_dir().join(format!("lv-cloud-{}", uuid::Uuid::new_v4()));
        let icloud = dir.join("Library/Mobile Documents/com~apple~CloudDocs");
        let gd1 = dir.join("Library/CloudStorage/GoogleDrive-perso@example.com/Mon Drive");
        let gd2 = dir.join("Library/CloudStorage/GoogleDrive-work@example.com/My Drive");
        let dropbox = dir.join("Library/CloudStorage/Dropbox");
        std::fs::create_dir_all(&icloud).unwrap();
        std::fs::create_dir_all(&gd1).unwrap();
        std::fs::create_dir_all(&gd2).unwrap();
        std::fs::create_dir_all(&dropbox).unwrap();

        let providers = detect_cloud_sync_folders_in(&dir);
        assert_eq!(providers.len(), 4);
        assert_eq!(providers[0]["label"], "iCloud Drive");
        assert_eq!(providers[0]["root"], icloud.display().to_string());
        assert_eq!(providers[1]["label"], "Google Drive (perso@example.com)");
        assert_eq!(providers[1]["root"], gd1.display().to_string());
        assert_eq!(providers[2]["label"], "Google Drive (work@example.com)");
        assert_eq!(providers[2]["root"], gd2.display().to_string());
        assert_eq!(providers[3]["label"], "Dropbox");
        assert_eq!(providers[3]["root"], dropbox.display().to_string());

        let cmd_bare: Command = serde_json::from_value(json!({ "cmd": "pick_sync_folder" }))
            .expect("bare pick_sync_folder should deserialize");
        assert!(matches!(
            cmd_bare,
            Command::PickSyncFolder {
                initial_dir: None,
                title: None
            }
        ));
        let cmd_scoped: Command = serde_json::from_value(json!({
            "cmd": "pick_sync_folder",
            "initial_dir": gd1.display().to_string(),
            "title": "Choisir un dossier sur Google Drive"
        }))
        .expect("scoped pick_sync_folder should deserialize");
        assert!(matches!(
            cmd_scoped,
            Command::PickSyncFolder {
                initial_dir: Some(_),
                title: Some(_)
            }
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }

    pub(super) async fn agent_test_state() -> (AppState, Uuid, PathBuf) {
        let dir = std::env::temp_dir().join(format!("lv-agent-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("vault.db");
        let mut store = Store::create(&db, "master-pass-1234", &KdfParams::default()).unwrap();
        let vault_id = store.ensure_personal_vault().unwrap();
        let mut opts = NodeOptions::new("Mac Test", dir.join("peers.db"));
        opts.auto_sync = false;
        let node = Node::bind(store, opts).await.unwrap();
        let state = test_state(Settings {
            mcp_enabled: true,
            ..Settings::default()
        });
        state
            .sessions
            .lock()
            .unwrap()
            .insert(PRIMARY_ACCOUNT_ID.into(), Session { node, path: db });
        (state, vault_id, dir)
    }

    #[tokio::test]
    async fn mcp_grants_are_not_supplied_by_the_client_or_reused() {
        use mcp_policy::{Access, Decision, Permission, Policy};
        let (state, vault_id, dir) = agent_test_state().await;
        let mut create = json!({
            "cmd":"mcp_create_item", "client":"mcp", "title":"Test", "vault_id":vault_id,
            "approved": true, "password":"test-value"
        });
        let policy = Policy::default();
        let mut access = Access::new(policy.clone());
        let plan = handle_ipc_inner(&state, &create, &mut access).unwrap();
        assert_eq!(plan["status"], "plan");
        assert_eq!(plan["waits_for_touch_id"], true);
        assert!(access.prompt().is_none());
        create["confirm"] = json!(true);
        assert_eq!(handle_ipc_inner(&state, &create, &mut access).unwrap()["ok"], false);
        assert!(access.prompt().is_some());
        assert!(with_account_store(&state, PRIMARY_ACCOUNT_ID, |store| ui(store.list_items(vault_id))).unwrap().is_empty());
        access.approve();
        let created = handle_ipc_inner(&state, &create, &mut access).unwrap();
        assert_eq!(created["status"], "applied");
        let mut edit = json!({"cmd":"mcp_set_password", "client":"mcp", "item_id":created["item_id"], "confirm":true, "password":"replacement"});
        let mut fresh = Access::new(policy.clone());
        assert_eq!(handle_ipc_inner(&state, &edit, &mut fresh).unwrap()["ok"], false);
        assert!(fresh.prompt().is_some());
        edit["cmd"] = json!("mcp_delete_item");
        let mut fresh = Access::new(policy.clone());
        assert_eq!(handle_ipc_inner(&state, &edit, &mut fresh).unwrap()["ok"], false);
        assert!(fresh.prompt().is_none());
        let mut custom = policy;
        custom.set(Some(&vault_id.to_string()), Permission::Password, Decision::Deny);
        custom.set(None, Permission::Edit, Decision::Allow);
        let mut blocked = Access::new(custom);
        edit["cmd"] = json!("mcp_copy_item");
        assert_eq!(handle_ipc_inner(&state, &edit, &mut blocked).unwrap()["ok"], false);
        assert!(blocked.prompt().is_none());
        let items = with_account_store(&state, PRIMARY_ACCOUNT_ID, |store| ui(store.list_items(vault_id))).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].password.as_str(), "test-value");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn agent_call(state: &AppState, mut request: Value) -> Value {
        request["id"] = json!(1);
        request["client"] = json!("mcp");
        handle_ipc(state, request).unwrap()
    }

    #[tokio::test]
    async fn agent_threshold_locks_even_agent_readable_vaults_until_manual_unlock() {
        let (state, vault_id, dir) = agent_test_state().await;
        state.settings.lock().unwrap().agent_read_threshold = 3;
        let mut ids = Vec::new();
        for index in 0..4 {
            let item = agent_call(&state, json!({"cmd":"mcp_create_item","title":format!("Example {index}"),
                "vault_id":vault_id,"username":"sample","confirm":true}));
            ids.push(item["item_id"].clone());
        }
        let read = |index:usize| agent_call(&state,json!({"cmd":"reveal","item_id":ids[index]}));
        for index in [0,0,1] {
            assert_eq!(read(index)["ok"],true);
            assert!(!state.agents_suspended());
        }
        assert_eq!(read(2)["ok"],true);
        assert!(state.agents_suspended());
        assert_eq!(read(3)["ok"],false);
        for client in ["mcp", "browser"] {
            let denied = handle_ipc(&state, json!({"cmd":"matches","client":client})).unwrap();
            assert_eq!(denied["locked"], true);
            assert_eq!(denied["ok"], false);
            assert!(denied.get("matches").is_none());
            let status = handle_ipc(&state, json!({"cmd":"status","client":client})).unwrap();
            assert_eq!(status["unlocked"],false);
            assert_eq!(status["touch_id_available"],false);
        }
        assert!(state.agent_guard.take_alert());
        assert!(!state.agent_guard.take_alert());
        let rows = state.security_activity().unwrap();
        assert_eq!(rows.iter().filter(|row|row.3.kind=="agent_alert").count(),1);
        assert_eq!(rows.iter().filter(|row|row.3.is_usage()).count(),4);
        state.resume_agents().unwrap();
        assert_eq!(read(3)["ok"],true);
        assert!(!state.agents_suspended());
        lock_account(&state,None).await;
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn archived_title_search_is_read_only_scoped_and_mcp_only() {
        let (state, vault_id, dir) = agent_test_state().await;
        let other_id = with_account_store_mut(&state, PRIMARY_ACCOUNT_ID, |store| {
            ui(store.create_vault("Other", VaultKind::Shared))
        }).unwrap();
        for (target, title, archive) in [
            (vault_id, "Sample key", true), (other_id, "Other key", true),
            (vault_id, "Active key", false), (vault_id, "Unrelated", true),
        ] {
            let created = agent_call(&state, json!({
                "cmd": "mcp_create_item", "vault_id": target, "title": title,
                "username": "hidden-key", "confirm": true
            }));
            assert_eq!(created["status"], "applied");
            if archive {
                let archived = agent_call(&state, json!({
                    "cmd": "mcp_archive_item", "item_id": created["item_id"], "confirm": true
                }));
                assert_eq!(archived["status"], "applied");
            }
        }
        let request = json!({"cmd":"mcp_search_archived_titles", "vault_id":vault_id, "query":" KEY "});
        for _ in 0..2 {
            assert_eq!(agent_call(&state, request.clone()), json!({"id":1,"ok":true,"titles":["Sample key"]}));
        }
        assert_eq!(handle_ipc(&state, request).unwrap()["ok"], false);
        assert_eq!(agent_call(&state, json!({"cmd":"mcp_search_archived_titles", "query":"key"}))["ok"], false);
        assert_eq!(agent_call(&state, json!({"cmd":"mcp_search_archived_titles", "vault_id":vault_id, "query":" "}))["ok"], false);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn agent_changes_are_planned_then_applied_only_when_confirmed() {
        let (state, vault_id, dir) = agent_test_state().await;
        let create = json!({
            "cmd": "mcp_create_item",
            "vault_id": vault_id.to_string(),
            "kind": "api",
            "title": "MonApp API",
            "username": "deploy",
            "generate": { "length": 32 },
        });
        let planned = agent_call(&state, create.clone());
        assert_eq!(planned["status"], "plan", "{planned}");
        assert_eq!(planned["applied"], false);
        let listed = with_account_store(&state, PRIMARY_ACCOUNT_ID, |store| ui(store.list_items(vault_id))).unwrap();
        assert!(listed.is_empty(), "a plan must not change the vault");

        let mut confirmed = create;
        confirmed["confirm"] = json!(true);
        let created = agent_call(&state, confirmed);
        assert_eq!(created["status"], "applied", "{created}");
        let item_id = Uuid::parse_str(created["item_id"].as_str().unwrap()).unwrap();
        let item = with_item_store(&state, item_id, |_, store| ui(store.get_item(item_id))).unwrap();
        assert_eq!(item.password.chars().count(), 32);
        assert!(!created.to_string().contains(item.password.as_str()), "generated password returned");

        // The field asked for, and only it.
        let field = agent_call(&state, json!({ "cmd": "mcp_get_field", "item_id": item_id.to_string(), "field": "username" }));
        assert_eq!(field["value"], "deploy");

        // A new password keeps the previous one in the history.
        let changed = agent_call(&state, json!({
            "cmd": "mcp_set_password",
            "item_id": item_id.to_string(),
            "password": "next-secret-value",
            "confirm": true,
        }));
        assert_eq!(changed["status"], "applied", "{changed}");
        assert!(!changed.to_string().contains("next-secret-value"));
        let item_after = with_item_store(&state, item_id, |_, store| ui(store.get_item(item_id))).unwrap();
        assert_eq!(item_after.password.as_str(), "next-secret-value");
        let history: Vec<_> = item_after
            .custom_fields
            .iter()
            .filter(|field| field.section == "Anciens mots de passe")
            .collect();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].value.as_str(), item.password.as_str());
        assert_eq!(history[0].kind, "password");

        // Trash, then restore.
        let trashed = agent_call(&state, json!({ "cmd": "mcp_delete_item", "item_id": item_id.to_string(), "confirm": true }));
        assert_eq!(trashed["status"], "applied", "{trashed}");
        let restored = agent_call(&state, json!({ "cmd": "mcp_restore_item", "item_id": item_id.to_string(), "confirm": true }));
        assert_eq!(restored["status"], "applied", "{restored}");

        // Every step is in the agent's log, newest first.
        let log = agent_call(&state, json!({ "cmd": "mcp_audit_log" }));
        let actions: Vec<&str> = log["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|event| event["action"].as_str().unwrap())
            .collect();
        assert_eq!(actions.first(), Some(&"restored by an agent"), "{log}");
        assert!(actions.contains(&"created by an agent"));
        assert!(actions.contains(&"field “username” read by an agent"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn agent_commands_are_refused_to_other_clients_and_when_mcp_is_off() {
        let (state, vault_id, dir) = agent_test_state().await;
        let from_browser = handle_ipc(
            &state,
            json!({ "id": 1, "cmd": "mcp_create_item", "vault_id": vault_id.to_string(), "title": "X", "confirm": true }),
        )
        .unwrap();
        assert_eq!(from_browser["ok"], false);

        state.settings.lock().unwrap().mcp_enabled = false;
        let disabled = agent_call(&state, json!({ "cmd": "mcp_password_health" }));
        assert_eq!(disabled["ok"], false);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sensitive_agent_actions_wait_for_touch_id_only_when_applied() {
        let delete_plan = json!({ "permanent": true });
        let delete_now = json!({ "permanent": true, "confirm": true });
        let trash_now = json!({ "confirm": true });
        assert!(mcp_tools::touch_reason("mcp_delete_item", &delete_plan).is_none());
        assert!(mcp_tools::touch_reason("mcp_delete_item", &delete_now).is_some());
        assert!(mcp_tools::touch_reason("mcp_delete_item", &trash_now).is_none());
        assert!(mcp_tools::touch_reason("mcp_move_item", &trash_now).is_some());
        assert!(mcp_tools::touch_reason("mcp_get_attachment", &json!({})).is_some());
        assert!(mcp_tools::touch_reason("mcp_create_item", &trash_now).is_none());
    }
}

#[cfg(test)]
mod protected_restore_tests {
    use super::*;

    // By default both profiles and the transport directory are local and disposable.
    // Opt in to a mounted sync folder only for an explicitly requested round trip.
    #[test]
    fn backup_round_trip_in_a_fresh_profile_keeps_login_and_attachment() {
        use std::{fs, io::Write};
        struct TestFile(PathBuf);
        impl Drop for TestFile {
            fn drop(&mut self) {
                fs::remove_file(&self.0).expect("remove only the test snapshot");
            }
        }

        let root = std::env::temp_dir().join(format!("lv-profile-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let cloud = std::env::var_os("LV_TEST_BACKUP_DIRECTORY").map(PathBuf::from);
        let path = cloud.as_deref().unwrap_or(&root)
            .join(format!("LocalVault-test-{}.lvbk", Uuid::new_v4()));
        let secret = generate_totp_secret().unwrap();
        let credential = Zeroizing::new(Uuid::new_v4().to_string());
        let original_password = Zeroizing::new(Uuid::new_v4().to_string());
        let new_password = Zeroizing::new(Uuid::new_v4().to_string());
        let mut source = Store::create(&root.join("source.db"), &original_password, &KdfParams::testing()).unwrap();
        let past = now_epoch_secs() - 180;
        source.set_time_ms(past * 1000);
        let otp = vault_core::totp_for_base32_at(&secret, past).unwrap();
        source.enable_account_totp(&original_password, &secret, &otp).unwrap();
        let vault = source.ensure_personal_vault().unwrap();
        let contents = b"LocalVault synthetic attachment";
        let item = source.put_item(vault, vault_core::ItemDraft {
            id: None, kind: vault_core::ItemKind::Login, title: "Synthetic login".into(),
            urls: vec!["https://example.invalid".into()], username: "test@example.invalid".into(),
            password: credential.clone(), totp_uri: None, notes: Zeroizing::new(String::new()),
            custom_fields: Vec::new(), tags: Vec::new(), favorite: false, passkeys: Vec::new(),
            attachments: vec![vault_core::Attachment::from_bytes("example.txt", None, contents).unwrap()],
        }).unwrap().id;
        let key = source.create_recovery_code().unwrap();
        let bytes = source.export_auto_backup().unwrap();
        drop(source);
        for value in [credential.as_bytes(), contents.as_slice(), secret.as_bytes(), key.as_bytes(), b"test@example.invalid"] {
            assert!(!bytes.windows(value.len()).any(|part| part == value));
        }
        let mut output = fs::File::create_new(&path).unwrap();
        let snapshot = TestFile(path);
        output.write_all(&bytes).unwrap();
        output.sync_all().unwrap();
        drop(output);
        if cloud.is_some() {
            eprintln!("Test snapshot ready: {}", snapshot.0.file_name().unwrap().to_string_lossy());
            std::thread::sleep(std::time::Duration::from_secs(45));
        }
        let fresh = root.join("fresh").join("vault.db");
        let downloaded = root.join("download.lvbk");
        fs::copy(&snapshot.0, &downloaded).unwrap();
        assert!(fs::read(&downloaded).unwrap() == bytes);
        drop(snapshot);
        let code = totp_now(&secret).unwrap().code;
        restore_on_new_device(&fresh, &downloaded, &new_password, Some(key.to_string()), "fresh", &code).unwrap();
        let restored = Store::open(&fresh, &new_password).unwrap();
        let login = restored.get_item(item).unwrap();
        assert!(login.password.as_str() == credential.as_str());
        assert_eq!(login.attachments.len(), 1);
        assert!(login.attachments[0].decode_bytes().unwrap().as_slice() == contents);
        drop(restored);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn password_restore_without_kit_requires_authenticator_and_empty_destination() {
        let dir = std::env::temp_dir().join(format!("lv-password-{}", Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("backup.lvbk");
        let dest = dir.join("new.db");
        let password = Zeroizing::new(Uuid::new_v4().to_string());
        let mut source = Store::create(&dir.join("source.db"), &password, &KdfParams::testing()).unwrap();
        let vault = source.ensure_personal_vault().unwrap();
        let restore = |pass: &str, otp: &str| restore_on_new_device(&dest, &file, pass, None, "fresh", otp);
        std::fs::write(&file, source.export_auto_backup().unwrap()).unwrap();
        assert!(restore(&password, "000000").is_err());
        assert!(!dest.exists());

        let secret = generate_totp_secret().unwrap();
        let past = now_epoch_secs() - 180;
        source.set_time_ms(past * 1000);
        let expired = vault_core::totp_for_base32_at(&secret, past).unwrap();
        source.enable_account_totp(&password, &secret, &expired).unwrap();
        let without_kit = source.export_auto_backup().unwrap();
        source.create_recovery_code().unwrap();
        std::fs::write(&file, source.export_auto_backup().unwrap()).unwrap();
        drop(source);
        let current = || totp_now(&secret).unwrap().code;
        assert!(restore(&password, &current()).is_err());
        assert!(!dest.exists());
        std::fs::write(&file, without_kit).unwrap();
        assert!(restore("wrong", &current()).is_err());
        assert!(restore(&password, "").is_err());
        assert!(restore(&password, "invalid").is_err());
        assert!(!dest.exists());
        let accepted = current();
        restore(&password, &accepted).unwrap();
        let mut restored = Store::open(&dest, &password).unwrap();
        assert_eq!(restored.list_vaults().unwrap()[0].id, vault);
        assert!(restored.has_account_totp().unwrap().is_some());
        restored.set_device_id("fresh").unwrap();
        assert!(!restored.needs_totp_on_this_device().unwrap());
        restored.set_device_id("other").unwrap();
        assert!(restored.needs_totp_on_this_device().unwrap());
        assert!(!restored.verify_account_totp(&accepted).unwrap());
        drop(restored);
        assert!(restore(&password, &current()).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn new_device_validates_before_publication_and_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("lv-restore-{}", Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let db = dir.join("source.db");
        let file = dir.join("external.lvbk");
        let dest = dir.join("new.db");
        let password = "test-only-password";
        let secret = generate_totp_secret().unwrap();
        let mut store = Store::create(&db, password, &KdfParams::testing()).unwrap();
        let past = now_epoch_secs() - 90;
        store.set_time_ms(past * 1000);
        let otp = vault_core::totp_for_base32_at(&secret, past).unwrap();
        store.enable_account_totp(password, &secret, &otp).unwrap();
        store.ensure_personal_vault().unwrap();
        let key = store.create_recovery_code().unwrap();
        std::fs::write(&file, store.export_auto_backup().unwrap()).unwrap();
        drop(store);
        assert!(restore_on_new_device(&dest, &file, password, Some(key.to_string()), "new", "").is_err());
        assert!(!dest.exists());
        assert!(restore_on_new_device(&dest, &file, password, Some(key.to_string()), "new", &otp).is_err());
        assert!(!dest.exists());
        let current = totp_now(&secret).unwrap().code;
        let other = loop {
            let candidate = totp_now(&generate_totp_secret().unwrap()).unwrap().code;
            if (-1..=1).all(|offset| vault_core::totp_for_base32_at(&secret, now_epoch_secs().saturating_add_signed(offset * 30)).unwrap() != candidate) {
                break candidate;
            }
        };
        assert!(restore_on_new_device(&dest, &file, password, Some(key.to_string()), "new", &other).is_err());
        assert!(!dest.exists());
        assert!(restore_on_new_device(&dest, &file, password, Some("invalid".into()), "new", &current).is_err());
        assert!(!dest.exists());
        #[cfg(feature = "gpui-unlock")]
        assert!(!device::login_seen(&dest));
        let new_password = "new-password-only-for-test";
        restore_on_new_device(&dest, &file, new_password, Some(key.to_string()), "new", &current).unwrap();
        #[cfg(feature = "gpui-unlock")]
        assert!(device::login_seen(&dest));
        assert!(restore_on_new_device(&dest, &file, password, Some(key.to_string()), "new", &current).is_err());
        assert!(Store::open(&dest, password).is_err());
        let mut restored = Store::open(&dest, new_password).unwrap();
        assert!(!restored.verify_account_totp(&current).unwrap());
        let next = now_epoch_secs() + 90;
        restored.set_time_ms(next * 1000);
        assert!(restored.verify_account_totp(&vault_core::totp_for_base32_at(&secret, next).unwrap()).unwrap());
        assert!(restored.has_account_totp().unwrap().is_some());
        assert_eq!(restored.member_vaults().unwrap().len(), 1);
        drop(restored);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
