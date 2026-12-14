use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Serialize;
use serde_json::{Value, json};

#[derive(Debug, Clone, Serialize)]
pub struct DetectedManagerApp {
    pub id: String,
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct DetectedBrowserExtension {
    pub id: String,
    pub name: String,
    pub extension_id: String,
    pub profile: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct DetectedBrowserInfo {
    pub id: String,
    pub name: String,
    pub installed: bool,
    pub extensions_url: String,
    pub passwords_url: String,
    pub built_in_password_manager_enabled: Option<bool>,
    pub localvault_installed: bool,
    pub competing_extensions: Vec<DetectedBrowserExtension>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DefaultManagerEnvironment {
    pub platform: String,
    pub system_autofill_supported: bool,
    pub macos_autofill_available: bool,
    pub competing_apps: Vec<DetectedManagerApp>,
    pub browsers: Vec<DetectedBrowserInfo>,
    pub active_competing_extensions_count: usize,
    pub browsers_with_builtin_enabled_count: usize,
}

struct KnownExtensionSpec {
    id: &'static str,
    name: &'static str,
    chrome_ids: &'static [&'static str],
}

const KNOWN_COMPETING_EXTENSIONS: &[KnownExtensionSpec] = &[
    KnownExtensionSpec {
        id: "1password",
        name: "1Password",
        chrome_ids: &[
            "aeblfdkhhhdcdjpifhhbdiojplfjncoa", // 1Password 8
            "aomjjhallfgjeglblehebfpbcfeobpgk", // 1Password Classic
            "dppgmdbiimibapkepcbdbmnokffgioaf", // 1Password Beta
            "gejiddohjgogedgjnonbofjigllpkmbf", // 1Password Nightly
        ],
    },
    KnownExtensionSpec {
        id: "bitwarden",
        name: "Bitwarden",
        chrome_ids: &["nngceckbapebfimnlniiiahkandclblb"],
    },
    KnownExtensionSpec {
        id: "dashlane",
        name: "Dashlane",
        chrome_ids: &["fdjamakpfbbddfjaooikfcpapjohcfmg"],
    },
    KnownExtensionSpec {
        id: "lastpass",
        name: "LastPass",
        chrome_ids: &["hdokiejnpimakedhajhdlcegeplioahd"],
    },
    KnownExtensionSpec {
        id: "protonpass",
        name: "Proton Pass",
        chrome_ids: &["ghmbeldphafepmbegfdlkpapadhbakde"],
    },
    KnownExtensionSpec {
        id: "keepassxc",
        name: "KeePassXC-Browser",
        chrome_ids: &["oboonakemofpalcgghocfoadofidjkkk"],
    },
    KnownExtensionSpec {
        id: "nordpass",
        name: "NordPass",
        chrome_ids: &["fooolghllnmhmmndgjiamiiodkpenpbb"],
    },
    KnownExtensionSpec {
        id: "icloud",
        name: "Mots de passe iCloud",
        chrome_ids: &["pejdijmoenmkgeppbflobdenhhabjlaj"],
    },
    KnownExtensionSpec {
        id: "roboform",
        name: "RoboForm",
        chrome_ids: &["pnlccmojcmeohlpggmfnbbiapkmbliob"],
    },
    KnownExtensionSpec {
        id: "keeper",
        name: "Keeper",
        chrome_ids: &["bfogiafebfohielmmehodmfbbebbbpei"],
    },
    KnownExtensionSpec {
        id: "enpass",
        name: "Enpass",
        chrome_ids: &["kmcfomidfpdkfieipokbalgegidffkal"],
    },
];

const LOCALVAULT_DEV_EXTENSION_ID: &str = "gajcngihmjpnklfjmgmjbokbdiklmhih";

fn current_platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else {
        "linux"
    }
}

fn copy_to_clipboard(text: &str) -> bool {
    arboard::Clipboard::new()
        .and_then(|mut cb| cb.set_text(text.to_string()))
        .is_ok()
}

#[cfg(unix)]
fn user_home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn linux_config_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| user_home_dir().map(|h| h.join(".config")))
}

pub fn detect_competing_apps() -> Vec<DetectedManagerApp> {
    let mut found = Vec::new();
    let mut seen_ids = HashSet::new();

    #[cfg(target_os = "macos")]
    {
        let home = user_home_dir();
        let candidates: &[(&str, &str, &[&str])] = &[
            (
                "1password",
                "1Password",
                &[
                    "/Applications/1Password.app",
                    "/Applications/1Password 7 - Password Manager.app",
                ],
            ),
            ("bitwarden", "Bitwarden", &["/Applications/Bitwarden.app"]),
            ("dashlane", "Dashlane", &["/Applications/Dashlane.app"]),
            ("lastpass", "LastPass", &["/Applications/LastPass.app"]),
            ("protonpass", "Proton Pass", &["/Applications/Proton Pass.app"]),
            ("keepassxc", "KeePassXC", &["/Applications/KeePassXC.app"]),
            ("nordpass", "NordPass", &["/Applications/NordPass.app"]),
            ("enpass", "Enpass", &["/Applications/Enpass.app"]),
            ("roboform", "RoboForm", &["/Applications/RoboForm.app"]),
            ("keeper", "Keeper", &["/Applications/Keeper Password Manager.app"]),
        ];

        for (id, name, paths) in candidates {
            let mut matched: Option<PathBuf> = paths.iter().map(PathBuf::from).find(|p| p.exists());
            if matched.is_none()
                && let Some(ref h) = home
            {
                let user_app = h.join("Applications").join(format!("{name}.app"));
                if user_app.exists() {
                    matched = Some(user_app);
                }
            }
            if let Some(path) = matched
                && seen_ids.insert(*id)
            {
                found.push(DetectedManagerApp {
                    id: (*id).to_string(),
                    name: (*name).to_string(),
                    path: path.to_string_lossy().to_string(),
                });
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        let local_app_data = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        let prog_files = std::env::var_os("ProgramFiles").map(PathBuf::from);
        let prog_files_x86 = std::env::var_os("ProgramFiles(x86)").map(PathBuf::from);

        let specs: &[(&str, &str, &[&str], &[&str], &[&str])] = &[
            (
                "1password",
                "1Password",
                &["1Password\\app\\8\\1Password.exe", "1Password\\1Password.exe"],
                &["1Password\\1Password.exe"],
                &["1Password\\1Password.exe"],
            ),
            (
                "bitwarden",
                "Bitwarden",
                &["Programs\\Bitwarden\\Bitwarden.exe"],
                &["Bitwarden\\Bitwarden.exe"],
                &[],
            ),
            (
                "dashlane",
                "Dashlane",
                &["Programs\\Dashlane\\Dashlane.exe", "Dashlane\\Dashlane.exe"],
                &[],
                &[],
            ),
            (
                "lastpass",
                "LastPass",
                &["LastPass\\LastPass.exe"],
                &[],
                &["LastPass\\LastPass.exe"],
            ),
            (
                "protonpass",
                "Proton Pass",
                &["ProtonPass\\Proton Pass.exe"],
                &[],
                &[],
            ),
            (
                "keepassxc",
                "KeePassXC",
                &[],
                &["KeePassXC\\KeePassXC.exe"],
                &[],
            ),
            (
                "nordpass",
                "NordPass",
                &["Programs\\NordPass\\NordPass.exe"],
                &[],
                &[],
            ),
            (
                "enpass",
                "Enpass",
                &[],
                &["Enpass\\Enpass.exe"],
                &["Enpass\\Enpass.exe"],
            ),
        ];

        for (id, name, local_rels, pf_rels, pfx86_rels) in specs {
            let mut matched: Option<PathBuf> = None;
            if let Some(ref base) = local_app_data {
                matched = local_rels.iter().map(|r| base.join(r)).find(|p| p.exists());
            }
            if matched.is_none()
                && let Some(ref base) = prog_files
            {
                matched = pf_rels.iter().map(|r| base.join(r)).find(|p| p.exists());
            }
            if matched.is_none()
                && let Some(ref base) = prog_files_x86
            {
                matched = pfx86_rels.iter().map(|r| base.join(r)).find(|p| p.exists());
            }
            if let Some(path) = matched
                && seen_ids.insert(*id)
            {
                found.push(DetectedManagerApp {
                    id: (*id).to_string(),
                    name: (*name).to_string(),
                    path: path.to_string_lossy().to_string(),
                });
            }
        }
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let candidates: &[(&str, &str, &[&str])] = &[
            ("1password", "1Password", &["/opt/1Password/1password", "/usr/bin/1password"]),
            ("bitwarden", "Bitwarden", &["/usr/bin/bitwarden", "/opt/Bitwarden/bitwarden"]),
            ("keepassxc", "KeePassXC", &["/usr/bin/keepassxc"]),
        ];
        for (id, name, paths) in candidates {
            if let Some(path) = paths.iter().map(PathBuf::from).find(|p| p.exists())
                && seen_ids.insert(*id)
            {
                found.push(DetectedManagerApp {
                    id: (*id).to_string(),
                    name: (*name).to_string(),
                    path: path.to_string_lossy().to_string(),
                });
            }
        }
    }

    found
}

struct ChromiumProfileAudit {
    built_in_password_manager_enabled: Option<bool>,
    localvault_installed: bool,
    competing: Vec<DetectedBrowserExtension>,
}

fn inspect_chromium_preferences_json(
    prefs_json: &Value,
    profile_name: &str,
    extensions_dir: Option<&Path>,
) -> ChromiumProfileAudit {
    let built_in_enabled = prefs_json
        .get("credentials_enable_service")
        .and_then(Value::as_bool)
        .or_else(|| {
            prefs_json
                .get("profile")
                .and_then(|p| p.get("password_manager_enabled"))
                .and_then(Value::as_bool)
        });

    let settings_map = prefs_json
        .get("extensions")
        .and_then(|e| e.get("settings"))
        .and_then(Value::as_object);

    let mut localvault_installed = false;
    if let Some(map) = settings_map {
        for (ext_id, entry) in map {
            let state = entry.get("state").and_then(Value::as_i64).unwrap_or(1);
            if state == 0 {
                continue;
            }
            if ext_id == LOCALVAULT_DEV_EXTENSION_ID {
                localvault_installed = true;
                break;
            }
            if let Some(manifest_name) = entry
                .get("manifest")
                .and_then(|m| m.get("name"))
                .and_then(Value::as_str)
                && manifest_name.eq_ignore_ascii_case("LocalVault")
            {
                localvault_installed = true;
                break;
            }
        }
    }

    let mut competing = Vec::new();
    let mut seen_ext_ids = HashSet::new();

    for spec in KNOWN_COMPETING_EXTENSIONS {
        for chrome_id in spec.chrome_ids {
            let in_prefs = settings_map.and_then(|m| m.get(*chrome_id));
            let in_dir = extensions_dir
                .map(|dir| dir.join(chrome_id).exists())
                .unwrap_or(false);
            if in_prefs.is_none() && !in_dir {
                continue;
            }
            let enabled = in_prefs
                .and_then(|entry| entry.get("state"))
                .and_then(Value::as_i64)
                .map(|s| s == 1)
                .unwrap_or(true);
            if seen_ext_ids.insert(*chrome_id) {
                competing.push(DetectedBrowserExtension {
                    id: spec.id.to_string(),
                    name: spec.name.to_string(),
                    extension_id: (*chrome_id).to_string(),
                    profile: profile_name.to_string(),
                    enabled,
                });
            }
        }
    }

    ChromiumProfileAudit {
        built_in_password_manager_enabled: built_in_enabled,
        localvault_installed,
        competing,
    }
}

fn inspect_chromium_user_data_dir(user_data_dir: &Path) -> (Option<bool>, bool, Vec<DetectedBrowserExtension>) {
    let mut profiles = Vec::new();
    let default_dir = user_data_dir.join("Default");
    if default_dir.is_dir() {
        profiles.push(("Default".to_string(), default_dir));
    }
    if let Ok(entries) = fs::read_dir(user_data_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("Profile ") && entry.path().is_dir() {
                profiles.push((name, entry.path()));
            }
        }
    }
    profiles.sort_by(|a, b| a.0.cmp(&b.0));

    let mut any_builtin_enabled: Option<bool> = None;
    let mut localvault_installed = false;
    let mut all_competing = Vec::new();

    for (profile_name, profile_dir) in profiles {
        let prefs_path = profile_dir.join("Preferences");
        let ext_dir = profile_dir.join("Extensions");
        let prefs_json: Value = fs::read_to_string(&prefs_path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or(Value::Null);
        let audit = inspect_chromium_preferences_json(
            &prefs_json,
            &profile_name,
            if ext_dir.is_dir() { Some(ext_dir.as_path()) } else { None },
        );
        match (any_builtin_enabled, audit.built_in_password_manager_enabled) {
            (_, Some(true)) => any_builtin_enabled = Some(true),
            (None, Some(false)) => any_builtin_enabled = Some(false),
            _ => {}
        }
        if audit.localvault_installed {
            localvault_installed = true;
        }
        all_competing.extend(audit.competing);
    }

    (any_builtin_enabled, localvault_installed, all_competing)
}

struct BrowserSpec {
    id: &'static str,
    name: &'static str,
    extensions_url: &'static str,
    passwords_url: &'static str,
}

const BROWSER_SPECS: &[BrowserSpec] = &[
    BrowserSpec {
        id: "chrome",
        name: "Google Chrome",
        extensions_url: "chrome://extensions",
        passwords_url: "chrome://password-manager/settings",
    },
    BrowserSpec {
        id: "brave",
        name: "Brave",
        extensions_url: "brave://extensions",
        passwords_url: "brave://password-manager/settings",
    },
    BrowserSpec {
        id: "edge",
        name: "Microsoft Edge",
        extensions_url: "edge://extensions",
        passwords_url: "edge://wallet/passwords",
    },
    BrowserSpec {
        id: "arc",
        name: "Arc",
        extensions_url: "arc://extensions",
        passwords_url: "arc://settings/passwords",
    },
    BrowserSpec {
        id: "vivaldi",
        name: "Vivaldi",
        extensions_url: "vivaldi://extensions",
        passwords_url: "vivaldi://settings/privacy",
    },
    BrowserSpec {
        id: "opera",
        name: "Opera",
        extensions_url: "opera://extensions",
        passwords_url: "opera://password-manager/settings",
    },
    BrowserSpec {
        id: "firefox",
        name: "Firefox",
        extensions_url: "about:addons",
        passwords_url: "about:logins",
    },
];

fn browser_user_data_dir(spec: &BrowserSpec) -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let rel = match spec.id {
            "chrome" => "Google/Chrome",
            "brave" => "BraveSoftware/Brave-Browser",
            "edge" => "Microsoft Edge",
            "arc" => "Arc/User Data",
            "vivaldi" => "Vivaldi",
            "opera" => "com.operasoftware.Opera",
            _ => return None,
        };
        let base = user_home_dir()?.join("Library/Application Support");
        Some(base.join(rel))
    }
    #[cfg(target_os = "windows")]
    {
        let rel = match spec.id {
            "chrome" => "Google\\Chrome\\User Data",
            "brave" => "BraveSoftware\\Brave-Browser\\User Data",
            "edge" => "Microsoft\\Edge\\User Data",
            "arc" => "Packages\\TheBrowserCompany.Arc_ttt1ap7aakyb4\\LocalCache\\Local\\Arc\\User Data",
            "vivaldi" => "Vivaldi\\User Data",
            _ => return None,
        };
        let base = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
        Some(base.join(rel))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let rel = match spec.id {
            "chrome" => "google-chrome",
            "brave" => "BraveSoftware/Brave-Browser",
            "edge" => "microsoft-edge",
            "vivaldi" => "vivaldi",
            "opera" => "opera",
            _ => return None,
        };
        let base = linux_config_dir()?;
        Some(base.join(rel))
    }
}

fn is_browser_installed(spec: &BrowserSpec, user_data: Option<&Path>) -> bool {
    if user_data.is_some_and(Path::exists) {
        return true;
    }
    #[cfg(target_os = "macos")]
    {
        let app_path = match spec.id {
            "chrome" => Some("/Applications/Google Chrome.app"),
            "brave" => Some("/Applications/Brave Browser.app"),
            "edge" => Some("/Applications/Microsoft Edge.app"),
            "arc" => Some("/Applications/Arc.app"),
            "vivaldi" => Some("/Applications/Vivaldi.app"),
            "opera" => Some("/Applications/Opera.app"),
            "firefox" => Some("/Applications/Firefox.app"),
            _ => None,
        };
        if let Some(path) = app_path
            && Path::new(path).exists()
        {
            return true;
        }
    }
    #[cfg(target_os = "windows")]
    {
        if spec.id == "firefox" {
            for var in ["ProgramFiles", "ProgramFiles(x86)"] {
                if let Some(base) = std::env::var_os(var)
                    && PathBuf::from(base).join("Mozilla Firefox\\firefox.exe").exists()
                {
                    return true;
                }
            }
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if spec.id == "firefox"
            && (Path::new("/usr/bin/firefox").exists()
                || user_home_dir().is_some_and(|h| h.join(".mozilla/firefox").exists()))
        {
            return true;
        }
    }
    false
}

pub fn inspect_environment() -> DefaultManagerEnvironment {
    let competing_apps = detect_competing_apps();
    let mut browsers = Vec::new();
    let mut active_competing_extensions_count = 0usize;
    let mut browsers_with_builtin_enabled_count = 0usize;

    for spec in BROWSER_SPECS {
        let user_data = browser_user_data_dir(spec);
        let installed = is_browser_installed(spec, user_data.as_deref());
        if !installed {
            continue;
        }
        let (built_in_enabled, localvault_installed, competing_extensions) = match user_data {
            Some(ref dir) if dir.is_dir() => inspect_chromium_user_data_dir(dir),
            _ => (None, false, Vec::new()),
        };
        active_competing_extensions_count += competing_extensions.iter().filter(|e| e.enabled).count();
        if built_in_enabled == Some(true) {
            browsers_with_builtin_enabled_count += 1;
        }
        browsers.push(DetectedBrowserInfo {
            id: spec.id.to_string(),
            name: spec.name.to_string(),
            installed,
            extensions_url: spec.extensions_url.to_string(),
            passwords_url: spec.passwords_url.to_string(),
            built_in_password_manager_enabled: built_in_enabled,
            localvault_installed,
            competing_extensions,
        });
    }

    let macos_autofill_available = crate::macos::macos_autofill_available();
    let system_autofill_supported = cfg!(target_os = "macos") || cfg!(target_os = "windows");

    DefaultManagerEnvironment {
        platform: current_platform().to_string(),
        system_autofill_supported,
        macos_autofill_available,
        competing_apps,
        browsers,
        active_competing_extensions_count,
        browsers_with_builtin_enabled_count,
    }
}

fn launch_browser(browser_id: &str) -> bool {
    #[cfg(target_os = "macos")]
    {
        let app_name = match browser_id {
            "chrome" => "Google Chrome",
            "brave" => "Brave Browser",
            "edge" => "Microsoft Edge",
            "arc" => "Arc",
            "vivaldi" => "Vivaldi",
            "opera" => "Opera",
            "firefox" => "Firefox",
            _ => return false,
        };
        Command::new("open")
            .args(["-a", app_name])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
    #[cfg(target_os = "windows")]
    {
        let exe = match browser_id {
            "chrome" => "chrome",
            "brave" => "brave",
            "edge" => "msedge",
            "arc" => "arc",
            "vivaldi" => "vivaldi",
            "opera" => "opera",
            "firefox" => "firefox",
            _ => return false,
        };
        Command::new("cmd")
            .args(["/C", "start", "", exe])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let bin = match browser_id {
            "chrome" => "google-chrome",
            "brave" => "brave-browser",
            "edge" => "microsoft-edge",
            "vivaldi" => "vivaldi",
            "opera" => "opera",
            "firefox" => "firefox",
            _ => return false,
        };
        Command::new(bin).spawn().is_ok()
    }
}

pub fn open_target(action: &str, target: Option<&str>) -> Result<Value, String> {
    let clean_action = action.trim().to_ascii_lowercase();
    match clean_action.as_str() {
        "open_system_autofill" => {
            #[cfg(target_os = "macos")]
            {
                let opened = crate::macos::open_macos_autofill_settings().is_ok()
                    || Command::new("open")
                        .arg("x-apple.systempreferences:com.apple.Passwords-Settings.extension")
                        .status()
                        .map(|s| s.success())
                        .unwrap_or(false);
                Ok(json!({ "opened": opened, "platform": "macos" }))
            }
            #[cfg(target_os = "windows")]
            {
                let opened = Command::new("cmd")
                    .args(["/C", "start", "", "ms-settings:savedpasskeys"])
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false);
                Ok(json!({ "opened": opened, "platform": "windows" }))
            }
            #[cfg(all(unix, not(target_os = "macos")))]
            {
                Ok(json!({ "opened": false, "platform": "linux" }))
            }
        }
        "open_system_apps" => {
            #[cfg(target_os = "macos")]
            {
                let requested = target.map(str::trim).filter(|s| !s.is_empty());
                let detected = detect_competing_apps();
                let opened = if let Some(req) = requested {
                    if let Some(app) = detected.iter().find(|a| a.id == req || a.path == req) {
                        Command::new("open")
                            .args(["-R", &app.path])
                            .status()
                            .map(|s| s.success())
                            .unwrap_or(false)
                    } else {
                        Command::new("open")
                            .arg("/Applications")
                            .status()
                            .map(|s| s.success())
                            .unwrap_or(false)
                    }
                } else {
                    Command::new("open")
                        .arg("/Applications")
                        .status()
                        .map(|s| s.success())
                        .unwrap_or(false)
                };
                Ok(json!({ "opened": opened, "platform": "macos" }))
            }
            #[cfg(target_os = "windows")]
            {
                let _ = target;
                let opened = Command::new("cmd")
                    .args(["/C", "start", "", "ms-settings:appsfeatures"])
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false);
                Ok(json!({ "opened": opened, "platform": "windows" }))
            }
            #[cfg(all(unix, not(target_os = "macos")))]
            {
                let _ = target;
                Ok(json!({ "opened": false, "platform": "linux" }))
            }
        }
        "open_browser_extensions" | "open_browser_passwords" => {
            let browser_id = target
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "navigateur manquant".to_string())?;
            let spec = BROWSER_SPECS
                .iter()
                .find(|s| s.id == browser_id)
                .ok_or_else(|| format!("navigateur non pris en charge : {browser_id}"))?;
            let url = if clean_action == "open_browser_extensions" {
                spec.extensions_url
            } else {
                spec.passwords_url
            };
            let copied = copy_to_clipboard(url);
            let opened = launch_browser(spec.id);
            Ok(json!({
                "opened": opened,
                "browser": spec.name,
                "url": url,
                "copied": copied,
            }))
        }
        _ => Err(format!("action non prise en charge : {clean_action}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_active_and_disabled_competing_extensions_and_builtin_state() {
        let prefs = json!({
            "credentials_enable_service": true,
            "extensions": {
                "settings": {
                    "aeblfdkhhhdcdjpifhhbdiojplfjncoa": { "state": 1 },
                    "nngceckbapebfimnlniiiahkandclblb": { "state": 0 },
                    "gajcngihmjpnklfjmgmjbokbdiklmhih": { "state": 1 }
                }
            }
        });
        let audit = inspect_chromium_preferences_json(&prefs, "Default", None);
        assert_eq!(audit.built_in_password_manager_enabled, Some(true));
        assert!(audit.localvault_installed);
        assert_eq!(audit.competing.len(), 2);

        let onepass = audit.competing.iter().find(|e| e.id == "1password").unwrap();
        assert!(onepass.enabled);
        assert_eq!(onepass.profile, "Default");

        let bw = audit.competing.iter().find(|e| e.id == "bitwarden").unwrap();
        assert!(!bw.enabled);
    }

    #[test]
    fn detects_localvault_by_manifest_name_when_installed_from_chrome_web_store() {
        let prefs = json!({
            "credentials_enable_service": false,
            "extensions": {
                "settings": {
                    "abcdefghijklmnopabcdefghijklmnop": {
                        "state": 1,
                        "manifest": { "name": "LocalVault" }
                    }
                }
            }
        });
        let audit = inspect_chromium_preferences_json(&prefs, "Profile 1", None);
        assert_eq!(audit.built_in_password_manager_enabled, Some(false));
        assert!(audit.localvault_installed);
        assert!(audit.competing.is_empty());
    }

    #[test]
    fn rejects_unknown_action_and_unknown_browser() {
        assert!(open_target("rm_rf", None).is_err());
        assert!(open_target("open_browser_extensions", Some("unknown_browser")).is_err());
    }
}
