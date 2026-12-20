use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use uuid::Uuid;
use vault_core::{
    AlertSeverity, CustomField, DeviceCode, GoogleAuthDecision, Item, ItemDraft, ItemKind, KdfParams,
    OnePuxImportMode, PasswordOptions, SecurityAlert, SecurityAlertKind, Store, VaultKind,
    audit_items, bundled_domain_count, compute_alert_counts, compute_security_score,
    generate_password as core_generate_password, hibp_prefix_and_suffix, normalize_single_totp_qr,
    parse_google_auth_qr, parse_hibp_range_response, parse_tfa_directory_v4_totp_json,
    preview_1password_1pux_file, totp_now,
};
use vault_sync::{Node, NodeOptions, SyncMode};
use zeroize::Zeroizing;

const HIBP_RANGE_URL: &str = "https://api.pwnedpasswords.com/range/";
const TFA_DIRECTORY_V4_TOTP_URL: &str = "https://api.2fa.directory/v4/totp.json";
const MOBILE_USER_AGENT: &str = "LocalVault-Mobile/1.0";

const PRIMARY_ACCOUNT_ID: &str = "primary";

#[flutter_rust_bridge::frb(ignore)]
struct PendingLinkedTotp {
    id: String,
    created: std::time::Instant,
    source: vault_core::IdentityPublic,
    sealed: vault_core::AccountGuardRecord,
}

#[flutter_rust_bridge::frb(ignore)]
struct AccountSession {
    linked_totp: Mutex<Option<PendingLinkedTotp>>,
    node: Node,
    path: PathBuf,
}

#[flutter_rust_bridge::frb(ignore)]
#[derive(Debug, Clone, Serialize, Deserialize)]
struct AccountMeta {
    id: String,
    name: String,
    #[serde(default)]
    email: String,
    #[serde(default = "default_account_color")]
    color: String,
    db_rel_path: String,
}

fn default_account_color() -> String {
    "blue".to_string()
}

#[flutter_rust_bridge::frb(ignore)]
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct AccountsManifest {
    #[serde(default)]
    activity_days: Option<u8>,
    #[serde(default)]
    active_account_id: String,
    #[serde(default)]
    accounts: Vec<AccountMeta>,
}

#[flutter_rust_bridge::frb(ignore)]
#[derive(Default)]
struct MultiSessionState {
    lock_generation: u64,
    root_dir: Option<PathBuf>,
    active_account_id: String,
    manifest: AccountsManifest,
    sessions: HashMap<String, AccountSession>,
    breached_counts: HashMap<String, HashMap<Uuid, u64>>,
    hibp_last_checked: HashMap<String, u64>,
    tfa_overlay: Option<HashMap<String, String>>,
    pending_failed_unlocks: HashMap<String, Vec<(u64, String)>>,
}

#[flutter_rust_bridge::frb(ignore)]
impl MultiSessionState {
    fn active_session(&self) -> Option<&AccountSession> {
        if !self.active_account_id.is_empty() {
            if let Some(sess) = self.sessions.get(&self.active_account_id) {
                return Some(sess);
            }
        }
        self.sessions
            .get(PRIMARY_ACCOUNT_ID)
            .or_else(|| self.sessions.values().next())
    }

    fn ensure_manifest_loaded(&mut self, primary_db_path: &Path) {
        let root = primary_db_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        if self.root_dir.as_deref() == Some(root.as_path()) && !self.manifest.accounts.is_empty() {
            return;
        }
        self.root_dir = Some(root.clone());
        let manifest_path = root.join("accounts.json");
        let mut loaded: AccountsManifest = std::fs::read_to_string(&manifest_path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        if !loaded.accounts.iter().any(|a| a.id == PRIMARY_ACCOUNT_ID) {
            let file_name = primary_db_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("vault.db")
                .to_string();
            loaded.accounts.insert(
                0,
                AccountMeta {
                    id: PRIMARY_ACCOUNT_ID.to_string(),
                    name: "Compte principal".to_string(),
                    email: String::new(),
                    color: "blue".to_string(),
                    db_rel_path: file_name,
                },
            );
        }
        if loaded.active_account_id.is_empty() {
            loaded.active_account_id = PRIMARY_ACCOUNT_ID.to_string();
        }
        self.manifest = loaded;
        self.save_manifest();
    }

    fn save_manifest(&self) {
        let Some(root) = &self.root_dir else {
            return;
        };
        let manifest_path = root.join("accounts.json");
        if let Ok(json) = serde_json::to_string_pretty(&self.manifest) {
            let _ = std::fs::write(manifest_path, json);
        }
    }

    fn resolve_db_path(&self, meta: &AccountMeta) -> Result<PathBuf, String> {
        let root = self
            .root_dir
            .as_ref()
            .ok_or_else(|| "dossier racine non initialisé".to_string())?;
        Ok(root.join(&meta.db_rel_path))
    }

    fn build_mobile_account(&self, meta: &AccountMeta) -> MobileAccount {
        let sess = self.sessions.get(&meta.id);
        let (vault_count, item_count) = match sess {
            Some(s) => {
                let store = s.node.store().lock().unwrap_or_else(|err| err.into_inner());
                let vc = store.list_vaults().map(|v| v.len() as u32).unwrap_or(0);
                let ic = store.list_all_items().map(|i| i.len() as u32).unwrap_or(0);
                (vc, ic)
            }
            None => (0, 0),
        };
        MobileAccount {
            id: meta.id.clone(),
            name: meta.name.clone(),
            email: meta.email.clone(),
            color: meta.color.clone(),
            is_primary: meta.id == PRIMARY_ACCOUNT_ID,
            unlocked: sess.is_some(),
            active: self.active_account_id == meta.id,
            vault_count,
            item_count,
        }
    }
}

static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();

/// This phone, as the app names it from an identifier kept in its keychain for this device only.
static DEVICE_ID: Mutex<Option<String>> = Mutex::new(None);

/// Refusal of a vault opened on a phone that has never been shown the account's two-factor code;
/// the app recognises it and asks for the code.
const NEW_DEVICE_NEEDS_TOTP: &str = "NEW_DEVICE_NEEDS_TOTP";

/// Names this phone, before any vault opens: the account's two-factor code is asked once on each
/// device.
pub fn set_device_id(device_id: String) -> Result<(), String> {
    let trimmed = device_id.trim();
    if trimmed.len() < 16 {
        return Err("identifiant d'appareil trop court".into());
    }
    *DEVICE_ID.lock().unwrap_or_else(|err| err.into_inner()) = Some(trimmed.to_string());
    Ok(())
}

fn device_identifier() -> Result<String, String> {
    DEVICE_ID
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clone()
        .ok_or_else(|| "appareil non identifié : relancez l'app".to_string())
}

fn name_device(store: &mut Store) -> Result<(), String> {
    store.set_device_id(&device_identifier()?).map_err(|e| e.to_string())
}

fn receive_device_code(code: Option<&str>) -> Result<Option<DeviceCode<'_>>, String> {
    code.map(str::trim)
        .filter(|digits| !digits.is_empty())
        .map(DeviceCode::receive)
        .transpose()
        .map_err(|e| e.to_string())
}

fn open_mobile_store(
    path: &Path,
    password: &str,
    code: Option<DeviceCode<'_>>,
    account_id: &str,
) -> Result<Store, String> {
    let refused = || {
        let mut guard = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let pending = guard.pending_failed_unlocks.entry(account_id.to_owned()).or_default();
        pending.push((now_secs(), "Unlock failed".to_owned()));
        if pending.len() > 25 {
            pending.drain(0..pending.len() - 25);
        }
    };
    let submitted = code.is_some();
    if submitted {
        check_two_factor_rate_limit()?;
    }
    match Store::open_for_device(path, password, &device_identifier()?, code) {
        Ok(Some(store)) => Ok(store),
        Ok(None) if !submitted => Err(NEW_DEVICE_NEEDS_TOTP.to_string()),
        Ok(None) => {
            refused();
            record_two_factor_failure(true);
            Err("Code 2FA incorrect ou déjà utilisé.".into())
        }
        Err(err) => {
            if matches!(err, vault_core::Error::BadPassword | vault_core::Error::ShortPassword) {
                refused();
            }
            Err(err.to_string())
        }
    }
}

static STATE: OnceLock<Mutex<MultiSessionState>> = OnceLock::new();

fn shared_runtime() -> Result<&'static tokio::runtime::Runtime, String> {
    if let Some(rt) = RUNTIME.get() {
        return Ok(rt);
    }
    let built = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|err| err.to_string())?;
    let _ = RUNTIME.set(built);
    RUNTIME
        .get()
        .ok_or_else(|| "runtime Tokio indisponible".to_string())
}

fn state_lock() -> &'static Mutex<MultiSessionState> {
    STATE.get_or_init(|| Mutex::new(MultiSessionState::default()))
}

#[flutter_rust_bridge::frb(init)]
pub fn init_app() {
    flutter_rust_bridge::setup_default_user_utils();
}

#[derive(Debug, Clone)]
pub struct MobileAccount {
    pub id: String,
    pub name: String,
    pub email: String,
    pub color: String,
    pub is_primary: bool,
    pub unlocked: bool,
    pub active: bool,
    pub vault_count: u32,
    pub item_count: u32,
}

#[derive(Debug, Clone)]
pub struct MobileStatus {
    pub unlocked: bool,
    pub path: String,
    pub vault_count: u32,
    pub item_count: u32,
    pub has_recovery_code: bool,
}

#[derive(Debug, Clone)]
pub struct MobileVault {
    pub id: String,
    pub icon_slug: String,
    pub can_manage: bool,
    pub name: String,
    pub kind: String,
    pub role: String,
    pub item_count: u32,
}

#[derive(Debug, Clone)]
pub struct MobileCustomField {
    pub name: String,
    pub value: String,
    pub kind: String,
    pub section: String,
}

#[derive(Debug, Clone)]
pub struct MobilePasskey {
    pub credential_id: String,
    pub rp_id: String,
    pub rp_name: String,
    pub user_name: String,
    pub user_display_name: String,
    pub created_at_unix: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MobileTransferAction {
    Personal,
    Existing,
    Create,
    Ambiguous,
    Restricted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MobileTransferRoute {
    pub source: Option<String>,
    pub entries: u64,
    pub action: MobileTransferAction,
    pub vault_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct MobileTransferPreview {
    pub passkeys_count: u64,
    pub routes: Vec<MobileTransferRoute>,
    pub passwords_count: u64,
    pub total_items: u64,
    pub collections: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct MobileTransferIssue {
    pub label: String,
    pub source: String,
    pub passkeys: u64,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct MobileCxfReport {
    pub review: Vec<MobileTransferIssue>,
    pub passkeys_count: u64,
    pub passkey_dates_repaired: u64,
    pub passkeys_repeated: u64,
    pub passkeys_deferred: u64,
    pub passkeys_unmatched: u64,
    pub passkeys_vault_deferred: u64,
    pub passwords_added: u64,
    pub totps_added: u64,
    pub items_deferred: u64,
    pub exporter: String,
    pub items_created: u64,
    pub items_updated: u64,
    pub passkeys_imported: u64,
    pub passkeys_skipped: u64,
    pub total_items: u64,
    pub deferred_unassigned: u64,
    pub deferred_missing_vault: u64,
    pub deferred_ambiguous_vault: u64,
    pub deferred_read_only: u64,
    pub deferred_unsupported: u64,
    pub deferred_invalid_totp: u64,
    pub deferred_unmatched_login: u64,
}

#[derive(Debug, Clone)]
pub struct MobileItemSummary {
    pub id: String,
    pub vault_id: String,
    pub kind: String,
    pub title: String,
    pub username: String,
    pub urls: Vec<String>,
    pub tags: Vec<String>,
    pub favorite: bool,
    pub archived: bool,
    pub deleted: bool,
    pub has_password: bool,
    pub has_totp: bool,
    pub has_passkey: bool,
    pub updated_ms: u64,
    /// The line a list shows under the title; empty when the entry has nothing to tell it apart by.
    pub subtitle: String,
    /// The stable name of the network of a payment card (`visa`, `mastercard`…); empty if none.
    pub card_network: String,
}

#[derive(Debug, Clone)]
pub struct MobileSecurityAlert {
    pub key: String,
    pub kind: String,
    pub severity: String,
    pub item_id: Option<String>,
    pub title: String,
    pub subtitle: String,
    pub detail: String,
    pub action_url: Option<String>,
    pub breach_count: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct MobileSecurityAudit {
    pub total_logins: u32,
    pub score: u32,
    pub weak_ids: Vec<String>,
    pub reused_ids: Vec<String>,
    pub no_totp_ids: Vec<String>,
    pub breached_count: u32,
    pub two_fa_available_count: u32,
    pub insecure_http_count: u32,
    pub account_alert_count: u32,
    pub critical_count: u32,
    pub warning_count: u32,
    pub notice_count: u32,
    pub total_alerts: u32,
    pub dismissed_count: u32,
    pub alerts: Vec<MobileSecurityAlert>,
    pub item_severities: HashMap<String, String>,
    pub hibp_last_checked_epoch: u64,
    pub tfa_domain_count: u32,
}

#[derive(Debug, Clone)]
pub struct MobileActivityEvent {
    pub account_id: String,
    pub account_name: String,
    pub vault_id: Option<String>,
    pub vault_name: String,
    pub id: String,
    pub ts_ms: u64,
    pub kind: String,
    pub title: String,
    pub detail: String,
    pub item_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct MobileHibpCheckResult {
    pub checked: u32,
    pub breached: u32,
    pub checked_at: u64,
}

#[derive(Debug, Clone)]
pub struct MobileAutofillEntry {
    pub id: String,
    pub title: String,
    pub domain: String,
    pub username: String,
    pub password: String,
    pub totp_uri: Option<String>,
}

#[derive(Debug, Clone)]
pub struct MobileAutofillPasskey {
    pub item_id: String,
    pub title: String,
    pub credential_id: String,
    pub rp_id: String,
    pub rp_name: String,
    pub user_name: String,
    pub user_display_name: String,
    pub user_handle_b64: String,
    pub private_key_pkcs8_b64: String,
    pub sign_count: u32,
}

#[derive(Debug, Clone)]
pub struct MobileItemDetail {
    pub history_json: Option<String>,
    pub usage_json: Option<String>,
    pub source_account_id: String,
    pub id: String,
    pub vault_id: String,
    pub kind: String,
    pub title: String,
    pub username: String,
    pub password: String,
    pub urls: Vec<String>,
    pub notes: String,
    pub custom_fields: Vec<MobileCustomField>,
    pub passkeys: Vec<MobilePasskey>,
    pub tags: Vec<String>,
    pub favorite: bool,
    pub archived: bool,
    pub deleted: bool,
    pub totp_uri: Option<String>,
    pub totp_code: Option<String>,
    pub totp_seconds: u64,
    pub totp_period: u64,
    pub updated_ms: u64,
}

#[derive(Debug, Clone)]
pub struct MobileItemDraft {
    pub id: Option<String>,
    pub kind: String,
    pub title: String,
    pub urls: Vec<String>,
    pub username: String,
    pub password: String,
    pub totp_uri: Option<String>,
    pub notes: String,
    pub custom_fields: Vec<MobileCustomField>,
    pub tags: Vec<String>,
    pub favorite: bool,
}

#[derive(Debug, Clone)]
pub struct MobileTotp {
    pub code: String,
    pub seconds_remaining: u64,
    pub period: u64,
}

#[derive(Debug, Clone)]
pub struct Mobile1PuxVaultPreview {
    pub name: String,
    pub vault_type: String,
    pub active_count: u64,
    pub archived_count: u64,
}

#[derive(Debug, Clone)]
pub struct Mobile1PuxPreview {
    pub passwords_count: u64,
    pub account_name: String,
    pub vaults: Vec<Mobile1PuxVaultPreview>,
    pub total_items: u64,
    pub total_archived: u64,
    pub skipped_trashed: u64,
    pub attachments_skipped: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Mobile1PuxReport {
    pub passwords_added: u64,
    pub items_updated: u64,
    pub items_ambiguous: u64,
    pub items_conflicting: u64,
    pub items_skipped: u64,
    pub imported: u64,
    pub archived: u64,
    pub vaults_created: Vec<String>,
    pub skipped_trashed: u64,
    pub attachments_skipped: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct MobilePeer {
    pub device_name: String,
    pub endpoint_id: String,
}

#[derive(Debug, Clone)]
pub struct MobileGoogleAuthEntry {
    pub issuer: String,
    pub account: String,
    pub totp_uri: String,
    pub is_hotp: bool,
    pub digits: u8,
    pub algorithm: String,
}

#[derive(Debug, Clone)]
pub struct MobileGoogleAuthBatch {
    pub batch_size: i32,
    pub batch_index: i32,
    pub batch_id: i32,
    pub entries: Vec<MobileGoogleAuthEntry>,
}

#[derive(Debug, Clone)]
pub struct MobileGoogleAuthMatch {
    pub issuer: String,
    pub account: String,
    pub totp_uri: String,
    pub is_hotp: bool,
    pub suggested_action: String,
    pub matched_item_id: Option<String>,
    pub matched_item_title: Option<String>,
    pub matched_item_username: Option<String>,
    pub matched_vault_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct MobileGoogleAuthDecision {
    pub action: String,
    pub target_item_id: Option<String>,
    pub vault_id: Option<String>,
    pub title: String,
    pub username: String,
    pub totp_uri: String,
}

#[derive(Debug, Clone)]
pub struct MobileGoogleAuthReport {
    pub attached: u32,
    pub replaced: u32,
    pub created: u32,
    pub skipped: u32,
}

#[derive(Debug, Clone)]
pub struct MobilePairingPreview {
    pub device_name: String,
    pub endpoint_id: String,
    pub expires_unix: u64,
    pub has_direct_addrs: bool,
    pub account_name: Option<String>,
    pub account_email: Option<String>,
    pub account_color: Option<String>,
}

pub fn vault_exists(path: String) -> bool {
    Path::new(&path).is_file()
}

pub fn preview_pairing_qr(payload: String) -> Result<MobilePairingPreview, String> {
    let parsed = vault_sync::parse_pairing_payload(&payload)
        .map_err(|_| "Code QR invalide ou expiré. Générez un nouveau QR code dans les réglages de votre autre appareil.".to_string())?;
    Ok(MobilePairingPreview {
        device_name: parsed.device_name,
        endpoint_id: parsed.endpoint_id,
        expires_unix: parsed.expires_unix,
        has_direct_addrs: !parsed.addrs.is_empty(),
        account_name: parsed.account_name,
        account_email: parsed.account_email,
        account_color: parsed.account_color,
    })
}

pub fn has_recovery_code_on_disk(path: String) -> bool {
    Store::has_recovery_code_on_disk(Path::new(&path))
}

pub fn is_unlocked() -> bool {
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    !guard.sessions.is_empty()
}

pub fn list_accounts() -> Result<Vec<MobileAccount>, String> {
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    if guard.sessions.is_empty() {
        return Err("coffre verrouillé".into());
    }
    Ok(guard
        .manifest
        .accounts
        .iter()
        .map(|meta| guard.build_mobile_account(meta))
        .collect())
}

pub fn set_active_account(account_id: String) -> Result<MobileStatus, String> {
    let target_id = account_id.trim().to_string();
    let mut guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    if !guard.sessions.contains_key(&target_id) {
        return Err("Ce compte est verrouillé. Déverrouillez-le d'abord.".into());
    }
    guard.active_account_id = target_id.clone();
    guard.manifest.active_account_id = target_id;
    guard.save_manifest();
    let active = guard.active_session().ok_or("coffre verrouillé")?;
    let store = active
        .node
        .store()
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let vault_count = store.list_vaults().map(|v| v.len() as u32).unwrap_or(0);
    let item_count = store.list_all_items().map(|i| i.len() as u32).unwrap_or(0);
    let has_recovery_code = store.has_recovery_code().ok().flatten().is_some();
    Ok(MobileStatus {
        unlocked: true,
        path: active.path.display().to_string(),
        vault_count,
        item_count,
        has_recovery_code,
    })
}

pub fn create_secondary_account(
    name: String,
    email: String,
    color: String,
    password: String,
    device_name: String,
) -> Result<MobileAccount, String> {
    let trimmed_name = name.trim().to_string();
    if trimmed_name.is_empty() {
        return Err("Saisissez un nom pour ce compte.".into());
    }
    if password.chars().count() < 8 {
        return Err("Choisissez un mot de passe d'au moins 8 caractères.".into());
    }
    let root_dir = {
        let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
        guard
            .root_dir
            .clone()
            .ok_or_else(|| "Déverrouillez d'abord votre compte principal.".to_string())?
    };
    let acc_id = format!("acc-{}", Uuid::new_v4());
    let rel_dir = format!("accounts/{acc_id}");
    let acc_dir = root_dir.join(&rel_dir);
    std::fs::create_dir_all(&acc_dir).map_err(|err| err.to_string())?;
    let db_path = acc_dir.join("vault.db");
    let peers_path = acc_dir.join("peers.db");

    let mut store = Store::create(&db_path, &password, &KdfParams::default())
        .map_err(|err| err.to_string())?;
    name_device(&mut store)?;
    store
        .ensure_personal_vault()
        .map_err(|err| err.to_string())?;

    let rt = shared_runtime()?;
    let mut options = NodeOptions::new(device_name, peers_path);
    options.auto_sync = true;
    options.mode = SyncMode::Relay;
    let node = match rt.block_on(Node::bind(opened_as_mobile(store), options)) {
        Ok(n) => n,
        Err(err) => {
            let _ = std::fs::remove_dir_all(&acc_dir);
            return Err(err.to_string());
        }
    };

    let meta = AccountMeta {
        id: acc_id.clone(),
        name: trimmed_name,
        email: email.trim().to_string(),
        color: if color.trim().is_empty() {
            "indigo".to_string()
        } else {
            color.trim().to_string()
        },
        db_rel_path: format!("{rel_dir}/vault.db"),
    };

    let mut guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    guard.manifest.accounts.push(meta.clone());
    apply_activity_days(&node, &guard)?;
    guard.sessions.insert(
        acc_id.clone(),
        AccountSession {
            linked_totp: Mutex::new(None),
            node,
            path: db_path,
        },
    );
    guard.active_account_id = acc_id.clone();
    guard.manifest.active_account_id = acc_id;
    guard.save_manifest();
    Ok(guard.build_mobile_account(&meta))
}

pub fn join_secondary_account(
    name: String,
    email: String,
    color: String,
    password: String,
    device_name: String,
    qr_payload: String,
) -> Result<MobileAccount, String> {
    let parsed_preview = vault_sync::parse_pairing_payload(&qr_payload).map_err(|_| {
        "Code QR ou code d'appairage invalide ou expiré. Générez un nouveau code sur votre autre appareil."
            .to_string()
    })?;
    if password.chars().count() < 8 {
        return Err("Choisissez un mot de passe local d'au moins 8 caractères.".into());
    }
    let root_dir = {
        let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
        guard
            .root_dir
            .clone()
            .ok_or_else(|| "Déverrouillez d'abord votre compte principal.".to_string())?
    };

    let trimmed_name = if name.trim().is_empty() {
        if let Some(acc_name) = parsed_preview
            .account_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            acc_name.to_string()
        } else if parsed_preview.device_name.trim().is_empty() {
            "Compte partagé".to_string()
        } else {
            parsed_preview.device_name.trim().to_string()
        }
    } else {
        name.trim().to_string()
    };
    let resolved_email = if email.trim().is_empty() {
        parsed_preview
            .account_email
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .to_string()
    } else {
        email.trim().to_string()
    };
    let resolved_color = if color.trim().is_empty() {
        parsed_preview
            .account_color
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("emerald")
            .to_string()
    } else {
        color.trim().to_string()
    };

    let acc_id = format!("acc-{}", Uuid::new_v4());
    let rel_dir = format!("accounts/{acc_id}");
    let acc_dir = root_dir.join(&rel_dir);
    std::fs::create_dir_all(&acc_dir).map_err(|err| err.to_string())?;
    let db_path = acc_dir.join("vault.db");
    let peers_path = acc_dir.join("peers.db");

    let mut store = match Store::create(&db_path, &password, &KdfParams::default()) {
        Ok(s) => s,
        Err(err) => {
            let _ = std::fs::remove_dir_all(&acc_dir);
            return Err(err.to_string());
        }
    };
    if let Err(err) = name_device(&mut store) {
        drop(store);
        let _ = std::fs::remove_dir_all(&acc_dir);
        return Err(err);
    }

    let rt = shared_runtime()?;
    let mut options = NodeOptions::new(device_name, peers_path);
    options.auto_sync = false;
    options.mode = SyncMode::Relay;
    let node = match rt.block_on(Node::bind(opened_as_mobile(store), options)) {
        Ok(n) => n,
        Err(err) => {
            let _ = std::fs::remove_dir_all(&acc_dir);
            return Err(err.to_string());
        }
    };

    if let Err(err) = rt.block_on(node.connect_with_pairing(&qr_payload)) {
        rt.block_on(node.shutdown());
        drop(node);
        let _ = std::fs::remove_dir_all(&acc_dir);
        return Err(format!(
            "Connexion impossible à cet autre appareil ({err}). Vérifiez que LocalVault y est ouvert et déverrouillé."
        ));
    }
    node.start_auto_sync();
    {
        let mut store = node.store().lock().unwrap_or_else(|err| err.into_inner());
        if store.list_vaults().map(|v| v.is_empty()).unwrap_or(true) {
            let _ = store.ensure_personal_vault();
        }
    }

    let meta = AccountMeta {
        id: acc_id.clone(),
        name: trimmed_name,
        email: resolved_email,
        color: resolved_color,
        db_rel_path: format!("{rel_dir}/vault.db"),
    };

    let mut guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    guard.manifest.accounts.push(meta.clone());
    apply_activity_days(&node, &guard)?;
    guard.sessions.insert(
        acc_id.clone(),
        AccountSession {
            linked_totp: Mutex::new(None),
            node,
            path: db_path,
        },
    );
    guard.active_account_id = acc_id.clone();
    guard.manifest.active_account_id = acc_id;
    guard.save_manifest();
    Ok(guard.build_mobile_account(&meta))
}

pub fn unlock_secondary_account(
    account_id: String,
    password: String,
    device_name: String,
    totp_code: Option<String>,
) -> Result<MobileAccount, String> {
    let code = receive_device_code(totp_code.as_deref())?;
    let target_id = account_id.trim().to_string();
    let (meta, db_path, generation) = {
        let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
        if guard.sessions.contains_key(&target_id) {
            let meta = guard
                .manifest
                .accounts
                .iter()
                .find(|a| a.id == target_id)
                .cloned()
                .ok_or_else(|| "compte introuvable".to_string())?;
            return Ok(guard.build_mobile_account(&meta));
        }
        let meta = guard
            .manifest
            .accounts
            .iter()
            .find(|a| a.id == target_id)
            .cloned()
            .ok_or_else(|| "compte introuvable".to_string())?;
        let db_path = guard.resolve_db_path(&meta)?;
        (meta, db_path, guard.lock_generation)
    };

    let mut store = open_mobile_store(&db_path, &password, code, &target_id)?;
    store
        .ensure_personal_vault()
        .map_err(|err| err.to_string())?;
    let _ = store.purge_expired_trash(30 * 86_400);

    let peers_path = db_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("peers.db");
    let rt = shared_runtime()?;
    let mut options = NodeOptions::new(device_name, peers_path);
    options.auto_sync = true;
    options.mode = SyncMode::Relay;
    let node = rt
        .block_on(Node::bind(opened_as_mobile(store), options))
        .map_err(|err| err.to_string())?;

    let mut guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    // A lock during key derivation or network setup invalidates this pending open.
    if guard.lock_generation != generation {
        drop(guard);
        rt.block_on(node.shutdown());
        return Err("Coffre verrouillé".into());
    }
    apply_activity_days(&node, &guard)?;
    {
        let store = node.store().lock().unwrap_or_else(|err| err.into_inner());
        for (ts, detail) in guard.pending_failed_unlocks.remove(&target_id).unwrap_or_default() {
            let _ = store.record_activity_at(ts.saturating_mul(1000), "unlock_failed", "Unlock failed", &detail, None, None);
        }
        let _ = store.record_activity("unlock_success", "Vault unlocked", "", None, None);
    }
    guard.sessions.insert(
        target_id.clone(),
        AccountSession {
            linked_totp: Mutex::new(None),
            node,
            path: db_path,
        },
    );
    guard.active_account_id = target_id.clone();
    guard.manifest.active_account_id = target_id;
    guard.save_manifest();
    Ok(guard.build_mobile_account(&meta))
}

pub fn lock_secondary_account(account_id: String) -> Result<(), String> {
    let target_id = account_id.trim().to_string();
    if target_id == PRIMARY_ACCOUNT_ID {
        return Err("Utilisez le verrouillage global pour le compte principal.".into());
    }
    let removed = {
        let mut guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
        guard.lock_generation = guard.lock_generation.wrapping_add(1);
        let sess = guard.sessions.remove(&target_id);
        if guard.active_account_id == target_id {
            let fallback = if guard.sessions.contains_key(PRIMARY_ACCOUNT_ID) {
                PRIMARY_ACCOUNT_ID.to_string()
            } else {
                guard.sessions.keys().next().cloned().unwrap_or_default()
            };
            guard.active_account_id = fallback.clone();
            guard.manifest.active_account_id = fallback;
            guard.save_manifest();
        }
        sess
    };
    if let (Some(sess), Ok(rt)) = (removed, shared_runtime()) {
        rt.block_on(sess.node.shutdown());
    }
    Ok(())
}

pub fn remove_secondary_account(account_id: String) -> Result<(), String> {
    let target_id = account_id.trim().to_string();
    if target_id == PRIMARY_ACCOUNT_ID {
        return Err("Impossible de retirer le compte principal.".into());
    }
    let removed = {
        let mut guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
        guard.lock_generation = guard.lock_generation.wrapping_add(1);
        let sess = guard.sessions.remove(&target_id);
        guard.manifest.accounts.retain(|a| a.id != target_id);
        if guard.active_account_id == target_id {
            guard.active_account_id = PRIMARY_ACCOUNT_ID.to_string();
            guard.manifest.active_account_id = PRIMARY_ACCOUNT_ID.to_string();
        }
        guard.save_manifest();
        sess
    };
    if let (Some(sess), Ok(rt)) = (removed, shared_runtime()) {
        rt.block_on(sess.node.shutdown());
    }
    Ok(())
}

pub fn rename_account(
    account_id: String,
    name: String,
    email: String,
    color: String,
) -> Result<(), String> {
    let target_id = account_id.trim().to_string();
    let trimmed_name = name.trim().to_string();
    if trimmed_name.is_empty() {
        return Err("Le nom du compte ne peut pas être vide.".into());
    }
    let mut guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    let Some(meta) = guard
        .manifest
        .accounts
        .iter_mut()
        .find(|a| a.id == target_id)
    else {
        return Err("Compte introuvable.".into());
    };
    meta.name = trimmed_name;
    meta.email = email.trim().to_string();
    if !color.trim().is_empty() {
        meta.color = color.trim().to_string();
    }
    guard.save_manifest();
    Ok(())
}

pub fn unlock_or_create(
    path: String,
    password: String,
    device_name: String,
    create: bool,
    totp_code: Option<String>,
) -> Result<MobileStatus, String> {
    let code = receive_device_code(totp_code.as_deref())?;
    let db_path = PathBuf::from(&path);
    if let Some(parent) = db_path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    let store = if create {
        Store::create(&db_path, &password, &KdfParams::default()).map_err(|err| err.to_string())?
    } else {
        open_mobile_store(&db_path, &password, code, PRIMARY_ACCOUNT_ID)?
    };
    activate_session(store, db_path, device_name)
}

pub fn recover_with_code(
    path: String,
    recovery_code: String,
    new_password: String,
    device_name: String,
) -> Result<MobileStatus, String> {
    let db_path = PathBuf::from(&path);
    let store = Store::recover_with_code(&db_path, &recovery_code, &new_password)
        .map_err(|err| err.to_string())?;
    let _ = store.record_activity(
        "recovery_used",
        "Récupération d'urgence",
        "Accès rétabli avec la clé de secours.",
        None,
        None,
    );
    activate_session(store, db_path, device_name)
}

pub fn link_device_from_qr(
    path: String,
    password: String,
    device_name: String,
    qr_payload: String,
) -> Result<MobileStatus, String> {
    let parsed_preview = vault_sync::parse_pairing_payload(&qr_payload).map_err(|_| {
        "Code QR invalide ou expiré. Générez un nouveau QR code sur votre autre appareil."
            .to_string()
    })?;
    let db_path = PathBuf::from(&path);
    if db_path.exists() {
        return Err("Un coffre existe déjà sur cet appareil.".into());
    }
    let parent = db_path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;

    let peers_path = parent.join("peers.db");
    let endpoint_key_path = parent.join("endpoint.key");
    let had_peers = peers_path.exists();
    let had_endpoint_key = endpoint_key_path.exists();

    let cleanup = |db: &Path, peers: &Path, ep: &Path| {
        let _ = std::fs::remove_file(db);
        let _ = std::fs::remove_file(format!("{}-wal", db.display()));
        let _ = std::fs::remove_file(format!("{}-shm", db.display()));
        if !had_peers {
            let _ = std::fs::remove_file(peers);
            let _ = std::fs::remove_file(format!("{}-wal", peers.display()));
            let _ = std::fs::remove_file(format!("{}-shm", peers.display()));
        }
        if !had_endpoint_key {
            let _ = std::fs::remove_file(ep);
        }
    };

    let mut store = Store::create(&db_path, &password, &KdfParams::default())
        .map_err(|err| err.to_string())?;
    if let Err(err) = name_device(&mut store) {
        drop(store);
        cleanup(&db_path, &peers_path, &endpoint_key_path);
        return Err(err);
    }
    let runtime = match shared_runtime() {
        Ok(rt) => rt,
        Err(err) => {
            drop(store);
            cleanup(&db_path, &peers_path, &endpoint_key_path);
            return Err(err);
        }
    };

    let mut options = NodeOptions::new(device_name, peers_path.clone());
    // Wait until initial pairing sync succeeds before launching background auto-sync
    // so it cannot contend with the initial full-vault transfer.
    options.auto_sync = false;
    options.mode = SyncMode::Relay;
    let node = match runtime.block_on(Node::bind(opened_as_mobile(store), options)) {
        Ok(node) => node,
        Err(err) => {
            cleanup(&db_path, &peers_path, &endpoint_key_path);
            return Err(err.to_string());
        }
    };

    if let Err(err) = runtime.block_on(node.connect_with_pairing(&qr_payload)) {
        runtime.block_on(node.shutdown());
        drop(node);
        cleanup(&db_path, &peers_path, &endpoint_key_path);
        return Err(format!(
            "Connexion impossible à votre autre appareil ({err}). Vérifiez que LocalVault est ouvert et déverrouillé sur votre autre appareil, avec une connexion Internet ou Wi-Fi active."
        ));
    }
    node.start_auto_sync();

    let (vault_count, item_count, has_recovery_code) = {
        let mut store = node.store().lock().unwrap_or_else(|err| err.into_inner());
        if store.list_vaults().map(|v| v.is_empty()).unwrap_or(true) {
            let _ = store.ensure_personal_vault();
        }
        let vaults = store.list_vaults().map(|v| v.len() as u32).unwrap_or(0);
        let items = store.list_all_items().map(|i| i.len() as u32).unwrap_or(0);
        let recovery = store.has_recovery_code().ok().flatten().is_some();
        (vaults, items, recovery)
    };

    let previous = {
        let mut guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
        guard.ensure_manifest_loaded(&db_path);
        if let Some(primary) = guard
            .manifest
            .accounts
            .iter_mut()
            .find(|a| a.id == PRIMARY_ACCOUNT_ID)
        {
            if let Some(acc_name) = parsed_preview
                .account_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                primary.name = acc_name.to_string();
            }
            if let Some(acc_email) = parsed_preview
                .account_email
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                primary.email = acc_email.to_string();
            }
            if let Some(acc_color) = parsed_preview
                .account_color
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                primary.color = acc_color.to_string();
            }
        }
        guard.active_account_id = PRIMARY_ACCOUNT_ID.to_string();
        guard.manifest.active_account_id = PRIMARY_ACCOUNT_ID.to_string();
        guard.save_manifest();
        apply_activity_days(&node, &guard)?;
        guard.sessions.insert(
            PRIMARY_ACCOUNT_ID.to_string(),
            AccountSession {
                linked_totp: Mutex::new(None),
                node,
                path: db_path.clone(),
            },
        )
    };
    if let Some(prev) = previous {
        runtime.block_on(prev.node.shutdown());
    }

    Ok(MobileStatus {
        unlocked: true,
        path: db_path.display().to_string(),
        vault_count,
        item_count,
        has_recovery_code,
    })
}

fn activate_session(
    mut store: Store,
    db_path: PathBuf,
    device_name: String,
) -> Result<MobileStatus, String> {
    // Recovery and restore also use this path without going through open_mobile_store.
    name_device(&mut store)?;
    if store.needs_totp_on_this_device().map_err(|e| e.to_string())? {
        return Err(NEW_DEVICE_NEEDS_TOTP.to_string());
    }
    store
        .ensure_personal_vault()
        .map_err(|err| err.to_string())?;
    let _ = store.purge_expired_trash(30 * 86_400);

    let vault_count = store.list_vaults().map(|v| v.len() as u32).unwrap_or(0);
    let item_count = store.list_all_items().map(|i| i.len() as u32).unwrap_or(0);
    let has_recovery_code = store.has_recovery_code().ok().flatten().is_some();

    let peers_path = db_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("peers.db");
    let runtime = shared_runtime()?;

    let mut options = NodeOptions::new(device_name, peers_path);
    options.auto_sync = true;
    options.mode = SyncMode::Relay;
    let node = runtime
        .block_on(Node::bind(opened_as_mobile(store), options))
        .map_err(|err| err.to_string())?;

    let previous = {
        let mut guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
        guard.ensure_manifest_loaded(&db_path);
        if let Some(primary) = guard
            .manifest
            .accounts
            .iter_mut()
            .find(|a| a.id == PRIMARY_ACCOUNT_ID)
            && (primary.name.trim().is_empty()
                || primary.name.trim().eq_ignore_ascii_case("Compte principal"))
            && primary.email.trim().is_empty()
        {
            let locked_store = node.store().lock().unwrap_or_else(|err| err.into_inner());
            if let Ok(items) = locked_store.list_all_items() {
                let mut identities: Vec<&Item> = items
                    .iter()
                    .filter(|it| !it.archived && !it.deleted && it.kind == ItemKind::Identity)
                    .collect();
                identities.sort_by_key(|it| !it.favorite);
                if let Some(id_item) = identities.first() {
                    let first = find_mobile_field(
                        id_item,
                        &["prénom", "prenom", "first name", "given"],
                        &[],
                    );
                    let last = find_mobile_field(
                        id_item,
                        &["nom", "nom de famille", "last name", "family", "surname"],
                        &["prénom", "prenom", "first", "utilisateur", "user"],
                    );
                    let full = match (first, last) {
                        (Some(f), Some(l)) if f != l => format!("{f} {l}"),
                        (Some(f), _) => f.to_string(),
                        (_, Some(l)) => l.to_string(),
                        (None, None) => id_item.title.trim().to_string(),
                    };
                    if !full.is_empty() && !full.eq_ignore_ascii_case("Identité") {
                        primary.name = full;
                    }
                    if let Some(mail) = find_mobile_field(
                        id_item,
                        &["e-mail", "email", "courriel", "mail"],
                        &[],
                    ) {
                        primary.email = mail.to_string();
                    }
                }
            }
        }
        guard.active_account_id = PRIMARY_ACCOUNT_ID.to_string();
        guard.manifest.active_account_id = PRIMARY_ACCOUNT_ID.to_string();
        guard.save_manifest();
        if guard.tfa_overlay.is_none() {
            guard.tfa_overlay = load_mobile_tfa_overlay(guard.root_dir.as_deref());
        }
        apply_activity_days(&node, &guard)?;
        let pending_fails = guard
            .pending_failed_unlocks
            .remove(PRIMARY_ACCOUNT_ID)
            .unwrap_or_default();
        {
            let locked_store = node.store().lock().unwrap_or_else(|err| err.into_inner());
            for (ts_secs, detail) in pending_fails {
                let _ = locked_store.record_activity_at(
                    ts_secs.saturating_mul(1000),
                    "unlock_failed",
                    "Tentative de déverrouillage refusée",
                    &detail,
                    None,
                    None,
                );
            }
            let _ = locked_store.record_activity(
                "unlock_success",
                "Coffre déverrouillé",
                "Déverrouillage local sur cet appareil.",
                None,
                None,
            );
        }
        guard.sessions.insert(
            PRIMARY_ACCOUNT_ID.to_string(),
            AccountSession {
                linked_totp: Mutex::new(None),
                node,
                path: db_path.clone(),
            },
        )
    };
    if let Some(prev) = previous {
        runtime.block_on(prev.node.shutdown());
    }

    Ok(MobileStatus {
        unlocked: true,
        path: db_path.display().to_string(),
        vault_count,
        item_count,
        has_recovery_code,
    })
}

pub fn lock_vault() -> Result<(), String> {
    let sessions: Vec<AccountSession> = {
        let mut guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
        guard.lock_generation = guard.lock_generation.wrapping_add(1);
        guard.breached_counts.clear();
        guard.hibp_last_checked.clear();
        guard.sessions.drain().map(|(_, sess)| sess).collect()
    };
    if let Ok(rt) = shared_runtime() {
        for sess in sessions {
            rt.block_on(sess.node.shutdown());
        }
    }
    Ok(())
}

pub fn current_status() -> Result<MobileStatus, String> {
    with_store(|store, path| {
        let vault_count = store.list_vaults().map_err(|e| e.to_string())?.len() as u32;
        let item_count = store.list_all_items().map_err(|e| e.to_string())?.len() as u32;
        let has_recovery_code = store
            .has_recovery_code()
            .map_err(|e| e.to_string())?
            .is_some();
        Ok(MobileStatus {
            unlocked: true,
            path: path.display().to_string(),
            vault_count,
            item_count,
            has_recovery_code,
        })
    })
}

pub fn create_recovery_code() -> Result<String, String> {
    with_store_mut(|store| {
        let code = store
            .create_recovery_code()
            .map(|code| code.to_string())
            .map_err(|e| e.to_string())?;
        let _ = store.record_activity(
            "recovery_created",
            "Clé de secours générée",
            "Nouvelle clé d'urgence créée sur cet appareil.",
            None,
            None,
        );
        Ok(code)
    })
}

pub fn list_vaults() -> Result<Vec<MobileVault>, String> {
    with_store(|store, _| {
        let vaults = store.list_vaults().map_err(|e| e.to_string())?;
        let mut out = Vec::with_capacity(vaults.len());
        for vault in vaults {
            let count = store
                .list_items(vault.id)
                .map(|items| items.len() as u32)
                .unwrap_or(0);
            out.push(MobileVault {
                icon_slug: vault_core::vault_icon_slug(
                    &vault.icon, vault.id, vault.kind == VaultKind::Personal,
                ).to_owned(),
                can_manage: store.can_manage(vault.id).map_err(|e| e.to_string())?,
                id: vault.id.to_string(),
                name: vault.name,
                kind: vault.kind.as_str().to_string(),
                role: vault.role.as_str().to_string(),
                item_count: count,
            });
        }
        Ok(out)
    })
}

pub fn set_vault_icon(vault_id: String, slug: String) -> Result<(), String> {
    let id = parse_uuid(&vault_id)?;
    if !vault_core::is_vault_art(&slug) {
        return Err("Invalid vault icon".into());
    }
    with_store_mut(|store| {
        let vault = store.list_vaults().map_err(|e| e.to_string())?
            .into_iter().find(|vault| vault.id == id).ok_or("Vault unavailable")?;
        store.set_vault_details(id, &vault.name, &format!("fluent:{slug}"), &vault.description)
            .map(|_| ()).map_err(|e| e.to_string())
    })
}

pub fn create_vault(name: String) -> Result<String, String> {
    with_store_mut(|store| {
        let id = store
            .create_vault(&name, VaultKind::Shared)
            .map_err(|e| e.to_string())?;
        Ok(id.to_string())
    })
}

pub fn delete_vault(vault_id: String) -> Result<(), String> {
    let id = parse_uuid(&vault_id)?;
    with_store_mut(|store| store.delete_vault(id).map_err(|e| e.to_string()))
}

pub fn list_items(vault_id: Option<String>, section: String) -> Result<Vec<MobileItemSummary>, String> {
    let target_vault = match vault_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => Some(parse_uuid(raw)?),
        None => None,
    };
    with_store(|store, _| {
        let mut items = match section.as_str() {
            "archived" => store.list_archived_items().map_err(|e| e.to_string())?,
            "trash" => store.list_deleted_items().map_err(|e| e.to_string())?,
            "favorites" => store
                .list_all_items()
                .map_err(|e| e.to_string())?
                .into_iter()
                .filter(|item| item.favorite)
                .collect(),
            "vault" => {
                let id = target_vault.ok_or("coffre manquant")?;
                store.list_items(id).map_err(|e| e.to_string())?
            }
            _ => store.list_all_items().map_err(|e| e.to_string())?,
        };
        if let Some(vid) = target_vault {
            items.retain(|item| item.vault_id == vid);
        }
        Ok(items.iter().map(to_summary).collect())
    })
}

pub fn search_items(query: String) -> Result<Vec<MobileItemSummary>, String> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return list_items(None, "all".into());
    }
    with_store(|store, _| {
        let all = store.list_all_items().map_err(|e| e.to_string())?;
        let found = all
            .into_iter()
            .filter(|item| {
                item.title.to_lowercase().contains(&needle)
                    || item.username.to_lowercase().contains(&needle)
                    || item
                        .urls
                        .iter()
                        .any(|url| url.to_lowercase().contains(&needle))
                    || item
                        .tags
                        .iter()
                        .any(|tag| tag.to_lowercase().contains(&needle))
                    || item
                        .custom_fields
                        .iter()
                        .any(|field| field.name.to_lowercase().contains(&needle))
            })
            .map(|item| to_summary(&item))
            .collect();
        Ok(found)
    })
}

pub fn get_item(item_id: String) -> Result<MobileItemDetail, String> {
    let id = parse_uuid(&item_id)?;
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.active_session().ok_or("coffre verrouillé")?;
    let account = guard.sessions.iter().find(|(_, session)| std::ptr::eq(*session, active))
        .map(|(id, _)| id.clone()).ok_or("compte introuvable")?;
    let store = active.node.store().lock().unwrap_or_else(|err| err.into_inner());
    {
        let item = store.get_item_any(id).map_err(|e| e.to_string())?;
        let totp = item.totp_uri.as_deref().and_then(|uri| totp_now(uri).ok());
        let history_json = store.item_history(id).ok()
            .and_then(|events| serde_json::to_string(&events).ok());
        Ok(MobileItemDetail {
            history_json,
            source_account_id: account,
            usage_json: mobile_usage(&store, id).ok(),
            id: item.id.to_string(),
            vault_id: item.vault_id.to_string(),
            kind: item.kind.as_str().to_string(),
            title: item.title,
            username: item.username,
            password: item.password.to_string(),
            urls: item.urls,
            notes: item.notes.to_string(),
            custom_fields: item
                .custom_fields
                .into_iter()
                .map(|f| MobileCustomField {
                    name: f.name,
                    value: f.value.to_string(),
                    kind: f.kind,
                    section: f.section,
                })
                .collect(),
            passkeys: item
                .passkeys
                .into_iter()
                .map(|pk| MobilePasskey {
                    credential_id: pk.credential_id,
                    rp_id: pk.rp_id,
                    rp_name: pk.rp_name,
                    user_name: pk.user_name,
                    user_display_name: pk.user_display_name,
                    created_at_unix: pk.created_at_unix,
                })
                .collect(),
            tags: item.tags,
            favorite: item.favorite,
            archived: item.archived,
            deleted: item.deleted,
            totp_uri: item.totp_uri.map(|u| u.to_string()),
            totp_code: totp.as_ref().map(|c| c.code.clone()),
            totp_seconds: totp.as_ref().map(|c| c.seconds_remaining).unwrap_or(0),
            totp_period: totp.as_ref().map(|c| c.period).unwrap_or(30),
            updated_ms: item.updated.ts,
        })
    }
}

fn mobile_usage(store: &Store, id: uuid::Uuid) -> Result<String, String> {
    let events = store.item_activity(id).map_err(|e| e.to_string())?;
    let usage: Vec<_> = events.into_iter().filter(|event| event.is_usage())
        .map(|event| {
            let code = match event.detail.as_str() {
                value if value.starts_with("two-factor") => "two-factor",
                value if value.starts_with("field ") => "field",
                value if value.starts_with("file ") => "file",
                "password read by an agent" => "password read",
                _ if event.kind == "agent" => "item read",
                _ => "",
            };
            (event.created_at, event.kind, code)
        }).collect();
    serde_json::to_string(&usage).map_err(|e| e.to_string())
}

pub fn record_field_usage(account_id: String, item_id: String, vault_id: String, copied: bool) -> Result<String, String> {
    let id = parse_uuid(&item_id)?;
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    let session = guard.sessions.get(&account_id).ok_or("coffre verrouillé")?;
    if !guard.active_session().is_some_and(|active| std::ptr::eq(active, session)) {
        return Err("compte inactif".into());
    }
    let store = session.node.store().lock().unwrap_or_else(|err| err.into_inner());
    let item = store.get_item_any(id).map_err(|e| e.to_string())?;
    if item.vault_id.to_string() != vault_id { return Err("coffre introuvable".into()) }
    let kind = if copied { "field_copy" } else { "field_view" };
    store.record_activity(kind, &item.title, "", Some(id), Some(item.vault_id)).map_err(|e| e.to_string())?;
    mobile_usage(&store, id)
}

pub fn save_item(vault_id: String, draft: MobileItemDraft) -> Result<String, String> {
    let v_id = parse_uuid(&vault_id)?;
    let existing_id = match draft.id.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(raw) => Some(parse_uuid(raw)?),
        None => None,
    };
    let kind = ItemKind::parse(&draft.kind).unwrap_or(ItemKind::Login);
    let item_draft = ItemDraft {
        id: existing_id,
        kind,
        title: if draft.title.trim().is_empty() {
            "Sans titre".into()
        } else {
            draft.title.trim().to_string()
        },
        urls: draft
            .urls
            .into_iter()
            .map(|u| u.trim().to_string())
            .filter(|u| !u.is_empty())
            .collect(),
        username: draft.username,
        password: Zeroizing::new(draft.password),
        totp_uri: draft
            .totp_uri
            .map(|u| u.trim().to_string())
            .filter(|u| !u.is_empty())
            .map(Zeroizing::new),
        notes: Zeroizing::new(draft.notes),
        custom_fields: draft
            .custom_fields
            .into_iter()
            .filter(|f| !f.name.trim().is_empty() || !f.value.trim().is_empty())
            .map(|f| CustomField {
                name: f.name,
                value: Zeroizing::new(f.value),
                kind: if f.kind.is_empty() {
                    "text".into()
                } else {
                    f.kind
                },
                section: f.section,
            })
            .collect(),
        tags: draft
            .tags
            .into_iter()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect(),
        favorite: draft.favorite,
        attachments: Vec::new(),
        passkeys: Vec::new(),
    };

    with_store_mut(|store| {
        let saved = store.put_item(v_id, item_draft).map_err(|e| e.to_string())?;
        Ok(saved.id.to_string())
    })
}

pub fn toggle_favorite(item_id: String, favorite: bool) -> Result<(), String> {
    let id = parse_uuid(&item_id)?;
    with_store_mut(|store| {
        store
            .set_favorite(id, favorite)
            .map(|_| ())
            .map_err(|e| e.to_string())
    })
}

pub fn archive_item(item_id: String, archived: bool) -> Result<(), String> {
    let id = parse_uuid(&item_id)?;
    with_store_mut(|store| {
        store
            .archive_item(id, archived)
            .map(|_| ())
            .map_err(|e| e.to_string())
    })
}

pub fn delete_item(item_id: String) -> Result<(), String> {
    let id = parse_uuid(&item_id)?;
    with_store_mut(|store| store.delete_item(id).map_err(|e| e.to_string()))
}

pub fn move_item_to_vault(item_id: String, target_vault_id: String) -> Result<String, String> {
    let id = parse_uuid(&item_id)?;
    let target = parse_uuid(&target_vault_id)?;
    with_store_mut(|store| {
        let moved = store.move_item(id, target).map_err(|e| e.to_string())?;
        Ok(moved.id.to_string())
    })
}

pub fn duplicate_item(
    item_id: String,
    target_vault_id: Option<String>,
) -> Result<String, String> {
    let id = parse_uuid(&item_id)?;
    let target = match target_vault_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(parse_uuid(raw)?),
        None => None,
    };
    with_store_mut(|store| {
        let copy = store
            .duplicate_item(id, target)
            .map_err(|e| e.to_string())?;
        Ok(copy.id.to_string())
    })
}

pub fn restore_item(item_id: String) -> Result<(), String> {
    let id = parse_uuid(&item_id)?;
    with_store_mut(|store| {
        store
            .restore_item(id)
            .map(|_| ())
            .map_err(|e| e.to_string())
    })
}

pub fn purge_item(item_id: String) -> Result<(), String> {
    let id = parse_uuid(&item_id)?;
    with_store_mut(|store| store.purge_item(id).map_err(|e| e.to_string()))
}

pub fn empty_trash() -> Result<u64, String> {
    with_store_mut(|store| store.empty_trash().map_err(|e| e.to_string()))
}

pub fn get_totp(item_id: String) -> Result<MobileTotp, String> {
    let id = parse_uuid(&item_id)?;
    with_store(|store, _| {
        let item = store.get_item_any(id).map_err(|e| e.to_string())?;
        let uri = item
            .totp_uri
            .as_deref()
            .ok_or("cette entrée n'a pas de code 2FA")?;
        let code = totp_now(uri).map_err(|e| e.to_string())?;
        Ok(MobileTotp {
            code: code.code,
            seconds_remaining: code.seconds_remaining,
            period: code.period,
        })
    })
}

pub fn generate_password(length: usize, digits: bool, symbols: bool) -> Result<String, String> {
    let options = PasswordOptions {
        length,
        digits,
        symbols,
        ..PasswordOptions::default()
    };
    core_generate_password(options).map_err(|e| e.to_string())
}

pub fn preview_1pux(path: String) -> Result<Mobile1PuxPreview, String> {
    if !is_unlocked() {
        return Err("coffre verrouillé".into());
    }
    let preview = preview_1password_1pux_file(Path::new(&path)).map_err(|e| e.to_string())?;
    Ok(Mobile1PuxPreview {
        passwords_count: preview.passwords_count,
        account_name: preview.account_name,
        vaults: preview
            .vaults
            .into_iter()
            .map(|v| Mobile1PuxVaultPreview {
                name: v.name,
                vault_type: v.vault_type,
                active_count: v.active_count,
                archived_count: v.archived_count,
            })
            .collect(),
        total_items: preview.total_items,
        total_archived: preview.total_archived,
        skipped_trashed: preview.skipped_trashed,
        attachments_skipped: preview.attachments_skipped,
    })
}

pub fn import_1pux(
    path: String,
    account_id: String,
    preserve_vaults: bool,
    target_vault_id: Option<String>,
) -> Result<Mobile1PuxReport, String> {
    let mode = if preserve_vaults {
        OnePuxImportMode::PreserveVaults
    } else {
        let raw = target_vault_id.as_deref().ok_or("coffre cible manquant")?;
        OnePuxImportMode::SingleVault(parse_uuid(raw)?)
    };
    with_import_store(&account_id, |store| {
        let report = store
            .import_1password_1pux_file(Path::new(&path), mode)
            .map_err(|e| e.to_string())?;
        let changed = report.imported + report.items_updated > 0 || !report.vaults_created.is_empty();
        let summary = Mobile1PuxReport {
            passwords_added: report.passwords_added,
            items_updated: report.items_updated,
            items_ambiguous: report.items_ambiguous,
            items_conflicting: report.items_conflicting,
            items_skipped: report.items_skipped,
            imported: report.imported,
            archived: report.archived,
            vaults_created: report.vaults_created,
            skipped_trashed: report.skipped_trashed,
            attachments_skipped: report.attachments_skipped,
        };
        Ok((summary, changed))
    })
}

fn transfer_routes(store: &Store, payload: &str) -> Result<Vec<MobileTransferRoute>, String> {
    use vault_core::AppleVaultTarget::*;
    store.preview_apple_destinations(payload).map_err(|err| err.to_string())?
        .into_iter().map(|route| {
            let (action, id) = match route.target {
                Personal(id) => (MobileTransferAction::Personal, id),
                Existing(id) => (MobileTransferAction::Existing, Some(id)),
                Create => (MobileTransferAction::Create, None),
                Ambiguous => (MobileTransferAction::Ambiguous, None),
                ReadOnly => (MobileTransferAction::Restricted, None),
                Missing | Unassigned => return Err("Incomplete transfer plan".into()),
            };
            Ok(MobileTransferRoute {
                source: route.source,
                entries: route.entries,
                action,
                vault_id: id.map(|id| id.to_string()),
            })
        }).collect()
}

pub fn preview_credential_exchange(json_payload: String) -> Result<MobileTransferPreview, String> {
    let payload = Zeroizing::new(json_payload);
    let preview = vault_core::preview_cxf_json(&payload).map_err(|_| "Invalid transfer".to_string())?;
    let routes = with_store(|store, _| transfer_routes(store, &payload))?;
    Ok(MobileTransferPreview {
        passkeys_count: preview.passkeys_count,
        routes,
        passwords_count: preview.passwords_count,
        total_items: preview.total_items,
        collections: preview.collections,
    })
}

fn mobile_cxf_report(report: vault_core::CxfImportReport) -> MobileCxfReport {
    MobileCxfReport {
        review: report.review.into_iter().map(|(label, source, passkeys, reason)| MobileTransferIssue {
            label, source, passkeys, reason: reason.into(),
        }).collect(),
        passkeys_count: report.passkeys_count,
        passkey_dates_repaired: report.passkey_dates_repaired,
        passkeys_repeated: report.passkeys_repeated,
        passkeys_deferred: report.passkeys_deferred,
        passkeys_unmatched: report.passkeys_unmatched,
        passkeys_vault_deferred: report.passkeys_vault_deferred,
        passwords_added: report.passwords_added,
        totps_added: report.totps_added,
        exporter: report.exporter,
        items_created: report.items_created,
        items_updated: report.items_updated,
        items_deferred: report.items_deferred,
        passkeys_imported: report.passkeys_imported,
        passkeys_skipped: report.passkeys_skipped,
        total_items: report.total_items,
        deferred_unassigned: report.deferrals.unassigned,
        deferred_missing_vault: report.deferrals.missing_vault,
        deferred_ambiguous_vault: report.deferrals.ambiguous_vault,
        deferred_read_only: report.deferrals.read_only,
        deferred_unsupported: report.deferrals.unsupported,
        deferred_invalid_totp: report.deferrals.invalid_totp,
        deferred_unmatched_login: report.deferrals.unmatched_login,
    }
}

/// Keep the destination pinned while importing, even if a background unlock changes the active session.
pub fn import_credential_exchange(
    reviewed_routes: Vec<MobileTransferRoute>,
    json_payload: String,
    account_id: String,
) -> Result<MobileCxfReport, String> {
    // Only the single-key projection includes a destination. The native exchange
    // serializes accounts itself and never copies arbitrary top-level fields.
    #[derive(Deserialize)]
    struct Selection {
        #[serde(rename = "selectedVaultId")]
        vault: Option<Uuid>,
    }
    let payload = Zeroizing::new(json_payload);
    let selection: Selection = serde_json::from_str(&payload)
        .map_err(|_| "Invalid transfer destination".to_string())?;
    with_import_store(&account_id, |store| {
        // A sync between review and confirmation must never redirect entries into a new share.
        if selection.vault.is_none() && transfer_routes(store, &payload)? != reviewed_routes {
            return Err("TRANSFER_DESTINATIONS_CHANGED".into());
        }
        let report = store.import_apple_exchange(&payload, selection.vault).map_err(|err| err.to_string())?;
        let changed = report.items_created + report.items_updated > 0;
        Ok((mobile_cxf_report(report), changed))
    })
}

fn with_import_store<T>(
    account_id: &str,
    run: impl FnOnce(&mut Store) -> Result<(T, bool), String>,
) -> Result<T, String> {
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    if guard.active_account_id != account_id {
        return Err("Destination account changed".into());
    }
    let session = guard.sessions.get(account_id).ok_or("Destination account locked")?;
    let mut store = session.node.store().lock().unwrap_or_else(|err| err.into_inner());
    if !device_ready(&store)? {
        return Err("DEVICE_PROOF_REQUIRED".into());
    }
    let (report, changed) = run(&mut store)?;
    drop(store);
    if changed {
        session.node.notify_local_change();
    }
    Ok(report)
}

pub fn import_cxf_json(
    json_payload: String,
    target_vault_id: Option<String>,
) -> Result<MobileCxfReport, String> {
    let target_vid = match target_vault_id.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(raw) => Some(parse_uuid(raw)?),
        None => None,
    };
    with_store_mut(|store| {
        if !device_ready(store)? {
            return Err("DEVICE_PROOF_REQUIRED".into());
        }
        let report = store
            .import_cxf_json(&json_payload, target_vid)
            .map_err(|e| e.to_string())?;
        Ok(mobile_cxf_report(report))
    })
}

pub fn import_cxf_file(
    path: String,
    account_id: String,
    target_vault_id: Option<String>,
) -> Result<MobileCxfReport, String> {
    let target_vid = match target_vault_id.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(raw) => Some(parse_uuid(raw)?),
        None => None,
    };
    with_import_store(&account_id, |store| {
        let report = store
            .import_cxf_file(Path::new(&path), target_vid)
            .map_err(|e| e.to_string())?;
        let changed = report.items_created + report.items_updated > 0;
        Ok((mobile_cxf_report(report), changed))
    })
}

pub fn remove_passkey(item_id: String, credential_id: String) -> Result<(), String> {
    let id = parse_uuid(&item_id)?;
    with_store_mut(|store| {
        store
            .remove_passkey(id, &credential_id)
            .map(|_| ())
            .map_err(|e| e.to_string())
    })
}

pub fn validate_totp_qr(raw: String) -> Result<String, String> {
    normalize_single_totp_qr(&raw).map_err(|e| e.to_string())
}

pub fn parse_google_auth_qr_batch(raw: String) -> Result<MobileGoogleAuthBatch, String> {
    let batch = parse_google_auth_qr(&raw).map_err(|e| e.to_string())?;
    Ok(MobileGoogleAuthBatch {
        batch_size: batch.batch_size,
        batch_index: batch.batch_index,
        batch_id: batch.batch_id,
        entries: batch
            .entries
            .into_iter()
            .map(|e| MobileGoogleAuthEntry {
                issuer: e.issuer,
                account: e.account,
                totp_uri: e.totp_uri,
                is_hotp: e.is_hotp,
                digits: e.digits,
                algorithm: e.algorithm,
            })
            .collect(),
    })
}

pub fn preview_google_auth_import(
    qr_payloads: Vec<String>,
) -> Result<Vec<MobileGoogleAuthMatch>, String> {
    let mut all_entries = Vec::new();
    for raw in qr_payloads {
        let batch = parse_google_auth_qr(&raw).map_err(|e| e.to_string())?;
        all_entries.extend(batch.entries);
    }
    with_store(|store, _| {
        let matched = store
            .preview_google_auth_entries(&all_entries)
            .map_err(|e| e.to_string())?;
        Ok(matched
            .into_iter()
            .map(|m| MobileGoogleAuthMatch {
                issuer: m.issuer,
                account: m.account,
                totp_uri: m.totp_uri,
                is_hotp: m.is_hotp,
                suggested_action: m.suggested_action,
                matched_item_id: m.matched_item_id,
                matched_item_title: m.matched_item_title,
                matched_item_username: m.matched_item_username,
                matched_vault_id: m.matched_vault_id,
            })
            .collect())
    })
}

pub fn apply_google_auth_import(
    decisions: Vec<MobileGoogleAuthDecision>,
    default_vault_id: String,
) -> Result<MobileGoogleAuthReport, String> {
    let default_vid = parse_uuid(&default_vault_id)?;
    let core_decisions: Vec<GoogleAuthDecision> = decisions
        .into_iter()
        .map(|d| GoogleAuthDecision {
            action: d.action,
            target_item_id: d.target_item_id,
            vault_id: d.vault_id,
            title: d.title,
            username: d.username,
            totp_uri: d.totp_uri,
        })
        .collect();
    with_store_mut(|store| {
        let report = store
            .apply_google_auth_import(core_decisions, default_vid)
            .map_err(|e| e.to_string())?;
        Ok(MobileGoogleAuthReport {
            attached: report.attached,
            replaced: report.replaced,
            created: report.created,
            skipped: report.skipped,
        })
    })
}

pub fn move_totp_to_item(
    from_item_id: String,
    to_item_id: String,
    include_recovery_codes: bool,
    overwrite_target: bool,
) -> Result<bool, String> {
    let from_id = parse_uuid(&from_item_id)?;
    let to_id = parse_uuid(&to_item_id)?;
    with_store_mut(|store| {
        let report = store
            .move_totp(from_id, to_id, include_recovery_codes, overwrite_target)
            .map_err(|e| e.to_string())?;
        Ok(report.moved_recovery_codes)
    })
}

/// Wrong two-factor codes or master passwords allowed in the window below, as on the desktop.
const TWO_FACTOR_MAX_FAILURES: usize = 5;
const TWO_FACTOR_WINDOW: Duration = Duration::from_secs(15 * 60);

// The verifier accepts the preceding, current and next 30-second step.
// Use a rolling window so a step boundary cannot give a code more guesses.
const OTP_ACCEPTANCE_WINDOW: Duration = Duration::from_secs(3 * 30);
const OTP_MAX_FAILURES: usize = 3;

fn two_factor_failures() -> &'static Mutex<Vec<(std::time::Instant, bool)>> {
    static FAILURES: OnceLock<Mutex<Vec<(std::time::Instant, bool)>>> = OnceLock::new();
    FAILURES.get_or_init(|| Mutex::new(Vec::new()))
}

fn check_two_factor_rate_limit() -> Result<(), String> {
    let mut failures = two_factor_failures()
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    check_attempt_window(&mut failures, std::time::Instant::now())
}

fn check_attempt_window(
    failures: &mut Vec<(std::time::Instant, bool)>,
    now: std::time::Instant,
) -> Result<(), String> {
    failures.retain(|(at, _)| now.duration_since(*at) < TWO_FACTOR_WINDOW);
    if failures.len() >= TWO_FACTOR_MAX_FAILURES {
        return Err("Trop d'essais. Réessayez dans 15 minutes.".into());
    }
    let recent = failures.iter().filter(|(at, otp)| {
        *otp && now.duration_since(*at) < OTP_ACCEPTANCE_WINDOW
    });
    if recent.count() >= OTP_MAX_FAILURES {
        return Err("OTP_RATE_LIMIT".into());
    }
    Ok(())
}

fn record_two_factor_failure(otp: bool) {
    two_factor_failures()
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .push((std::time::Instant::now(), otp));
}

pub struct MobileTotpSetup {
    pub secret: String,
    pub otpauth_uri: String,
}

/// Whether the account has a two-factor code, set here or on another of the person's devices.
pub fn account_totp_enabled() -> Result<bool, String> {
    with_store(|store, _| {
        store
            .has_account_totp()
            .map(|created| created.is_some())
            .map_err(|e| e.to_string())
    })
}

fn device_ready(store: &Store) -> Result<bool, String> {
    Ok(store.has_account_totp().map_err(|e| e.to_string())?.is_some()
        && !store.needs_totp_on_this_device().map_err(|e| e.to_string())?)
}

pub fn account_totp_ready() -> Result<bool, String> {
    with_store(|store, _| device_ready(store))
}

/// Fetch before asking for a short-lived code. Flutter only receives a
/// single-use handle, bound to this unlocked session, never the sealed factor.
pub fn prepare_linked_totp() -> Result<String, String> {
    check_two_factor_rate_limit()?;
    let (node, generation) = {
        let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
        let session = guard.active_session().ok_or("SESSION_CHANGED")?;
        (session.node.clone(), guard.lock_generation)
    };
    let (source, sealed) = shared_runtime()?.block_on(node.linked_guard()).map_err(|err| match err {
        vault_sync::SyncError::Untrusted => "NOT_LINKED",
        vault_sync::SyncError::Net(_) => "SYNC_FAILED",
        _ => "PROTECTION_UNAVAILABLE",
    })?;
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.active_session().ok_or("SESSION_CHANGED")?;
    if generation != guard.lock_generation || !std::ptr::eq(active.node.store(), node.store()) {
        return Err("SESSION_CHANGED".into());
    }
    let id = Uuid::new_v4().to_string();
    let mut pending = active.linked_totp.lock().unwrap_or_else(|err| err.into_inner());
    *pending = Some(PendingLinkedTotp {
        id: id.clone(),
        created: std::time::Instant::now(),
        source,
        sealed,
    });
    Ok(id)
}

/// Validate a synced factor or recover it from an already linked device. Do not
/// hold the session lock across network I/O or confirm a different session.
pub fn confirm_synced_totp(
    code: String,
    pairing_qr: Option<String>,
    recovery_id: Option<String>,
) -> Result<(), String> {
    if pairing_qr.is_some() && recovery_id.is_some() {
        return Err("SESSION_CHANGED".into());
    }
    let code = Zeroizing::new(code);
    let node = {
        let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
        guard.active_session().ok_or("SESSION_CHANGED")?.node.clone()
    };
    check_two_factor_rate_limit()?;
    let recovery = if let Some(qr) = pairing_qr {
        let qr = Zeroizing::new(qr);
        Some(shared_runtime()?.block_on(node.legacy_guard(&qr)).map_err(|err| match err {
            vault_sync::SyncError::BadToken => "INVALID_PAIRING_QR",
            vault_sync::SyncError::Untrusted => "NOT_LINKED",
            _ => "SYNC_FAILED",
        })?)
    } else {
        None
    };
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.active_session().ok_or("SESSION_CHANGED")?;
    if !std::ptr::eq(active.node.store(), node.store()) {
        return Err("SESSION_CHANGED".into());
    }
    let recovery = if let Some(id) = recovery_id {
        let mut pending = active.linked_totp.lock().unwrap_or_else(|err| err.into_inner());
        let proof = pending.take_if(|proof| proof.id == id).ok_or("SESSION_CHANGED")?;
        if proof.created.elapsed() >= Duration::from_secs(90) {
            return Err("RECOVERY_EXPIRED".into());
        }
        Some((proof.source, proof.sealed))
    } else {
        recovery
    };
    let mut store = node.store().lock().unwrap_or_else(|err| err.into_inner());
    check_two_factor_rate_limit()?;
    let verified = if let Some((source, sealed)) = recovery {
        store.recover_legacy_guard(&source, &sealed, code.trim())
    } else if store.needs_totp_on_this_device().map_err(|e| e.to_string())? {
        store.confirm_device_with_totp(code.trim())
    } else {
        return Err("SESSION_CHANGED".into());
    }.map_err(|_| "SYNC_FAILED")?;
    if !verified {
        record_two_factor_failure(true);
        return Err("Code 2FA incorrect ou déjà utilisé.".into());
    }
    drop(store);
    node.notify_local_change();
    Ok(())
}

/// The open account, named for the two-factor page, and how many other devices of the person
/// this phone knows: when there are some, the account's code may already live on one of them.
pub struct MobileTotpContext {
    pub account_name: String,
    pub account_email: String,
    pub other_devices: u32,
    pub can_create: bool,
}

pub fn account_totp_context() -> Result<MobileTotpContext, String> {
    let (account_name, account_email) = {
        let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
        let active_id = if guard.active_account_id.is_empty() {
            PRIMARY_ACCOUNT_ID
        } else {
            guard.active_account_id.as_str()
        };
        guard
            .manifest
            .accounts
            .iter()
            .find(|a| a.id == active_id)
            .map(|m| (m.name.trim().to_string(), m.email.trim().to_string()))
            .unwrap_or_default()
    };
    let (other_devices, can_create) = with_store(|store, _| {
        Ok((
            store.other_own_device_count().map_err(|e| e.to_string())?,
            store.can_start_account_totp().map_err(|e| e.to_string())?,
        ))
    })?;
    Ok(MobileTotpContext {
        account_name,
        account_email,
        other_devices,
        can_create,
    })
}

/// A new secret for the account's two-factor code, to add to an authenticator app.
pub fn begin_account_totp() -> Result<MobileTotpSetup, String> {
    let label = {
        let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
        let active_id = if guard.active_account_id.is_empty() {
            PRIMARY_ACCOUNT_ID
        } else {
            guard.active_account_id.as_str()
        };
        guard
            .manifest
            .accounts
            .iter()
            .find(|a| a.id == active_id)
            .map(|m| if m.email.trim().is_empty() { m.name.clone() } else { m.email.clone() })
            .filter(|label| !label.trim().is_empty())
            .unwrap_or_else(|| "Compte".to_string())
    };
    let secret = vault_core::generate_totp_secret().map_err(|e| e.to_string())?;
    let otpauth_uri = vault_core::build_totp_otpauth_uri("LocalVault", &label, &secret);
    Ok(MobileTotpSetup {
        secret: secret.to_string(),
        otpauth_uri,
    })
}

pub fn enable_account_totp(current_password: String, secret: String, code: String) -> Result<(), String> {
    check_two_factor_rate_limit()?;
    let current_password = Zeroizing::new(current_password);
    let secret = Zeroizing::new(secret);
    let mut invalid_code = false;
    let outcome = with_store_mut(|store| {
        if !store.can_start_account_totp().map_err(|e| e.to_string())? {
            return Err("RECOVERY_REQUIRED".into());
        }
        store
            .enable_account_totp(&current_password, &secret, code.trim())
            .inspect_err(|err| invalid_code = matches!(err, vault_core::Error::Totp(_)))
            .map(|_| ())
            .map_err(|e| match e {
                vault_core::Error::BadPassword => "Mot de passe incorrect.".to_string(),
                vault_core::Error::Totp(_) => "Code 2FA incorrect.".to_string(),
                other => other.to_string(),
            })
    });
    if outcome.is_err() {
        record_two_factor_failure(invalid_code);
    }
    outcome
}

/// Moves the account's two-factor code to another authenticator app, on every device of the
/// account: the master password, the current code and a code from the new app.
pub fn replace_account_totp(
    current_password: String,
    current_code: String,
    secret: String,
    code: String,
) -> Result<(), String> {
    check_two_factor_rate_limit()?;
    let current_password = Zeroizing::new(current_password);
    let secret = Zeroizing::new(secret);
    let mut invalid_code = false;
    let outcome = with_store_mut(|store| {
        store
            .replace_account_totp(&current_password, current_code.trim(), &secret, code.trim())
            .inspect_err(|err| invalid_code = matches!(err, vault_core::Error::Totp(_)))
            .map(|_| ())
            .map_err(|e| match e {
                vault_core::Error::BadPassword => "Mot de passe incorrect.".to_string(),
                vault_core::Error::Totp(detail) => format!("Code 2FA : {detail}."),
                other => other.to_string(),
            })
    });
    if outcome.is_err() {
        record_two_factor_failure(invalid_code);
    }
    outcome
}

/// True when showing the pairing code needs the account's two-factor code: the new device would
/// join as administrator of the account's protected vaults.
pub struct DeviceLinkPreview {
    pub name: String,
    pub code: String,
    pub request: bool,
}

pub fn preview_device_link(payload: String) -> Result<DeviceLinkPreview, String> {
    if let Ok(request) = vault_sync::LinkRequest::parse(&payload) {
        return Ok(DeviceLinkPreview {
            name: request.name().to_owned(),
            code: request.code(),
            request: true,
        });
    }
    let pairing = vault_sync::parse_pairing_payload(&payload).map_err(|_| "INVALID_PAIRING_QR")?;
    Ok(DeviceLinkPreview {
        name: pairing.device_name,
        code: vault_sync::pairing_code(&payload).map_err(|_| "INVALID_PAIRING_QR")?,
        request: false,
    })
}

pub fn authorize_computer(
    payload: String,
    totp_code: String,
    current_password: Option<String>,
    account_id: String,
) -> Result<(), String> {
    let request = vault_sync::LinkRequest::parse(&payload).map_err(|_| "INVALID_PAIRING_QR")?;
    let (node, pairing) = issue_mobile_pairing(Some(totp_code), current_password, Some(&account_id))?;
    shared_runtime()?.block_on(request.reply(&node, &pairing)).map_err(|_| "LINK_FAILED".into())
}

pub fn pairing_needs_two_factor() -> Result<bool, String> {
    with_store(|store, _| store.administers_protected_vault().map_err(|e| e.to_string()))
}

/// The pairing code. `totp_code` is the account's two-factor code, required when
/// [`pairing_needs_two_factor`]; the app asks Face ID or the passcode before calling, or else
/// the master password, passed as `current_password` and checked here.
pub fn get_pairing_payload(
    totp_code: Option<String>,
    current_password: Option<String>,
) -> Result<String, String> {
    issue_mobile_pairing(totp_code, current_password, None).map(|(_, payload)| payload)
}

fn issue_mobile_pairing(
    totp_code: Option<String>,
    current_password: Option<String>,
    expected_account: Option<&str>,
) -> Result<(Node, String), String> {
    let current_password = current_password.map(Zeroizing::new);
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.active_session().ok_or("coffre verrouillé")?;
    let active_id = if !guard.active_account_id.is_empty() {
        guard.active_account_id.as_str()
    } else {
        PRIMARY_ACCOUNT_ID
    };
    if expected_account.is_some_and(|id| id != active_id) {
        return Err("SESSION_CHANGED".into());
    }
    {
        let mut store = active
            .node
            .store()
            .lock()
            .map_err(|_| "coffre occupé".to_string())?;
        if expected_account.is_some() && !device_ready(&store)? {
            return Err("DEVICE_PROOF_REQUIRED".into());
        }
        if expected_account.is_some() || store.administers_protected_vault().map_err(|e| e.to_string())? {
            if store.has_account_totp().map_err(|e| e.to_string())?.is_none() {
                return Err("Activez d'abord la double authentification du compte (Réglages > Sécurité) : elle protège l'ajout d'un appareil.".into());
            }
            let code: String = totp_code
                .unwrap_or_default()
                .chars()
                .filter(char::is_ascii_digit)
                .collect();
            if code.len() != 6 {
                return Err("Code 2FA à 6 chiffres requis.".into());
            }
            check_two_factor_rate_limit()?;
            if let Some(password) = &current_password
                && !store.verify_master_password(password).map_err(|e| e.to_string())?
            {
                record_two_factor_failure(false);
                return Err("Mot de passe incorrect.".into());
            }
            if !store.verify_account_totp(&code).map_err(|e| e.to_string())? {
                record_two_factor_failure(true);
                return Err("Code 2FA incorrect ou déjà utilisé.".into());
            }
        }
    }
    let meta = guard.manifest.accounts.iter().find(|a| a.id == active_id);
    active
        .node
        .pairing_payload_with_account(
            meta.map(|m| m.name.as_str()),
            meta.map(|m| m.email.as_str()),
            meta.map(|m| m.color.as_str()),
        )
        .map(|pairing| (active.node.clone(), pairing))
        .map_err(|e| e.to_string())
}

pub fn accept_pairing(payload: String) -> Result<(), String> {
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.active_session().ok_or("coffre verrouillé")?;
    let rt = shared_runtime()?;
    rt.block_on(active.node.connect_with_pairing(&payload))
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn list_peers() -> Result<Vec<MobilePeer>, String> {
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.active_session().ok_or("coffre verrouillé")?;
    let peers = active
        .node
        .trusted_peer_summaries()
        .map_err(|e| e.to_string())?;
    Ok(peers
        .into_iter()
        .map(|peer| MobilePeer {
            device_name: peer.device_name,
            endpoint_id: peer.endpoint_id,
        })
        .collect())
}

pub fn sync_now() -> Result<u32, String> {
    // The app's lock is released before reaching the other devices: a device that does not
    // answer must not hold every other call of the app for the length of its timeouts.
    let nodes: Vec<Node> = {
        let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
        if guard.sessions.is_empty() {
            return Err("coffre verrouillé".into());
        }
        guard.sessions.values().map(|sess| sess.node.clone()).collect()
    };
    let rt = shared_runtime()?;
    let mut total_reports = 0u32;
    for node in &nodes {
        if let Ok(reports) = rt.block_on(node.sync_now()) {
            total_reports = total_reports.saturating_add(reports.len() as u32);
        }
    }
    Ok(total_reports)
}

pub fn sync_revision() -> u64 {
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    guard
        .sessions
        .values()
        .map(|sess| sess.node.change_revision())
        .sum()
}

/// Bind the folder to the verified account, never whichever session happened to
/// become active while iCloud was responding. No peer needs to be online.
pub fn configure_account_backup(
    account_id: String,
    path: String,
    snapshot: bool,
) -> Result<(), String> {
    let node = {
        let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
        if guard.active_account_id != account_id {
            return Err("SESSION_CHANGED".into());
        }
        let active = guard.active_session().ok_or("SESSION_CHANGED")?;
        if snapshot {
            let store = active.node.store().lock().map_err(|_| "DEVICE_PROOF_REQUIRED")?;
            if !device_ready(&store)? {
                return Err("DEVICE_PROOF_REQUIRED".into());
            }
        }
        active.node.clone()
    };
    let folder = if path.is_empty() {
        None
    } else {
        let root = PathBuf::from(path);
        if !root.is_absolute() {
            return Err("INVALID_BACKUP_PATH".into());
        }
        std::fs::create_dir_all(&root).map_err(|_| "BACKUP_WRITE_FAILED")?;
        Some(root)
    };
    let previous = node.sync_folder();
    let enabled = node.auto_backup_enabled();
    node.set_auto_backup_enabled(false);
    node.set_sync_folder(folder.clone());
    if snapshot && !matches!(node.backup_folder_now(), Ok(Some(_))) {
        node.set_sync_folder(previous);
        node.set_auto_backup_enabled(enabled);
        return Err("BACKUP_WRITE_FAILED".into());
    }
    node.set_auto_backup_enabled(folder.is_some());
    Ok(())
}

pub fn set_sync_folder(path: String) -> Result<u32, String> {
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.active_session().ok_or("coffre verrouillé")?;
    let trimmed = path.trim().to_string();
    let folder = if trimmed.is_empty() {
        None
    } else {
        let dir = PathBuf::from(&trimmed);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        Some(dir)
    };
    let node = active.node.clone();
    node.set_sync_folder(folder.clone());
    // The local unlock and second-factor checks need the session mutex too.
    // The sync can wait for several offline devices and only needs its node.
    drop(guard);
    if folder.is_some() {
        let rt = shared_runtime()?;
        let reports = rt
            .block_on(node.sync_now())
            .map_err(|e| e.to_string())?;
        let applied: u64 = reports.iter().map(|r| r.applied_ops).sum();
        return Ok(applied as u32);
    }
    Ok(0)
}

pub fn get_sync_folder() -> String {
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    guard
        .active_session()
        .and_then(|active| active.node.sync_folder())
        .map(|p| p.display().to_string())
        .unwrap_or_default()
}

pub struct MobileBackupInfo {
    pub version: u8,
    pub has_recovery_slot: bool,
    pub size_bytes: u64,
}

pub struct MobileCxfExport {
    pub json: String,
    pub items_exported: u64,
    pub passkeys_exported: u64,
}

pub struct MobileFolderBackupEntry {
    pub file_name: String,
    pub path: String,
    pub size_bytes: u64,
    pub modified_unix: u64,
}

pub fn set_auto_backup_enabled(enabled: bool) -> Result<(), String> {
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.active_session().ok_or("coffre verrouillé")?;
    active.node.set_auto_backup_enabled(enabled);
    Ok(())
}

pub fn get_auto_backup_enabled() -> bool {
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    guard
        .active_session()
        .map(|active| active.node.auto_backup_enabled())
        .unwrap_or(false)
}

pub fn backup_folder_now() -> Result<Option<MobileFolderBackupEntry>, String> {
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.active_session().ok_or("coffre verrouillé")?;
    let entry = active.node.backup_folder_now().map_err(|e| e.to_string())?;
    Ok(entry.map(|e| MobileFolderBackupEntry {
        file_name: e.filename,
        path: e.path,
        size_bytes: e.size_bytes,
        modified_unix: e.modified_unix,
    }))
}

pub fn list_folder_backups() -> Result<Vec<MobileFolderBackupEntry>, String> {
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.active_session().ok_or("coffre verrouillé")?;
    Ok(active
        .node
        .list_folder_backups()
        .into_iter()
        .map(|e| MobileFolderBackupEntry {
            file_name: e.filename,
            path: e.path,
            size_bytes: e.size_bytes,
            modified_unix: e.modified_unix,
        })
        .collect())
}

pub struct MobileGuardianSummary {
    pub endpoint_id: String,
    pub label: String,
    pub device_name: String,
    pub last_pushed_unix: Option<u64>,
    pub last_blob_bytes: Option<u64>,
    pub last_error: Option<String>,
}

pub struct MobileGuardedVaultSummary {
    pub owner_ed25519_hex: String,
    pub owner_label: String,
    pub size_bytes: u64,
    pub updated_unix: u64,
}

pub fn revoke_peer(endpoint_id: String) -> Result<u32, String> {
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.active_session().ok_or("coffre verrouillé")?;
    let rotated = active
        .node
        .revoke_peer(endpoint_id.trim())
        .map_err(|e| e.to_string())?;
    Ok(rotated as u32)
}

pub fn get_identity_card() -> Result<String, String> {
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.active_session().ok_or("coffre verrouillé")?;
    active.node.identity_card().map_err(|e| e.to_string())
}

pub fn export_auto_backup_bytes() -> Result<Vec<u8>, String> {
    with_store(|store, _| store.export_auto_backup().map_err(|e| e.to_string()))
}

pub fn export_cxf_json(account_id: String) -> Result<MobileCxfExport, String> {
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    if guard.active_account_id != account_id {
        return Err("Source account changed".into());
    }
    let session = guard.sessions.get(&account_id).ok_or("Source account locked")?;
    let store = session.node.store().lock().unwrap_or_else(|err| err.into_inner());
    if !device_ready(&store)? {
        return Err("DEVICE_PROOF_REQUIRED".into());
    }
    let exported = store
        .export_cxf_json(None, None)
        .map_err(|e| e.to_string())?;
    let _ = store.record_activity(
        "export",
        "Export FIDO CXF",
        &format!("{} élément(s) exporté(s).", exported.items_exported),
        None,
        None,
    );
    Ok(MobileCxfExport {
        json: exported.json,
        items_exported: exported.items_exported,
        passkeys_exported: exported.passkeys_exported,
    })
}

pub fn inspect_backup_bytes(bytes: Vec<u8>) -> Result<MobileBackupInfo, String> {
    let info = Store::inspect_backup(&bytes).map_err(|e| e.to_string())?;
    Ok(MobileBackupInfo {
        version: info.version,
        has_recovery_slot: info.has_recovery_slot,
        size_bytes: info.size_bytes as u64,
    })
}

pub fn restore_vault_from_backup_bytes(
    path: String,
    bytes: Vec<u8>,
    passphrase: String,
    recovery_code: String,
    new_master_password: String,
    device_name: String,
) -> Result<MobileStatus, String> {
    restore_mobile_backup_bytes(
        &path,
        &bytes,
        &passphrase,
        &recovery_code,
        &new_master_password,
        device_name,
    )
}

pub fn restore_vault_from_guardian_qr(
    path: String,
    restore_qr: String,
    passphrase: String,
    recovery_code: String,
    new_master_password: String,
    device_name: String,
) -> Result<MobileStatus, String> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let bytes = rt
        .block_on(vault_sync::fetch_backup_from_guardian(
            &restore_qr,
            SyncMode::Relay,
        ))
        .map_err(|e| e.to_string())?;
    restore_mobile_backup_bytes(
        &path,
        &bytes,
        &passphrase,
        &recovery_code,
        &new_master_password,
        device_name,
    )
}

fn restore_mobile_backup_bytes(
    path: &str,
    bytes: &[u8],
    passphrase: &str,
    recovery_code: &str,
    new_master_password: &str,
    device_name: String,
) -> Result<MobileStatus, String> {
    let _ = lock_vault();
    let db_path = PathBuf::from(path);
    if let Some(parent) = db_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let staging = db_path.with_extension(format!("restore-{stamp}.db"));
    let unlock_pw: String = if !recovery_code.trim().is_empty() {
        if let Err(err) = Store::restore_backup_with_recovery_code(
            &staging,
            recovery_code.trim(),
            new_master_password,
            bytes,
        ) {
            let _ = std::fs::remove_file(&staging);
            return Err(err.to_string());
        }
        new_master_password.to_string()
    } else {
        if passphrase.is_empty() {
            return Err("mot de passe ou code de récupération requis".into());
        }
        if let Err(err) = Store::restore_backup(&staging, passphrase, bytes) {
            let _ = std::fs::remove_file(&staging);
            return Err(err.to_string());
        }
        passphrase.to_string()
    };
    if db_path.exists() {
        let bak = db_path.with_extension(format!("pre-restore-{stamp}.db"));
        let _ = std::fs::rename(&db_path, &bak);
    }
    std::fs::rename(&staging, &db_path).map_err(|e| {
        let _ = std::fs::remove_file(&staging);
        e.to_string()
    })?;
    let store = Store::open(&db_path, &unlock_pw).map_err(|e| e.to_string())?;
    activate_session(store, db_path, device_name)
}

pub fn enroll_guardian(card_json: String, label: String) -> Result<MobileGuardianSummary, String> {
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.active_session().ok_or("coffre verrouillé")?;
    let summary = active
        .node
        .enroll_guardian(&card_json, &label)
        .map_err(|e| e.to_string())?;
    if let Ok(rt) = shared_runtime() {
        let _ = rt.block_on(active.node.push_to_guardians());
    }
    let updated = active
        .node
        .list_guardians()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|g| g.endpoint_id == summary.endpoint_id)
        .unwrap_or(summary);
    Ok(MobileGuardianSummary {
        endpoint_id: updated.endpoint_id,
        label: updated.label,
        device_name: updated.device_name,
        last_pushed_unix: updated.last_pushed_unix,
        last_blob_bytes: updated.last_blob_bytes,
        last_error: updated.last_error,
    })
}

pub fn list_guardians() -> Result<Vec<MobileGuardianSummary>, String> {
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.active_session().ok_or("coffre verrouillé")?;
    Ok(active
        .node
        .list_guardians()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|g| MobileGuardianSummary {
            endpoint_id: g.endpoint_id,
            label: g.label,
            device_name: g.device_name,
            last_pushed_unix: g.last_pushed_unix,
            last_blob_bytes: g.last_blob_bytes,
            last_error: g.last_error,
        })
        .collect())
}

pub fn push_to_guardians() -> Result<u32, String> {
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.active_session().ok_or("coffre verrouillé")?;
    let rt = shared_runtime()?;
    let results = rt
        .block_on(active.node.push_to_guardians())
        .map_err(|e| e.to_string())?;
    Ok(results.into_iter().filter(|r| r.ok).count() as u32)
}

pub fn revoke_guardian(endpoint_id: String) -> Result<(), String> {
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.active_session().ok_or("coffre verrouillé")?;
    let rt = shared_runtime()?;
    rt.block_on(active.node.revoke_guardian(endpoint_id.trim()))
        .map_err(|e| e.to_string())
}

pub fn list_guarded_vaults() -> Result<Vec<MobileGuardedVaultSummary>, String> {
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.active_session().ok_or("coffre verrouillé")?;
    Ok(active
        .node
        .list_guarded_vaults()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|v| MobileGuardedVaultSummary {
            owner_ed25519_hex: v.owner_ed25519_hex,
            owner_label: v.owner_label,
            size_bytes: v.size_bytes,
            updated_unix: v.updated_unix,
        })
        .collect())
}

pub fn create_guardian_restore_qr(owner_ed25519_hex: String) -> Result<String, String> {
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.active_session().ok_or("coffre verrouillé")?;
    active
        .node
        .create_guardian_restore_qr(owner_ed25519_hex.trim())
        .map_err(|e| e.to_string())
}

pub fn delete_guarded_vault(owner_ed25519_hex: String) -> Result<(), String> {
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.active_session().ok_or("coffre verrouillé")?;
    active
        .node
        .delete_guarded_vault(owner_ed25519_hex.trim())
        .map_err(|e| e.to_string())
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn load_mobile_tfa_overlay(root_dir: Option<&Path>) -> Option<HashMap<String, String>> {
    let path = root_dir?.join("tfa_directory_cache.json");
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

fn severity_to_str(sev: AlertSeverity) -> String {
    match sev {
        AlertSeverity::Critical => "critical".to_string(),
        AlertSeverity::Warning => "warning".to_string(),
        AlertSeverity::Notice => "notice".to_string(),
    }
}

fn alert_kind_to_str(kind: SecurityAlertKind) -> String {
    kind.as_str().to_string()
}

pub fn security_audit() -> Result<MobileSecurityAudit, String> {
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active_id = if !guard.active_account_id.is_empty()
        && guard.sessions.contains_key(&guard.active_account_id)
    {
        guard.active_account_id.clone()
    } else {
        PRIMARY_ACCOUNT_ID.to_string()
    };
    let active = guard.active_session().ok_or("coffre verrouillé")?;
    let store = active
        .node
        .store()
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let items = store.list_all_items().map_err(|e| e.to_string())?;
    let dismissed: HashSet<String> = store
        .list_dismissed_alerts()
        .unwrap_or_default()
        .into_iter()
        .collect();
    let has_recovery = store.has_recovery_code().ok().flatten().is_some();
    drop(store);

    let acc_name = guard
        .manifest
        .accounts
        .iter()
        .find(|a| a.id == active_id)
        .map(|a| a.name.clone())
        .unwrap_or_else(|| "Compte principal".to_string());
    let empty_breached = HashMap::new();
    let breached = guard
        .breached_counts
        .get(&active_id)
        .unwrap_or(&empty_breached);
    let hibp_last_checked_epoch = guard
        .hibp_last_checked
        .get(&active_id)
        .copied()
        .unwrap_or(0);
    let overlay_ref = guard.tfa_overlay.as_ref();
    let tfa_domain_count = overlay_ref
        .map(|m| m.len().max(bundled_domain_count()))
        .unwrap_or_else(bundled_domain_count) as u32;

    let mut report = audit_items(&items, breached, overlay_ref, &dismissed);

    if !has_recovery {
        let key = SecurityAlertKind::AccountNoRecoveryKit.alert_key(&active_id);
        if dismissed.contains(&key) {
            report.dismissed_count += 1;
        } else {
            report.alerts.push(SecurityAlert {
                key,
                kind: SecurityAlertKind::AccountNoRecoveryKit,
                severity: AlertSeverity::Notice,
                item_id: None,
                vault_id: None,
                account_id: Some(active_id.clone()),
                title: format!("Clé de secours absente ({acc_name})"),
                detail: "Générez une clé de secours imprimable pour retrouver votre coffre en cas d'oubli du mot de passe.".to_string(),
                action_url: None,
                count: None,
            });
        }
    }

    report.counts = compute_alert_counts(&report.alerts);
    report.score = compute_security_score(
        report.total_logins,
        report.breached_ids.len() as u32,
        report.weak_ids.len() as u32,
        report.reused_ids.len() as u32,
        report.two_fa_available_ids.len() as u32,
    );

    let item_severities = report
        .item_severities
        .into_iter()
        .map(|(k, v)| (k, severity_to_str(v)))
        .collect();
    let alerts = report
        .alerts
        .into_iter()
        .map(|a| MobileSecurityAlert {
            key: a.key,
            kind: alert_kind_to_str(a.kind),
            severity: severity_to_str(a.severity),
            item_id: a.item_id,
            title: a.title,
            subtitle: String::new(),
            detail: a.detail,
            action_url: a.action_url,
            breach_count: a.count,
        })
        .collect();

    Ok(MobileSecurityAudit {
        total_logins: report.total_logins,
        score: report.score,
        weak_ids: report.weak_ids,
        reused_ids: report.reused_ids,
        no_totp_ids: report.no_totp_ids,
        breached_count: report.counts.breached,
        two_fa_available_count: report.counts.two_fa_available,
        insecure_http_count: report.counts.insecure_http,
        account_alert_count: report.counts.account,
        critical_count: report.counts.critical,
        warning_count: report.counts.warning,
        notice_count: report.counts.notice,
        total_alerts: report.counts.total,
        dismissed_count: report.dismissed_count,
        alerts,
        item_severities,
        hibp_last_checked_epoch,
        tfa_domain_count,
    })
}

pub fn dismiss_security_alert(alert_key: String) -> Result<(), String> {
    with_store(|store, _| {
        store
            .dismiss_alert(alert_key.trim())
            .map_err(|e| e.to_string())
    })
}

pub fn restore_all_security_alerts() -> Result<u64, String> {
    with_store(|store, _| {
        let count = store
            .list_dismissed_alerts()
            .map(|list| list.len() as u64)
            .unwrap_or(0);
        store.restore_all_alerts().map_err(|e| e.to_string())?;
        Ok(count)
    })
}

fn apply_activity_days(node: &Node, guard: &MultiSessionState) -> Result<(), String> {
    let days = guard.manifest.activity_days.unwrap_or(14);
    node.store().lock().unwrap_or_else(|e|e.into_inner())
        .set_activity_retention(days).map_err(|e|e.to_string())
}

pub fn activity_retention_days() -> u8 {
    state_lock().lock().unwrap_or_else(|e|e.into_inner()).manifest.activity_days.unwrap_or(14)
}

pub fn set_activity_retention_days(days: u8) -> Result<(), String> {
    if !matches!(days, 0 | 7 | 14) { return Err("Invalid activity retention".into()) }
    let mut guard = state_lock().lock().unwrap_or_else(|e|e.into_inner());
    if guard.sessions.is_empty() { return Err("coffre verrouillé".into()) }
    let path = guard.root_dir.as_ref().ok_or("compte introuvable")?.join("accounts.json");
    let mut manifest = guard.manifest.clone();
    manifest.activity_days = Some(days);
    let bytes = serde_json::to_vec_pretty(&manifest).map_err(|e|e.to_string())?;
    std::fs::write(path.with_extension("json.tmp"),bytes).map_err(|e|e.to_string())?;
    std::fs::rename(path.with_extension("json.tmp"),&path).map_err(|e|e.to_string())?;
    guard.manifest = manifest;
    for session in guard.sessions.values() {
        apply_activity_days(&session.node, &guard)?;
    }
    Ok(())
}

pub fn list_activity_log(limit: u32) -> Result<Vec<MobileActivityEvent>, String> {
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    if guard.sessions.is_empty() { return Err("coffre verrouillé".into()) }
    let mut rows = Vec::new();
    for (account_id, session) in &guard.sessions {
        let name = guard.manifest.accounts.iter().find(|meta| &meta.id == account_id)
            .map(|meta| meta.name.clone()).ok_or("compte introuvable")?;
        let store = session.node.store().lock().unwrap_or_else(|err| err.into_inner());
        let vaults: HashMap<_,_> = store.list_vaults().map_err(|e| e.to_string())?.into_iter()
            .map(|v| (v.id.to_string(),v.name)).collect();
        for e in store.list_activity(limit as usize).map_err(|e| e.to_string())? {
            let vault_name = match &e.vault_id {
                Some(id) => match vaults.get(id) {
                    Some(value) => value.clone(),
                    None => continue,
                },
                None => String::new(),
            };
            rows.push(MobileActivityEvent {
                account_id: account_id.clone(), account_name: name.clone(),
                vault_name, vault_id: e.vault_id,
                id: e.id.to_string(), ts_ms: e.created_at, kind: e.kind,
                title: e.title, detail: e.detail, item_id: e.item_id,
            });
        }
    }
    rows.sort_by_key(|event| std::cmp::Reverse(event.ts_ms));
    rows.truncate(limit as usize);
    Ok(rows)
}

pub fn clear_activity_log(account_id: String) -> Result<(), String> {
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    let session = guard.sessions.get(&account_id).ok_or("coffre verrouillé")?;
    let store = session.node.store().lock().unwrap_or_else(|err| err.into_inner());
    store.clear_activity().map_err(|e| e.to_string())
}

pub fn check_breached_passwords() -> Result<MobileHibpCheckResult, String> {
    let (active_id, items) = {
        let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
        let active_id = if !guard.active_account_id.is_empty()
            && guard.sessions.contains_key(&guard.active_account_id)
        {
            guard.active_account_id.clone()
        } else {
            PRIMARY_ACCOUNT_ID.to_string()
        };
        let active = guard.active_session().ok_or("coffre verrouillé")?;
        let store = active
            .node
            .store()
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        let items = store.list_all_items().map_err(|e| e.to_string())?;
        (active_id, items)
    };

    let mut targets: Vec<(Uuid, String, String)> = Vec::new();
    let mut unique_prefixes: HashSet<String> = HashSet::new();
    for item in &items {
        if item.archived || item.deleted {
            continue;
        }
        let pw = item.password.as_str();
        if pw.is_empty() {
            continue;
        }
        let (prefix, suffix) = hibp_prefix_and_suffix(pw);
        unique_prefixes.insert(prefix.clone());
        targets.push((item.id, prefix, suffix));
    }

    let checked = targets.len() as u32;
    let rt = shared_runtime()?;
    let prefix_bodies: HashMap<String, String> = rt.block_on(async move {
        if unique_prefixes.is_empty() {
            return Ok::<_, String>(HashMap::new());
        }
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(12))
            .user_agent(MOBILE_USER_AGENT)
            .build()
            .map_err(|e| format!("client HTTP indisponible : {e}"))?;

        let semaphore = std::sync::Arc::new(tokio::sync::Semaphore::new(6));
        let mut handles = Vec::with_capacity(unique_prefixes.len());
        for prefix in unique_prefixes {
            let client = client.clone();
            let sem = semaphore.clone();
            handles.push(tokio::spawn(async move {
                let _permit = sem
                    .acquire_owned()
                    .await
                    .map_err(|e| format!("erreur interne : {e}"))?;
                let url = format!("{HIBP_RANGE_URL}{prefix}");
                let resp = client
                    .get(&url)
                    .header("Add-Padding", "true")
                    .send()
                    .await
                    .map_err(|e| format!("impossible de joindre Have I Been Pwned : {e}"))?;
                if !resp.status().is_success() {
                    return Err(format!("Have I Been Pwned a répondu {}", resp.status()));
                }
                let body = resp
                    .text()
                    .await
                    .map_err(|e| format!("lecture réponse HIBP impossible : {e}"))?;
                Ok::<_, String>((prefix, body))
            }));
        }

        let mut map = HashMap::new();
        for handle in handles {
            let (prefix, body) = handle
                .await
                .map_err(|e| format!("tâche interrompue : {e}"))??;
            map.insert(prefix, body);
        }
        Ok(map)
    })?;

    let mut breached_map: HashMap<Uuid, u64> = HashMap::new();
    for (item_id, prefix, suffix) in targets {
        if let Some(body) = prefix_bodies.get(&prefix)
            && let Some(count) = parse_hibp_range_response(body, &suffix)
        {
            breached_map.insert(item_id, count);
        }
    }

    let breached = breached_map.len() as u32;
    let checked_at = now_secs();
    {
        let mut guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
        guard.breached_counts.insert(active_id.clone(), breached_map);
        guard.hibp_last_checked.insert(active_id, checked_at);
        if let Some(active) = guard.active_session() {
            let store = active
                .node
                .store()
                .lock()
                .unwrap_or_else(|err| err.into_inner());
            let _ = store.record_activity(
                "hibp_check",
                "Vérification des fuites (HIBP)",
                &format!(
                    "{checked} mot(s) de passe vérifié(s), {breached} fuite(s) détectée(s)."
                ),
                None,
                None,
            );
        }
    }

    Ok(MobileHibpCheckResult {
        checked,
        breached,
        checked_at,
    })
}

pub fn refresh_tfa_directory() -> Result<u32, String> {
    let rt = shared_runtime()?;
    let entries = rt.block_on(async {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .user_agent(MOBILE_USER_AGENT)
            .build()
            .map_err(|e| format!("client HTTP indisponible : {e}"))?;
        let resp = client
            .get(TFA_DIRECTORY_V4_TOTP_URL)
            .send()
            .await
            .map_err(|e| format!("impossible de joindre 2fa.directory : {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("2fa.directory a répondu {}", resp.status()));
        }
        let body = resp
            .text()
            .await
            .map_err(|e| format!("lecture réponse impossible : {e}"))?;
        parse_tfa_directory_v4_totp_json(&body)
            .map_err(|e| format!("format 2FA Directory invalide : {e}"))
    })?;

    let count = entries.len().max(bundled_domain_count()) as u32;
    let mut guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    if let Some(root) = &guard.root_dir
        && let Ok(json) = serde_json::to_string(&entries)
    {
        let _ = std::fs::write(root.join("tfa_directory_cache.json"), json);
    }
    guard.tfa_overlay = Some(entries);
    if let Some(active) = guard.active_session() {
        let store = active
            .node
            .store()
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        let _ = store.record_activity(
            "tfa_refresh",
            "Annuaire 2FA actualisé",
            &format!("{count} services compatibles 2FA disponibles hors ligne."),
            None,
            None,
        );
    }
    Ok(count)
}

// A bank access code is for manual entry, including accounts that also
// have an authenticator. Never copy it into the system AutoFill cache.
fn autofill_password(kind: ItemKind, password: &str) -> &str {
    if kind == ItemKind::Bank { "" } else { password }
}

pub fn list_autofill_entries() -> Result<Vec<MobileAutofillEntry>, String> {
    with_verified_autofill_stores(|stores| {
        let mut out = Vec::new();
        for store in stores {
            let items = store.list_all_items().map_err(|e| e.to_string())?;
            for item in items {
                if item.archived || item.deleted {
                    continue;
                }
                let password = autofill_password(item.kind, item.password.as_str());
                if password.is_empty() && item.totp_uri.is_none() {
                    continue;
                }
                let non_blocked_urls: Vec<&String> = item
                    .urls
                    .iter()
                    .filter(|u| item.autofill_rule_for_url(u) != "never")
                    .collect();
                let mut domains: Vec<String> = Vec::new();
                for url in &non_blocked_urls {
                    if let Some(domain) = normalize_domain(url)
                        && !domains.contains(&domain)
                    {
                        domains.push(domain);
                    }
                }
                if item.urls.is_empty() {
                    if item.autofill_rule_for_url("") == "never" {
                        continue;
                    }
                    out.push(MobileAutofillEntry {
                        id: item.id.to_string(),
                        title: item.title.clone(),
                        domain: String::new(),
                        username: item.username.clone(),
                        password: password.to_owned(),
                        totp_uri: item.totp_uri.as_ref().map(|t| t.as_str().to_string()),
                    });
                } else if domains.is_empty() {
                    if non_blocked_urls.is_empty() {
                        continue;
                    }
                    out.push(MobileAutofillEntry {
                        id: item.id.to_string(),
                        title: item.title.clone(),
                        domain: String::new(),
                        username: item.username.clone(),
                        password: password.to_owned(),
                        totp_uri: item.totp_uri.as_ref().map(|t| t.as_str().to_string()),
                    });
                } else {
                    for domain in domains {
                        out.push(MobileAutofillEntry {
                            id: item.id.to_string(),
                            title: item.title.clone(),
                            domain,
                            username: item.username.clone(),
                            password: password.to_owned(),
                            totp_uri: item.totp_uri.as_ref().map(|t| t.as_str().to_string()),
                        });
                    }
                }
            }
        }
        Ok(out)
    })
}

pub fn list_autofill_passkeys() -> Result<Vec<MobileAutofillPasskey>, String> {
    with_verified_autofill_stores(|stores| {
        let mut out = Vec::new();
        for store in stores {
            let items = store.list_all_items().map_err(|e| e.to_string())?;
            for item in items {
                if item.archived || item.deleted || item.passkeys.is_empty() {
                    continue;
                }
                for pk in &item.passkeys {
                    if pk.credential_id.is_empty()
                        || pk.rp_id.is_empty()
                        || pk.private_key_pkcs8_b64.trim().is_empty()
                    {
                        continue;
                    }
                    out.push(MobileAutofillPasskey {
                        item_id: item.id.to_string(),
                        title: item.title.clone(),
                        credential_id: pk.credential_id.clone(),
                        rp_id: pk.rp_id.clone(),
                        rp_name: pk.rp_name.clone(),
                        user_name: pk.user_name.clone(),
                        user_display_name: pk.user_display_name.clone(),
                        user_handle_b64: pk.user_handle_b64.clone(),
                        private_key_pkcs8_b64: pk.private_key_pkcs8_b64.as_str().to_string(),
                        sign_count: pk.sign_count,
                    });
                }
            }
        }
        Ok(out)
    })
}

#[derive(Debug, Clone)]
pub struct MobileAutofillProfile {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub subtitle: String,
    pub brand: String,
    pub last4: String,
    pub custom_fields: Vec<MobileCustomField>,
}

pub fn list_autofill_profiles() -> Result<Vec<MobileAutofillProfile>, String> {
    with_verified_autofill_stores(|stores| {
        let mut out = Vec::new();
        for store in stores {
            let items = store.list_all_items().map_err(|e| e.to_string())?;
            for item in items {
                if item.archived || item.deleted {
                    continue;
                }
                if !matches!(item.kind, ItemKind::Identity | ItemKind::Card) {
                    continue;
                }
                let fields: Vec<MobileCustomField> = item
                    .custom_fields
                    .iter()
                    .map(|f| MobileCustomField {
                        name: f.name.clone(),
                        value: f.value.as_str().to_string(),
                        kind: f.kind.clone(),
                        section: f.section.clone(),
                    })
                    .collect();
                let (subtitle, brand, last4) = if item.kind == ItemKind::Card {
                    let raw_num = vault_core::card_number(&item).unwrap_or("");
                    let digits: String = raw_num.chars().filter(char::is_ascii_digit).collect();
                    let l4 = if digits.len() >= 4 {
                        digits[digits.len() - 4..].to_string()
                    } else {
                        String::new()
                    };
                    let b = find_mobile_field(&item, &["type", "brand", "réseau", "network"], &[])
                        .map(str::to_string)
                        .unwrap_or_else(|| {
                            vault_core::card_network(raw_num)
                                .map_or("Carte", vault_core::CardNetwork::label)
                                .to_string()
                        });
                    let sub = if l4.is_empty() {
                        b.clone()
                    } else {
                        format!("{b} •••• {l4}")
                    };
                    (sub, b, l4)
                } else {
                    let first =
                        find_mobile_field(&item, &["prénom", "prenom", "first name", "given"], &[]);
                    let last = find_mobile_field(
                        &item,
                        &["nom", "nom de famille", "last name", "family", "surname"],
                        &["prénom", "prenom", "first", "utilisateur", "user"],
                    );
                    let email = find_mobile_field(&item, &["e-mail", "email", "courriel", "mail"], &[]);
                    let name = match (first, last) {
                        (Some(f), Some(l)) if f != l => format!("{f} {l}"),
                        (Some(f), _) => f.to_string(),
                        (_, Some(l)) => l.to_string(),
                        (None, None) => String::new(),
                    };
                    let sub = match (name.is_empty(), email) {
                        (false, Some(m)) => format!("{name} · {m}"),
                        (true, Some(m)) => m.to_string(),
                        (false, None) => name,
                        (true, None) => "Identité".to_string(),
                    };
                    (sub, String::new(), String::new())
                };

                out.push(MobileAutofillProfile {
                    id: item.id.to_string(),
                    kind: item.kind.as_str().to_string(),
                    title: item.title,
                    subtitle,
                    brand,
                    last4,
                    custom_fields: fields,
                });
            }
        }
        Ok(out)
    })
}

fn find_mobile_field<'a>(item: &'a Item, patterns: &[&str], exclude: &[&str]) -> Option<&'a str> {
    let matches_name = |name: &str, exact: bool| -> bool {
        if exclude.iter().any(|ex| name.contains(ex)) {
            return false;
        }
        if exact {
            patterns.contains(&name)
        } else {
            patterns.iter().any(|p| name.contains(p))
        }
    };
    item.custom_fields
        .iter()
        .find(|f| matches_name(&f.name.trim().to_lowercase(), true))
        .or_else(|| {
            item.custom_fields
                .iter()
                .find(|f| matches_name(&f.name.trim().to_lowercase(), false))
        })
        .map(|f| f.value.as_str().trim())
        .filter(|v| !v.is_empty())
}

fn normalize_domain(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let no_scheme = trimmed
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(trimmed);
    let host_port = no_scheme.split(['/', '?', '#']).next().unwrap_or("");
    let host = host_port
        .split('@')
        .next_back()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host).to_string();
    if host.is_empty() || !host.contains('.') {
        return None;
    }
    Some(host)
}

/// Vaults their managers closed to phones stay locked in this app.
fn opened_as_mobile(mut store: Store) -> Store {
    store.set_app(vault_core::AppKind::Mobile);
    store
}

fn with_store<T>(run: impl FnOnce(&Store, &Path) -> Result<T, String>) -> Result<T, String> {
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.active_session().ok_or("coffre verrouillé")?;
    let store = active
        .node
        .store()
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    run(&store, &active.path)
}

fn with_verified_autofill_stores<T>(
    run: impl FnOnce(&[std::sync::MutexGuard<'_, Store>]) -> Result<T, String>,
) -> Result<T, String> {
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    if guard.sessions.is_empty() {
        return Err("coffre verrouillé".into());
    }
    let mut locked = Vec::with_capacity(guard.sessions.len());
    for sess in guard.sessions.values() {
        let store = sess.node.store().lock().unwrap_or_else(|err| err.into_inner());
        if device_ready(&store)? {
            locked.push(store);
        }
    }
    run(&locked)
}

fn with_store_mut<T>(run: impl FnOnce(&mut Store) -> Result<T, String>) -> Result<T, String> {
    let guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.active_session().ok_or("coffre verrouillé")?;
    let mut store = active
        .node
        .store()
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let outcome = run(&mut store);
    drop(store);
    if outcome.is_ok() {
        active.node.notify_local_change();
    }
    outcome
}

fn parse_uuid(raw: &str) -> Result<Uuid, String> {
    Uuid::parse_str(raw.trim()).map_err(|_| "identifiant invalide".to_string())
}

fn to_summary(item: &Item) -> MobileItemSummary {
    let line = vault_core::list_line(item);
    MobileItemSummary {
        id: item.id.to_string(),
        vault_id: item.vault_id.to_string(),
        kind: item.kind.as_str().to_string(),
        title: item.title.clone(),
        username: item.username.clone(),
        urls: item.urls.clone(),
        tags: item.tags.clone(),
        favorite: item.favorite,
        archived: item.archived,
        deleted: item.deleted,
        has_password: !item.password.is_empty(),
        has_totp: item.totp_uri.is_some(),
        has_passkey: !item.passkeys.is_empty(),
        updated_ms: item.updated.ts,
        subtitle: line.subtitle,
        card_network: line.card_network.map(|network| network.as_str().to_string()).unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bank_codes_stay_out_of_autofill() {
        assert!(autofill_password(ItemKind::Bank, "001234").is_empty());
        assert_eq!(autofill_password(ItemKind::Login, "001234"), "001234");
    }

    #[test]
    fn otp_window_survives_retries_and_preserves_the_longer_limit() {
        let start = std::time::Instant::now();
        let mut attempts = vec![(start, true), (start, true), (start, false)];
        assert!(check_attempt_window(&mut attempts, start).is_ok());
        attempts.push((start, true));
        assert_eq!(
            check_attempt_window(&mut attempts, start + Duration::from_secs(89)),
            Err("OTP_RATE_LIMIT".into()),
        );
        assert!(check_attempt_window(&mut attempts, start + Duration::from_secs(90)).is_ok());
        attempts.push((start + Duration::from_secs(90), true));
        assert!(check_attempt_window(&mut attempts, start + Duration::from_secs(91)).is_err());
        assert!(check_attempt_window(&mut attempts, start + TWO_FACTOR_WINDOW).is_ok());
        assert_eq!(attempts.len(), 1);
    }

    #[test]
    fn mobile_ffi_generates_password_and_unlocks_vault() {
        let pw = generate_password(24, true, true).unwrap();
        assert_eq!(pw.len(), 24);

        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("mobile.db");
        let path_str = db.display().to_string();
        assert!(!vault_exists(path_str.clone()));
        set_device_id("test-iphone-identifier".into()).unwrap();

        let status = unlock_or_create(
            path_str.clone(),
            "mot-de-passe-mobile-fort".into(),
            "Test iPhone".into(),
            true,
            None,
        )
        .unwrap();
        assert!(status.unlocked);
        assert!(vault_exists(path_str));
        assert_eq!(list_vaults().unwrap().len(), 1);

        let vaults = list_vaults().unwrap();
        assert_eq!(vaults[0].icon_slug, "shield");
        assert!(vaults[0].can_manage);
        set_vault_icon(vaults[0].id.clone(), "rocket".into()).unwrap();
        assert!(set_vault_icon(vaults[0].id.clone(), "../invalid".into()).is_err());
        assert_eq!(list_vaults().unwrap()[0].icon_slug, "rocket");
        let item_id = save_item(
            vaults[0].id.clone(),
            MobileItemDraft {
                id: None,
                kind: "login".into(),
                title: "MonApp".into(),
                urls: vec!["https://monapp.test".into()],
                username: "alice@example.com".into(),
                password: "secret-mobile-password".into(),
                totp_uri: None,
                notes: "Note test".into(),
                custom_fields: vec![],
                tags: vec!["Mobile".into()],
                favorite: true,
            },
        )
        .unwrap();

        let detail = get_item(item_id).unwrap();
        assert_eq!(detail.title, "MonApp");
        assert_eq!(detail.password, "secret-mobile-password");
        assert!(detail.favorite);
        assert_eq!(activity_retention_days(),14);
        set_activity_retention_days(7).unwrap();
        assert_eq!(activity_retention_days(),7);
        assert!(set_activity_retention_days(60).is_err());
        let account = detail.source_account_id.clone();
        let usage = record_field_usage(account.clone(), detail.id.clone(), detail.vault_id.clone(), true).unwrap();
        assert!(usage.contains("field_copy"));
        assert!(!usage.contains(&detail.password));
        assert!(record_field_usage(account.clone(), detail.id.clone(), "other".into(), false).is_err());
        assert!(clear_activity_log("other".into()).is_err());
        assert!(list_activity_log(100).unwrap().iter().any(|row| row.kind == "field_copy" && row.account_id == account));

        let before_lock = state_lock().lock().unwrap().lock_generation;
        lock_vault().unwrap();
        assert_ne!(before_lock, state_lock().lock().unwrap().lock_generation);
        assert!(!is_unlocked());

        // Link a blank mobile vault to an existing Mac node via QR payload.
        let mac_dir = tempfile::tempdir().unwrap();
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let mut mac_store =
            Store::create(&mac_dir.path().join("mac.db"), "mac-pass-strong", &KdfParams::default())
                .unwrap();
        let personal = mac_store.ensure_personal_vault().unwrap();
        mac_store
            .put_item(
                personal,
                ItemDraft {
                    id: None,
                    kind: ItemKind::Login,
                    title: "Compte Mac".into(),
                    urls: vec!["https://mac.test".into()],
                    username: "user@mac.test".into(),
                    password: Zeroizing::new("secret-from-mac".into()),
                    totp_uri: None,
                    notes: Zeroizing::new(String::new()),
                    custom_fields: vec![],
                    tags: vec![],
                    favorite: true,
                    attachments: Vec::new(),
                    passkeys: Vec::new(),
                },
            )
            .unwrap();
        let secret = vault_core::generate_totp_secret().unwrap();
        let code = vault_core::totp_now(&secret).unwrap().code.to_string();
        mac_store.enable_account_totp("mac-pass-strong", &secret, &code).unwrap();
        let mut mac_opts = NodeOptions::new("MacBook Test", mac_dir.path().join("peers.db"));
        mac_opts.auto_sync = false;
        let mac_node = rt.block_on(Node::bind(mac_store, mac_opts)).unwrap();
        let qr = mac_node.pairing_payload().unwrap();

        let preview = preview_pairing_qr(qr.clone()).unwrap();
        assert_eq!(preview.device_name, "MacBook Test");

        let linked_dir = tempfile::tempdir().unwrap();
        let linked_db = linked_dir.path().join("linked.db");
        let linked_status = link_device_from_qr(
            linked_db.display().to_string(),
            "mot-de-passe-iphone".into(),
            "iPhone Test".into(),
            qr,
        )
        .unwrap();
        assert!(linked_status.unlocked);
        assert_eq!(linked_status.vault_count, 1);
        assert_eq!(linked_status.item_count, 1);

        let items = list_items(None, "all".into()).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Compte Mac");

        let audit = security_audit().unwrap();
        assert_eq!(audit.total_logins, 1);
        assert_eq!(audit.no_totp_ids.len(), 1);

        assert!(list_autofill_entries().unwrap().is_empty());
        let request = rt.block_on(vault_sync::LinkListener::bind("Test Mac".into())).unwrap();
        let (request_qr, display) = request.display().unwrap();
        let comparison = preview_device_link(request_qr.clone()).unwrap();
        assert!(comparison.request);
        assert_eq!(comparison.code, display);
        assert_eq!(authorize_computer(request_qr.clone(), String::new(), None, "another".into()).unwrap_err(), "SESSION_CHANGED");
        assert_eq!(authorize_computer(request_qr.clone(), String::new(), None, PRIMARY_ACCOUNT_ID.into()).unwrap_err(), "DEVICE_PROOF_REQUIRED");
        confirm_synced_totp(code, None, None).unwrap();
        assert!(authorize_computer(request_qr, String::new(), None, PRIMARY_ACCOUNT_ID.into()).is_err());
        drop(request);
        let root = linked_dir.path().join("phone-backups");
        let primary = PRIMARY_ACCOUNT_ID.to_owned();
        assert!(configure_account_backup("switched".into(), root.display().to_string(), true).is_err());
        assert!(!root.exists());
        configure_account_backup(primary.clone(), root.display().to_string(), true).unwrap();
        assert!(!list_folder_backups().unwrap().is_empty());
        let broken = linked_dir.path().join("not-writable");
        std::fs::create_dir_all(&broken).unwrap();
        std::fs::write(broken.join("backups"), b"fixture").unwrap();
        assert!(configure_account_backup(primary.clone(), broken.display().to_string(), true).is_err());
        assert_eq!(get_sync_folder(), root.display().to_string());
        assert!(get_auto_backup_enabled());
        configure_account_backup(primary, String::new(), false).unwrap();
        assert!(get_sync_folder().is_empty());
        assert!(!get_auto_backup_enabled());
        let autofill = list_autofill_entries().unwrap();
        assert_eq!(autofill.len(), 1);
        assert_eq!(autofill[0].domain, "mac.test");

        // Create and switch to a secondary account; verify isolation and multi-account autofill
        let secondary = create_secondary_account(
            "Équipe Pro".into(),
            "equipe@example.com".into(),
            "emerald".into(),
            "second-pass-1234".into(),
            "iPhone Test".into(),
        )
        .unwrap();
        assert!(secondary.unlocked);
        assert!(secondary.active);

        let accounts = list_accounts().unwrap();
        assert_eq!(accounts.len(), 2);
        assert_eq!(list_items(None, "all".into()).unwrap().len(), 0);

        let sec_vault = list_vaults().unwrap()[0].id.clone();
        save_item(
            sec_vault,
            MobileItemDraft {
                id: None,
                kind: "login".into(),
                title: "Outil Pro".into(),
                urls: vec!["https://pro.example".into()],
                username: "pro@example.com".into(),
                password: "ProPassword123!".into(),
                totp_uri: None,
                notes: String::new(),
                tags: vec![],
                favorite: false,
                custom_fields: vec![],
            },
        )
        .unwrap();
        assert_eq!(list_items(None, "all".into()).unwrap().len(), 1);
        assert_eq!(export_cxf_json(PRIMARY_ACCOUNT_ID.into()).err().as_deref(), Some("Source account changed"));
        assert_eq!(export_cxf_json(secondary.id.clone()).err().as_deref(), Some("DEVICE_PROOF_REQUIRED"));
        // An open secondary without device verification must not reach AutoFill.
        let verified = list_autofill_entries().unwrap();
        assert_eq!(verified.len(), 1);
        assert_eq!(verified[0].domain, "mac.test");
        let setup = begin_account_totp().unwrap();
        let code = vault_core::totp_now(&setup.secret).unwrap().code.to_string();
        enable_account_totp("second-pass-1234".into(), setup.secret, code).unwrap();
        assert_eq!(export_cxf_json(secondary.id.clone()).unwrap().items_exported, 1);
        // AutoFill aggregates both verified accounts.
        assert_eq!(list_autofill_entries().unwrap().len(), 2);

        // Switch back to primary account
        set_active_account(PRIMARY_ACCOUNT_ID.into()).unwrap();
        {
            let mut guard = state_lock().lock().unwrap_or_else(|err| err.into_inner());
            guard.active_account_id = "closed".into();
        }
        assert_eq!(export_cxf_json("closed".into()).err().as_deref(), Some("Source account locked"));
        set_active_account(PRIMARY_ACCOUNT_ID.into()).unwrap();
        let primary_items = list_items(None, "all".into()).unwrap();
        assert_eq!(primary_items.len(), 1);
        assert_eq!(primary_items[0].title, "Compte Mac");

        lock_vault().unwrap();

        // Face ID releases the local password, never a substitute for device trust.
        let reopen = || unlock_or_create(
            linked_db.display().to_string(),
            "mot-de-passe-iphone".into(),
            "iPhone Test".into(),
            false,
            None,
        );
        set_device_id("another-iphone-identifier".into()).unwrap();
        assert_eq!(reopen().err().as_deref(), Some(NEW_DEVICE_NEEDS_TOTP));
        assert!(current_status().is_err());
        set_device_id("test-iphone-identifier".into()).unwrap();
        assert!(reopen().unwrap().unlocked);
        assert!(account_totp_ready().unwrap());
        assert_eq!(list_autofill_entries().unwrap().len(), 1);
        lock_vault().unwrap();
        rt.block_on(mac_node.shutdown());
    }

    #[test]
    fn normalize_domain_strips_scheme_query_fragment_and_www() {
        assert_eq!(
            normalize_domain("https://www.facebook.com?locale=fr_FR"),
            Some("facebook.com".into())
        );
        assert_eq!(
            normalize_domain("https://m.facebook.com/login#top"),
            Some("m.facebook.com".into())
        );
        assert_eq!(
            normalize_domain("https://business.facebook.com:443/latest"),
            Some("business.facebook.com".into())
        );
        assert_eq!(normalize_domain("fb://login"), None);
    }
}
