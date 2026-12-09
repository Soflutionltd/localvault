use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use vault_native_host::localvault_dir;

const LAUNCH_AGENT_LABEL: &str = "com.localvault.desktop";

fn default_true() -> bool {
    true
}

fn default_view() -> String {
    "all".into()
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    #[serde(default = "default_true")]
    pub keep_in_menu_bar: bool,
    pub launch_at_login: bool,
    #[serde(default = "default_view")]
    pub default_view: String,
    #[serde(default = "default_theme")]
    pub theme: String,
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

    /* Developer */
    #[serde(default = "default_true")]
    pub show_developer: bool,
    pub mcp_enabled: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            keep_in_menu_bar: true,
            launch_at_login: false,
            default_view: default_view(),
            theme: default_theme(),
            density: default_density(),
            ui_zoom: default_ui_zoom(),
            unlock_with_touch_id: true,
            unlock_with_mac_password: true,
            unlock_with_device: default_unlock_with_device(),
            require_master_password_days: 0,
            last_master_unlock_epoch: 0,
            lock_on_sleep_or_screen_lock: false,
            auto_lock_minutes: 0,
            clipboard_clear_enabled: true,
            clipboard_clear_seconds: default_clipboard_clear_seconds(),
            use_universal_clipboard: false,
            keep_awake_large_type: false,
            always_reveal_passwords: false,
            hold_option_to_reveal: false,
            always_show_wifi_qr: true,
            show_developer: true,
            mcp_enabled: false,
        }
    }
}

impl Settings {
    pub fn normalized(mut self) -> Self {
        if !matches!(self.default_view.as_str(), "all" | "personal") {
            self.default_view = default_view();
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
        self
    }

    pub fn load() -> Self {
        let path = settings_path();
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Self::default();
        };
        serde_json::from_str::<Self>(&text)
            .map(Self::normalized)
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        let path = settings_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|err| err.to_string())?;
        std::fs::write(&path, text).map_err(|err| err.to_string())?;
        let mut perms = std::fs::metadata(&path)
            .map_err(|err| err.to_string())?
            .permissions();
        perms.set_mode(0o600);
        std::fs::set_permissions(&path, perms).map_err(|err| err.to_string())?;
        Ok(())
    }
}

pub fn settings_path() -> PathBuf {
    localvault_dir().join("settings.json")
}

pub fn apply_launch_at_login(enabled: bool) -> Result<(), String> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or("dossier personnel introuvable")?;
    let agents_dir = home.join("Library/LaunchAgents");
    let plist_path = agents_dir.join(format!("{LAUNCH_AGENT_LABEL}.plist"));
    if !enabled {
        if plist_path.exists() {
            std::fs::remove_file(&plist_path).map_err(|err| err.to_string())?;
        }
        return Ok(());
    }
    let app_bin = PathBuf::from("/Applications/LocalVault.app/Contents/MacOS/vault-desktop");
    let exe = if app_bin.is_file() {
        app_bin
    } else {
        std::env::current_exe().map_err(|err| err.to_string())?
    };
    let escaped = xml_escape(&exe.display().to_string());
    let plist = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
           <key>Label</key>\n\
           <string>{LAUNCH_AGENT_LABEL}</string>\n\
           <key>ProgramArguments</key>\n\
           <array>\n\
             <string>{escaped}</string>\n\
           </array>\n\
           <key>RunAtLoad</key>\n\
           <true/>\n\
         </dict>\n\
         </plist>\n"
    );
    std::fs::create_dir_all(&agents_dir).map_err(|err| err.to_string())?;
    std::fs::write(&plist_path, plist).map_err(|err| err.to_string())?;
    Ok(())
}

fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_invalid_values() {
        let normalized = Settings {
            theme: "neon".into(),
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
        assert_eq!(normalized.theme, "system");
        assert_eq!(normalized.density, "comfortable");
        assert_eq!(normalized.default_view, "all");
        assert_eq!(normalized.unlock_with_device, "always");
        assert_eq!(normalized.require_master_password_days, 0);
        assert_eq!(normalized.ui_zoom, 130);
        assert_eq!(normalized.auto_lock_minutes, 1440);
        assert_eq!(normalized.clipboard_clear_seconds, 300);
    }
}
