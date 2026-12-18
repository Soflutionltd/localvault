mod account_type;
pub use account_type::AccountType;

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use vault_native_host::localvault_dir;

#[cfg(target_os = "macos")]
const LEGACY_LAUNCH_AGENT_LABEL: &str = "com.localvault.desktop";

fn set_private_mode(path: &Path, mode: u32) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(path)
            .map_err(|err| err.to_string())?
            .permissions();
        perms.set_mode(mode);
        fs::set_permissions(path, perms).map_err(|err| err.to_string())
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
        Ok(())
    }
}
pub const PRIMARY_ACCOUNT_ID: &str = "primary";
const MAX_PRE_UPDATE_SNAPSHOTS: usize = 5;

pub fn primary_db_path() -> PathBuf {
    localvault_dir().join("vault.db")
}

pub fn is_temp_path(path: &str) -> bool {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return false;
    }
    let temp = std::env::temp_dir().display().to_string();
    let temp_no_slash = temp.trim_end_matches('/');
    trimmed.starts_with("/var/folders/")
        || trimmed.starts_with("/private/var/folders/")
        || trimmed.starts_with("/tmp/")
        || trimmed.starts_with("/private/tmp/")
        || (!temp_no_slash.is_empty() && trimmed.starts_with(temp_no_slash))
}

pub fn account_dir(account_id: &str) -> PathBuf {
    if account_id == PRIMARY_ACCOUNT_ID || account_id.is_empty() {
        localvault_dir()
    } else {
        localvault_dir().join("accounts").join(account_id)
    }
}

pub fn account_peers_path(account_id: &str) -> PathBuf {
    account_dir(account_id).join("peers.db")
}

fn default_true() -> bool {
    true
}

fn default_view() -> String {
    "all".into()
}

fn default_sidebar_categories() -> Vec<String> {
    vec!["card".to_string()]
}

fn default_theme() -> String {
    "system".into()
}

fn default_density() -> String {
    "comfortable".into()
}

fn default_ui_zoom() -> u16 {
    100
}

fn default_clipboard_clear_seconds() -> u64 {
    90
}

fn default_unlock_with_device() -> String {
    "always".into()
}

fn default_menu_bar_click_action() -> String {
    "menu".into()
}

fn default_save_vault() -> String {
    "suggest".into()
}

pub fn is_default_profile_name(name: &str) -> bool {
    let trimmed = name.trim();
    trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("LocalVault")
        || trimmed.eq_ignore_ascii_case("Compte personnel")
}

fn detect_system_full_name() -> Option<String> {
    if cfg!(test) {
        return None;
    }
    static CACHED: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    CACHED
        .get_or_init(|| {
            #[cfg(unix)]
            {
                let output = std::process::Command::new("id").arg("-F").output().ok()?;
                if !output.status.success() {
                    return None;
                }
                let full = String::from_utf8(output.stdout).ok()?.trim().to_string();
                if full.is_empty()
                    || full.eq_ignore_ascii_case("root")
                    || full.eq_ignore_ascii_case("LocalVault")
                {
                    return None;
                }
                Some(full)
            }
            #[cfg(not(unix))]
            {
                None
            }
        })
        .clone()
}

fn default_profile_name() -> String {
    detect_system_full_name().unwrap_or_else(|| "Compte personnel".into())
}

fn default_profile_color() -> String {
    "blue".into()
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AccountRecord {
    pub id: String,
    pub name: String,
    pub email: String,
    pub color: String,
    pub db_path: String,
    #[serde(default)]
    pub sync_folder_path: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VaultCollection {
    pub id: String,
    pub name: String,
    pub vault_ids: Vec<String>,
    pub include_new_vaults: bool,
}

/// A vault AI agents may read while LocalVault is locked; its keys wait in the system keychain.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentOpenVault {
    pub account_id: String,
    pub vault_id: String,
    pub vault_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /* Profile, Accounts & Collections */
    #[serde(default = "default_profile_name")]
    pub profile_name: String,
    pub profile_email: String,
    #[serde(default = "default_profile_color")]
    pub profile_color: String,
    pub accounts: Vec<AccountRecord>,
    /// Offline references only. Never enumerate these as active accounts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disconnected_accounts: Vec<AccountRecord>,
    pub active_account_id: String,
    pub collections: Vec<VaultCollection>,
    pub active_collection_id: String,

    /* General */
    #[serde(default = "default_true")]
    pub keep_in_menu_bar: bool,
    #[serde(default = "default_menu_bar_click_action")]
    pub menu_bar_click_action: String,
    #[serde(default = "default_true")]
    pub launch_at_login: bool,
    /// Set once "open at login" was switched on by default for an install that predates it.
    pub launch_at_login_default_applied: bool,
    #[serde(default = "default_true")]
    pub auto_update: bool,
    #[serde(default = "default_true")]
    pub markdown_notes: bool,
    #[serde(default)]
    pub prefill_username_opt_in: bool,
    #[serde(default = "default_true")]
    pub warn_unfillable_login: bool,
    #[serde(default = "default_save_vault")]
    pub default_save_vault: String,
    #[serde(default = "default_view")]
    pub default_view: String,
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default = "default_sidebar_categories")]
    pub sidebar_categories: Vec<String>,
    /// Local display preference only. Never changes the default vault for new items.
    #[serde(default)]
    pub sidebar_vault_order: Vec<uuid::Uuid>,
    #[serde(default = "default_theme")]
    pub language: String,
    #[serde(default = "default_density")]
    pub density: String,
    #[serde(default = "default_ui_zoom")]
    pub ui_zoom: u16,

    /* Security: Unlock */
    #[serde(default = "default_true")]
    pub unlock_with_touch_id: bool,
    #[serde(default = "default_true")]
    pub unlock_with_mac_password: bool,
    #[serde(default = "default_unlock_with_device")]
    pub unlock_with_device: String,
    pub require_master_password_days: u32,
    pub last_master_unlock_epoch: u64,

    /* Security: Auto-lock */
    #[serde(default = "default_true")]
    pub lock_on_sleep_or_screen_lock: bool,
    pub auto_lock_minutes: u64,

    /* Security: Clipboard */
    #[serde(default = "default_true")]
    pub clipboard_clear_enabled: bool,
    #[serde(default = "default_clipboard_clear_seconds")]
    pub clipboard_clear_seconds: u64,
    pub use_universal_clipboard: bool,

    /* Security: Concealed fields */
    pub keep_awake_large_type: bool,
    pub always_reveal_passwords: bool,
    pub hold_option_to_reveal: bool,
    #[serde(default = "default_true")]
    pub always_show_wifi_qr: bool,

    /* Privacy */
    #[serde(default = "default_true")]
    pub show_website_icons: bool,
    #[serde(default = "default_true")]
    pub check_password_health: bool,
    pub privacy_mask_subtitles: bool,

    /* Autofill & Browser restriction */
    #[serde(default = "default_true")]
    pub autofill_suggest_inline: bool,
    #[serde(default = "default_true")]
    pub autofill_prompt_save: bool,
    #[serde(default = "default_true")]
    pub autofill_copy_totp: bool,
    pub autofill_auto_submit: bool,
    pub browser_restricted_mode: bool,
    pub browser_allowed_vault_ids: Vec<String>,
    pub browser_autofill_only: bool,
    #[serde(default = "default_true")]
    pub browser_hide_page_eye: bool,
    #[serde(default = "default_true")]
    pub browser_show_badge: bool,

    /* Developer */
    #[serde(default = "default_true")]
    pub show_developer: bool,
    pub mcp_enabled: bool,
    /// Pause locked reads without changing the vaults explicitly enrolled on this device.
    pub mcp_block_when_locked: bool,
    pub activity_retention_days: u8,
    pub agent_read_threshold: usize,
    pub agent_auto_lock: bool,
    /// Vaults AI agents may still read once the app is locked.
    pub agent_open_vaults: Vec<AgentOpenVault>,
    /// Sensitive agent actions (permanent deletion, moving items between vaults, reading attachments) wait for
    /// Touch ID / Windows Hello. Changed only in the app's settings: the MCP bridge has no command for it.
    #[serde(default = "default_true")]
    pub mcp_confirm_sensitive: bool,

    /* Labs & Network */
    #[serde(default = "default_true")]
    pub labs_qr_2fa_detect: bool,
    #[serde(default = "default_true")]
    pub labs_recovery_codes_detect: bool,
    #[serde(default = "default_true")]
    pub labs_lan_auto_sync: bool,
    #[serde(default = "default_true")]
    pub remote_relay_sync: bool,
    pub sync_folder_path: String,
    #[serde(default = "default_true")]
    pub auto_backup_enabled: bool,

    /* Watchtower opt-in network checks (all disabled by default for 100% offline default) */
    #[serde(default)]
    pub hibp_breach_check_enabled: bool,
    #[serde(default)]
    pub watchtower_auto_refresh: bool,
    #[serde(default)]
    pub watchtower_site_breaches: bool,
    #[serde(default)]
    pub watchtower_passkeys: bool,
    #[serde(default)]
    pub watchtower_notify: bool,
    #[serde(default)]
    pub tfa_directory_auto_refresh: bool,
    #[serde(default)]
    pub tfa_directory_last_refresh_epoch: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            profile_name: default_profile_name(),
            profile_email: String::new(),
            profile_color: default_profile_color(),
            accounts: vec![AccountRecord {
                id: PRIMARY_ACCOUNT_ID.into(),
                name: default_profile_name(),
                email: String::new(),
                color: default_profile_color(),
                db_path: primary_db_path().display().to_string(),
                sync_folder_path: String::new(),
            }],
            disconnected_accounts: Vec::new(),
            active_account_id: String::new(),
            collections: Vec::new(),
            active_collection_id: String::new(),
            keep_in_menu_bar: true,
            menu_bar_click_action: default_menu_bar_click_action(),
            launch_at_login: true,
            launch_at_login_default_applied: false,
            auto_update: true,
            markdown_notes: true,
            prefill_username_opt_in: false,
            warn_unfillable_login: true,
            default_save_vault: default_save_vault(),
            default_view: default_view(),
            theme: default_theme(),
            sidebar_categories: default_sidebar_categories(),
            sidebar_vault_order: Vec::new(),
            language: default_theme(),
            density: default_density(),
            ui_zoom: default_ui_zoom(),
            unlock_with_touch_id: true,
            unlock_with_mac_password: true,
            unlock_with_device: default_unlock_with_device(),
            require_master_password_days: 0,
            last_master_unlock_epoch: 0,
            lock_on_sleep_or_screen_lock: true,
            auto_lock_minutes: 0,
            clipboard_clear_enabled: true,
            clipboard_clear_seconds: default_clipboard_clear_seconds(),
            use_universal_clipboard: false,
            keep_awake_large_type: false,
            always_reveal_passwords: false,
            hold_option_to_reveal: false,
            always_show_wifi_qr: true,
            show_website_icons: true,
            check_password_health: true,
            privacy_mask_subtitles: false,
            autofill_suggest_inline: true,
            autofill_prompt_save: true,
            autofill_copy_totp: true,
            autofill_auto_submit: false,
            browser_restricted_mode: false,
            browser_allowed_vault_ids: Vec::new(),
            browser_autofill_only: false,
            browser_hide_page_eye: true,
            browser_show_badge: true,
            show_developer: true,
            mcp_enabled: false,
            mcp_block_when_locked: false,
            activity_retention_days: 14,
            agent_read_threshold: 10,
            agent_auto_lock: true,
            agent_open_vaults: Vec::new(),
            mcp_confirm_sensitive: true,
            labs_qr_2fa_detect: true,
            labs_recovery_codes_detect: true,
            labs_lan_auto_sync: true,
            remote_relay_sync: true,
            sync_folder_path: String::new(),
            auto_backup_enabled: true,
            hibp_breach_check_enabled: false,
            watchtower_auto_refresh: false,
            watchtower_site_breaches: false,
            watchtower_passkeys: false,
            watchtower_notify: false,
            tfa_directory_auto_refresh: false,
            tfa_directory_last_refresh_epoch: 0,
        }
    }
}

impl Settings {
    #[cfg(feature = "gpui-unlock")]
    pub fn disconnect_secondary(&mut self, id: &str) -> Result<(), String> {
        if id.is_empty() || id == PRIMARY_ACCOUNT_ID {
            return Err("Impossible de déconnecter le compte principal.".into());
        }
        let index = self.accounts.iter().position(|a| a.id == id).ok_or("Compte introuvable.")?;
        let record = self.accounts.remove(index);
        self.disconnected_accounts.retain(|a| a.id != id);
        self.disconnected_accounts.push(record);
        if self.active_account_id == id {
            self.active_account_id.clear();
        }
        Ok(())
    }

    #[cfg(feature = "gpui-unlock")]
    pub fn reconnect_secondary(&mut self, id: &str) -> Result<(), String> {
        let index = self.disconnected_accounts.iter().position(|a| a.id == id).ok_or("Compte introuvable.")?;
        let record = &self.disconnected_accounts[index];
        if id.is_empty() || id == PRIMARY_ACCOUNT_ID || self.accounts.iter().any(|a| a.id == id || a.db_path == record.db_path) {
            return Err("Compte déjà présent.".into());
        }
        if !std::path::Path::new(&record.db_path).is_file() {
            return Err("Fichier du compte introuvable.".into());
        }
        self.accounts.push(self.disconnected_accounts.remove(index));
        Ok(())
    }

    pub fn normalized(mut self) -> Self {
        if !matches!(self.activity_retention_days, 0 | 7 | 14) { self.activity_retention_days = 14; }
        if !matches!(self.agent_read_threshold, 1 | 3 | 5 | 10 | 15 | 25 | 50 | 100) {
            self.agent_read_threshold = 10;
        }
        self.profile_name = self.profile_name.trim().to_string();
        if self.profile_name.is_empty()
            || (!cfg!(test) && self.profile_name.eq_ignore_ascii_case("LocalVault"))
        {
            self.profile_name = default_profile_name();
        }
        self.profile_email = self.profile_email.trim().to_string();
        if !matches!(
            self.profile_color.as_str(),
            "blue" | "indigo" | "emerald" | "amber" | "rose" | "slate"
        ) {
            self.profile_color = default_profile_color();
        }

        let mut seen_ids = std::collections::HashSet::new();
        let mut cleaned_accounts = Vec::new();
        for mut acc in self.accounts.drain(..) {
            acc.id = acc.id.trim().to_string();
            if acc.id.is_empty() || !seen_ids.insert(acc.id.clone()) {
                continue;
            }
            acc.name = acc.name.trim().to_string();
            if acc.name.is_empty() {
                acc.name = if acc.id == PRIMARY_ACCOUNT_ID {
                    self.profile_name.clone()
                } else {
                    "Compte".into()
                };
            }
            acc.email = acc.email.trim().to_string();
            if !matches!(
                acc.color.as_str(),
                "blue" | "indigo" | "emerald" | "amber" | "rose" | "slate"
            ) {
                acc.color = default_profile_color();
            }
            acc.db_path = acc.db_path.trim().to_string();
            if acc.id == PRIMARY_ACCOUNT_ID
                && !cfg!(test)
                && is_temp_path(&acc.db_path)
                && primary_db_path().exists()
            {
                acc.db_path = primary_db_path().display().to_string();
            }
            if acc.db_path.is_empty() {
                if acc.id == PRIMARY_ACCOUNT_ID {
                    acc.db_path = primary_db_path().display().to_string();
                } else {
                    acc.db_path = account_dir(&acc.id).join("vault.db").display().to_string();
                }
            }
            cleaned_accounts.push(acc);
        }
        if let Some(pos) = cleaned_accounts
            .iter()
            .position(|a| a.id == PRIMARY_ACCOUNT_ID)
        {
            if pos > 0 {
                let primary = cleaned_accounts.remove(pos);
                cleaned_accounts.insert(0, primary);
            }
            cleaned_accounts[0].name = self.profile_name.clone();
            cleaned_accounts[0].email = self.profile_email.clone();
            cleaned_accounts[0].color = self.profile_color.clone();
        } else {
            cleaned_accounts.insert(
                0,
                AccountRecord {
                    id: PRIMARY_ACCOUNT_ID.into(),
                    name: self.profile_name.clone(),
                    email: self.profile_email.clone(),
                    color: self.profile_color.clone(),
                    db_path: primary_db_path().display().to_string(),
                    sync_folder_path: self.sync_folder_path.clone(),
                },
            );
        }
        self.accounts = cleaned_accounts;
        if !self.active_account_id.is_empty()
            && !self
                .accounts
                .iter()
                .any(|a| a.id == self.active_account_id)
        {
            self.active_account_id.clear();
        }
        self.collections.retain(|c| !c.id.trim().is_empty() && !c.name.trim().is_empty());
        for col in &mut self.collections {
            col.id = col.id.trim().to_string();
            col.name = col.name.trim().to_string();
            col.vault_ids.retain(|id| !id.trim().is_empty());
            col.vault_ids.sort();
            col.vault_ids.dedup();
        }
        if !self.active_collection_id.is_empty()
            && !self
                .collections
                .iter()
                .any(|c| c.id == self.active_collection_id)
        {
            self.active_collection_id.clear();
        }
        if !matches!(self.menu_bar_click_action.as_str(), "menu" | "open") {
            self.menu_bar_click_action = default_menu_bar_click_action();
        }
        if self.default_save_vault.trim().is_empty() {
            self.default_save_vault = default_save_vault();
        }
        if !matches!(self.default_view.as_str(), "all" | "favorites" | "personal") {
            self.default_view = default_view();
        }
        if !matches!(self.language.as_str(), "system" | "en" | "fr" | "es" | "it" | "de" | "pt") {
            self.language = "system".into();
        }
        if !matches!(self.theme.as_str(), "system" | "light" | "dark") {
            self.theme = default_theme();
        }
        if !matches!(self.density.as_str(), "comfortable" | "compact") {
            self.density = default_density();
        }
        if !matches!(
            self.unlock_with_device.as_str(),
            "always" | "after_master" | "never"
        ) {
            self.unlock_with_device = default_unlock_with_device();
        }
        if !matches!(self.require_master_password_days, 0 | 1 | 7 | 14 | 30) {
            self.require_master_password_days = 0;
        }
        self.ui_zoom = self.ui_zoom.clamp(80, 130);
        if self.auto_lock_minutes > 1440 {
            self.auto_lock_minutes = 1440;
        }
        if self.clipboard_clear_seconds == 0 {
            self.clipboard_clear_seconds = default_clipboard_clear_seconds();
        } else {
            self.clipboard_clear_seconds = self.clipboard_clear_seconds.clamp(10, 300);
        }
        self.browser_allowed_vault_ids
            .retain(|id| !id.trim().is_empty());
        for id in &mut self.browser_allowed_vault_ids {
            *id = id.trim().to_string();
        }
        self.browser_allowed_vault_ids.sort();
        self.browser_allowed_vault_ids.dedup();
        self.sync_folder_path = self.sync_folder_path.trim().to_string();
        for acc in &mut self.accounts {
            acc.sync_folder_path = acc.sync_folder_path.trim().to_string();
            if acc.id == "primary" {
                acc.sync_folder_path = self.sync_folder_path.clone();
            }
        }
        self
    }

    pub fn sync_folder_for_account(&self, account_id: &str) -> String {
        if account_id.is_empty() || account_id == "primary" {
            return self.sync_folder_path.clone();
        }
        self.accounts
            .iter()
            .find(|acc| acc.id == account_id)
            .map(|acc| acc.sync_folder_path.clone())
            .unwrap_or_default()
    }

    pub fn account_identity(&self, account_id: &str) -> (String, String, String) {
        if account_id.is_empty() || account_id == "primary" {
            return (
                self.profile_name.clone(),
                self.profile_email.clone(),
                self.sync_folder_path.clone(),
            );
        }
        if let Some(acc) = self.accounts.iter().find(|acc| acc.id == account_id) {
            return (
                acc.name.clone(),
                acc.email.clone(),
                acc.sync_folder_path.clone(),
            );
        }
        (
            self.profile_name.clone(),
            self.profile_email.clone(),
            String::new(),
        )
    }

    pub fn load() -> Self {
        let settings = Self::load_shared();
        #[cfg(feature = "gpui-unlock")]
        let settings = gpui_unlock::load(settings);
        settings
    }

    fn load_shared() -> Self {
        let path = settings_path();
        if let Ok(text) = fs::read_to_string(&path)
            && let Ok(parsed) = serde_json::from_str::<Self>(&text)
        {
            return parsed.normalized();
        }
        let backup_path = path.with_extension("json.bak");
        if let Ok(text) = fs::read_to_string(&backup_path)
            && let Ok(parsed) = serde_json::from_str::<Self>(&text)
        {
            return parsed.normalized();
        }
        Self::default()
    }

    pub fn save(&self) -> Result<(), String> {
        if cfg!(test) {
            return Ok(());
        }
        #[cfg(feature = "gpui-unlock")]
        return gpui_unlock::save_all(self);
        #[cfg(not(feature = "gpui-unlock"))]
        save_to_path(self, &settings_path())
    }

    /// The standalone desktop keeps its device unlock preferences outside settings.json.
    pub fn save_unlock(&self) -> Result<(), String> {
        if cfg!(test) {
            return Ok(());
        }
        #[cfg(feature = "gpui-unlock")]
        return gpui_unlock::save(self);
        #[cfg(not(feature = "gpui-unlock"))]
        self.save()
    }
}

#[cfg(feature = "gpui-unlock")]
mod gpui_unlock;

pub(super) fn save_to_path(settings: &impl Serialize, path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    let text = serde_json::to_string_pretty(settings).map_err(|err| err.to_string())?;
    let tmp_path = path.with_extension("json.tmp");
    {
        let mut file = File::create(&tmp_path).map_err(|err| err.to_string())?;
        file.write_all(text.as_bytes()).map_err(|err| err.to_string())?;
        file.sync_all().map_err(|err| err.to_string())?;
    }
    set_private_mode(&tmp_path, 0o600)?;

    if path.exists() {
        let backup_path = path.with_extension("json.bak");
        if fs::copy(path, &backup_path).is_ok() {
            let _ = set_private_mode(&backup_path, 0o600);
        }
    }
    fs::rename(&tmp_path, path).map_err(|err| err.to_string())?;
    Ok(())
}

/// Creates a local encrypted snapshot of `vault.db` files and `settings.json`
/// before applying an in-app update, keeping the last `MAX_PRE_UPDATE_SNAPSHOTS`.
pub fn snapshot_vault_data(version_tag: &str) -> Result<PathBuf, String> {
    snapshot_vault_data_in(&localvault_dir(), version_tag)
}

fn snapshot_vault_data_in(base_dir: &Path, version_tag: &str) -> Result<PathBuf, String> {
    let backups_root = base_dir.join("backups");
    fs::create_dir_all(&backups_root).map_err(|err| err.to_string())?;
    let safe_tag: String = version_tag
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' })
        .collect();
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let snap_dir = backups_root.join(format!("pre-update-v{safe_tag}-{stamp}"));
    fs::create_dir_all(&snap_dir).map_err(|err| err.to_string())?;
    let _ = set_private_mode(&snap_dir, 0o700);

    for filename in ["vault.db", "settings.json"] {
        let src = base_dir.join(filename);
        if src.is_file() {
            let dst = snap_dir.join(filename);
            fs::copy(&src, &dst).map_err(|err| err.to_string())?;
            let _ = set_private_mode(&dst, 0o600);
        }
    }

    let accounts_root = base_dir.join("accounts");
    if let Ok(entries) = fs::read_dir(&accounts_root) {
        for entry in entries.flatten() {
            let src = entry.path().join("vault.db");
            if src.is_file() {
                let acc_name = entry.file_name();
                let dst_dir = snap_dir.join("accounts").join(acc_name);
                fs::create_dir_all(&dst_dir).map_err(|err| err.to_string())?;
                let dst = dst_dir.join("vault.db");
                fs::copy(&src, &dst).map_err(|err| err.to_string())?;
                let _ = set_private_mode(&dst, 0o600);
            }
        }
    }

    prune_old_snapshots(&backups_root, MAX_PRE_UPDATE_SNAPSHOTS);
    Ok(snap_dir)
}

fn prune_old_snapshots(backups_root: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(backups_root) else {
        return;
    };
    let mut dirs: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with("pre-update-") && e.path().is_dir() {
                Some((name, e.path()))
            } else {
                None
            }
        })
        .collect();
    dirs.sort_by(|a, b| a.0.cmp(&b.0));
    if dirs.len() > keep {
        for (_, old_path) in &dirs[..dirs.len() - keep] {
            let _ = fs::remove_dir_all(old_path);
        }
    }
}

pub fn settings_path() -> PathBuf {
    localvault_dir().join("settings.json")
}

/// The login entry older versions wrote themselves; the autostart plugin now owns it, under
/// another name, so the old one would start a second copy without the hidden flag.
pub fn remove_legacy_login_entry() {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return;
    };
    #[cfg(target_os = "macos")]
    let legacy = Some(home.join(format!(
        "Library/LaunchAgents/{LEGACY_LAUNCH_AGENT_LABEL}.plist"
    )));
    #[cfg(target_os = "linux")]
    let legacy = Some(home.join(".config/autostart/localvault.desktop"));
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let legacy: Option<PathBuf> = {
        let _ = home;
        None
    };
    if let Some(path) = legacy
        && path.exists()
    {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_invalid_values() {
        let normalized = Settings {
            profile_name: "   ".into(),
            profile_color: "rainbow".into(),
            menu_bar_click_action: "explode".into(),
            default_save_vault: "  ".into(),
            active_collection_id: "missing".into(),
            collections: vec![
                VaultCollection {
                    id: "col-1".into(),
                    name: "  Travail  ".into(),
                    vault_ids: vec!["v2".into(), "v1".into(), "v1".into(), "".into()],
                    include_new_vaults: true,
                },
                VaultCollection {
                    id: "".into(),
                    name: "Invalide".into(),
                    vault_ids: vec![],
                    include_new_vaults: false,
                },
            ],
            theme: "neon".into(),
            language: "unknown".into(),
            density: "huge".into(),
            default_view: "unknown".into(),
            unlock_with_device: "maybe".into(),
            require_master_password_days: 99,
            ui_zoom: 250,
            auto_lock_minutes: 99_999,
            clipboard_clear_seconds: 999,
            ..Settings::default()
        }
        .normalized();
        assert_eq!(normalized.profile_name, "Compte personnel");
        assert_eq!(normalized.profile_color, "blue");
        assert_eq!(normalized.menu_bar_click_action, "menu");
        assert_eq!(normalized.default_save_vault, "suggest");
        assert_eq!(normalized.active_collection_id, "");
        assert_eq!(normalized.collections.len(), 1);
        assert_eq!(normalized.collections[0].name, "Travail");
        assert_eq!(normalized.collections[0].vault_ids, vec!["v1", "v2"]);
        assert_eq!(normalized.theme, "system");
        assert_eq!(normalized.language, "system");
        assert_eq!(normalized.density, "comfortable");
        assert_eq!(normalized.default_view, "all");
        assert_eq!(normalized.unlock_with_device, "always");
        assert_eq!(normalized.require_master_password_days, 0);
        assert_eq!(normalized.ui_zoom, 130);
        assert_eq!(normalized.auto_lock_minutes, 1440);
        assert_eq!(normalized.clipboard_clear_seconds, 300);
    }

    #[test]
    fn detects_temporary_paths_reliably() {
        assert!(is_temp_path("/var/folders/2_/abc/T/lv-test/vault.db"));
        assert!(is_temp_path("/private/var/folders/2_/abc/T/vault.db"));
        assert!(is_temp_path("/tmp/localvault/vault.db"));
        assert!(!is_temp_path("/Users/example/.localvault/vault.db"));
        assert!(!is_temp_path(""));
    }

    #[test]
    fn atomic_save_creates_backup_and_preserves_settings() {
        let dir = std::env::temp_dir().join(format!("lv-settings-atomic-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let target = dir.join("settings.json");

        let first = Settings {
            profile_name: "Initial".into(),
            ..Settings::default()
        };
        save_to_path(&first, &target).unwrap();
        assert!(target.is_file());
        assert!(!target.with_extension("json.tmp").exists());

        let second = Settings {
            profile_name: "Updated".into(),
            ..Settings::default()
        };
        save_to_path(&second, &target).unwrap();
        let backup = target.with_extension("json.bak");
        assert!(backup.is_file());

        let loaded_now: Settings = serde_json::from_str(&fs::read_to_string(&target).unwrap()).unwrap();
        let loaded_bak: Settings = serde_json::from_str(&fs::read_to_string(&backup).unwrap()).unwrap();
        assert_eq!(loaded_now.profile_name, "Updated");
        assert_eq!(loaded_bak.profile_name, "Initial");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pre_update_snapshot_copies_vaults_and_prunes_old_ones() {
        let dir = std::env::temp_dir().join(format!("lv-snap-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(dir.join("accounts/work")).unwrap();
        fs::write(dir.join("vault.db"), b"primary-vault").unwrap();
        fs::write(dir.join("settings.json"), b"{\"theme\":\"dark\"}").unwrap();
        fs::write(dir.join("accounts/work/vault.db"), b"work-vault").unwrap();

        let mut created = Vec::new();
        for i in 0..7 {
            let snap = snapshot_vault_data_in(&dir, &format!("0.1.{i}")).unwrap();
            assert_eq!(fs::read(snap.join("vault.db")).unwrap(), b"primary-vault");
            assert_eq!(
                fs::read(snap.join("accounts/work/vault.db")).unwrap(),
                b"work-vault"
            );
            created.push(snap);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }

        let remaining: Vec<_> = fs::read_dir(dir.join("backups"))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("pre-update-"))
            .collect();
        assert_eq!(remaining.len(), MAX_PRE_UPDATE_SNAPSHOTS);
        assert!(!created[0].exists());
        assert!(created[6].exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn secondary_account_sync_folder_and_identity_stay_isolated() {
        let mut settings = Settings {
            profile_name: "Perso".into(),
            profile_email: "perso@exemple.fr".into(),
            sync_folder_path: "/tmp/icloud-perso".into(),
            ..Settings::default()
        };
        settings.accounts.push(AccountRecord {
            id: "acc-team".into(),
            name: "Équipe".into(),
            email: "equipe@exemple.fr".into(),
            color: "indigo".into(),
            db_path: "/tmp/team/vault.db".into(),
            sync_folder_path: "  /tmp/gdrive-equipe  ".into(),
        });
        settings.accounts.push(AccountRecord {
            id: "acc-no-folder".into(),
            name: "Secondaire".into(),
            email: "sec@exemple.fr".into(),
            color: "emerald".into(),
            db_path: "/tmp/sec/vault.db".into(),
            sync_folder_path: String::new(),
        });
        let normalized = settings.normalized();

        assert_eq!(normalized.sync_folder_for_account("primary"), "/tmp/icloud-perso");
        assert_eq!(normalized.sync_folder_for_account("acc-team"), "/tmp/gdrive-equipe");
        assert_eq!(normalized.sync_folder_for_account("acc-no-folder"), "");

        let (name, email, folder) = normalized.account_identity("acc-team");
        assert_eq!(name, "Équipe");
        assert_eq!(email, "equipe@exemple.fr");
        assert_eq!(folder, "/tmp/gdrive-equipe");
    }

    #[test]
    fn lock_on_sleep_or_screen_lock_defaults_to_true() {
        assert!(Settings::default().lock_on_sleep_or_screen_lock);
        let parsed: Settings = serde_json::from_str("{}").expect("empty json parses");
        assert!(parsed.lock_on_sleep_or_screen_lock);
        let opted_out: Settings =
            serde_json::from_str(r#"{"lock_on_sleep_or_screen_lock":false}"#).expect("opt out");
        assert!(!opted_out.lock_on_sleep_or_screen_lock);
    }
}
