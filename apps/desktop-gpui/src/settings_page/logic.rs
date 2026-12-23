//! What the settings show from the backend's answers, and the rules of their forms, kept apart
//! from the drawing so they can be tested without a window. Copied from the shipped app's
//! `app.js` (`evaluatePasswordStrength()`, `detectSecurityPreset()`, `formatUnix()`…).

use chrono::{DateTime, Datelike, TimeZone, Timelike};
use serde_json::{Value, json};

use crate::settings::Settings;

/// How strong a password looks: its name, how much of the bar it fills and the bar's colour.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Strength {
    pub label: &'static str,
    pub ratio: f32,
    pub color: u32,
    /// "Bon" or "Fort": the only levels a password of an account may have.
    pub good: bool,
}

/// `evaluatePasswordStrength()`: one point for each of 8, 12 and 16 characters, both cases, a
/// digit and a symbol.
pub fn password_strength(password: &str) -> Option<Strength> {
    if password.is_empty() {
        return None;
    }
    let length = password.chars().count();
    let both_cases = password.chars().any(|c| c.is_ascii_lowercase()) && password.chars().any(|c| c.is_ascii_uppercase());
    let score = [
        length >= 8,
        length >= 12,
        length >= 16,
        both_cases,
        password.chars().any(|c| c.is_ascii_digit()),
        password.chars().any(|c| !c.is_ascii_alphanumeric()),
    ]
    .into_iter()
    .filter(|met| *met)
    .count();
    Some(match score {
        5.. => Strength { label: "Fort", ratio: 1., color: 0x34c759, good: true },
        4 => Strength { label: "Bon", ratio: 0.78, color: 0x30b0c7, good: true },
        3 => Strength { label: "Moyen", ratio: 0.52, color: 0xf59e0b, good: false },
        _ => Strength { label: "Faible", ratio: 0.25, color: 0xd93025, good: false },
    })
}

/// `isSolidMasterPassword()`: twelve characters at least, and "Bon" or "Fort".
pub fn is_solid_master_password(password: &str) -> bool {
    password.chars().count() >= 12 && password_strength(password).is_some_and(|strength| strength.good)
}

/// The four criteria under the bar, each with whether the password meets it.
pub fn password_criteria(password: &str) -> [(&'static str, bool); 4] {
    [
        ("12+ caractères", password.chars().count() >= 12),
        (
            "Maj. & min.",
            password.chars().any(|c| c.is_ascii_lowercase()) && password.chars().any(|c| c.is_ascii_uppercase()),
        ),
        ("Chiffre", password.chars().any(|c| c.is_ascii_digit())),
        ("Symbole", password.chars().any(|c| !c.is_ascii_alphanumeric())),
    ]
}

/// The digits of what was typed in a code field: "123 456" is the code 123456.
pub fn digits(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).collect()
}

/// What stops the change of password, in the words of the shipped form. `None`: it can be sent.
pub fn password_change_problem(new: &str, confirm: &str, needs_code: bool, code: &str) -> Option<&'static str> {
    if !is_solid_master_password(new) {
        return Some("Choisissez un nouveau mot de passe solide (12+ caractères, niveau Bon ou Fort).");
    }
    if new != confirm {
        return Some("Les deux nouveaux mots de passe doivent être identiques.");
    }
    if needs_code && digits(code).len() != 6 {
        return Some("Saisissez le code 2FA à 6 chiffres de votre application d'authentification.");
    }
    None
}

/// What stops the linking of an authenticator app.
pub fn totp_setup_problem(password: &str, replacing: bool, current_code: &str, new_code: &str) -> Option<&'static str> {
    if password.is_empty() {
        return Some("Saisissez votre mot de passe actuel.");
    }
    if replacing && digits(current_code).len() != 6 {
        return Some("Saisissez le code à 6 chiffres de l'ancienne application.");
    }
    if digits(new_code).len() != 6 {
        return Some("Saisissez le code à 6 chiffres affiché dans votre application d'authentification.");
    }
    None
}

/// What stops the making or the revoking of the recovery key.
pub fn kit_problem(password: &str, needs_code: bool, code: &str) -> Option<&'static str> {
    if password.is_empty() {
        return Some("Saisissez votre mot de passe actuel.");
    }
    if needs_code && digits(code).len() != 6 {
        return Some("Saisissez le code 2FA à 6 chiffres.");
    }
    None
}

/// One of the three ready-made sets of unlocking rules.
pub struct Preset {
    pub label: &'static str,
    pub description: &'static str,
    pub mac_password: bool,
    pub device: &'static str,
    pub days: u64,
    pub lock_on_sleep: bool,
    pub minutes: u64,
}

pub const PRESETS: [Preset; 3] = [
    Preset {
        label: "Pratique",
        description: "Touch ID ou mot de passe Mac toujours actif, sans verrouillage automatique.",
        mac_password: true,
        device: "always",
        days: 0,
        lock_on_sleep: false,
        minutes: 0,
    },
    Preset {
        label: "Équilibré",
        description: "Touch ID actif, verrouillage en veille et après 10 min, mot de passe toutes les 2 semaines.",
        mac_password: true,
        device: "always",
        days: 14,
        lock_on_sleep: true,
        minutes: 10,
    },
    Preset {
        label: "Sécurité maximale",
        description: "Touch ID après saisie initiale, verrouillage en veille et après 5 min, mot de passe chaque jour.",
        mac_password: false,
        device: "after_master",
        days: 1,
        lock_on_sleep: true,
        minutes: 5,
    },
];

impl Preset {
    /// The settings this preset writes: all of them ask for Touch ID.
    pub fn values(&self) -> Value {
        json!({
            "unlock_with_touch_id": true,
            "unlock_with_mac_password": self.mac_password,
            "unlock_with_device": self.device,
            "require_master_password_days": self.days,
            "lock_on_sleep_or_screen_lock": self.lock_on_sleep,
            "auto_lock_minutes": self.minutes,
        })
    }
}

/// `detectSecurityPreset()`: the name of the preset the settings match, or "Personnalisé".
pub fn detect_security_preset(settings: &Value) -> &'static str {
    PRESETS
        .iter()
        .find(|preset| {
            preset.values().as_object().is_some_and(|fields| fields.iter().all(|(key, value)| &settings[key.as_str()] == value))
        })
        .map_or("Personnalisé", |preset| preset.label)
}

/// The settings with several of them changed at once. Like [`super::changed`], a name the
/// settings do not have or a value of another kind is refused.
pub fn merged(mut current: Value, patch: &Value) -> Result<Settings, String> {
    let fields = current.as_object_mut().ok_or("réglages illisibles")?;
    for (key, value) in patch.as_object().ok_or("modification illisible")? {
        let old = fields.get(key).ok_or_else(|| format!("réglage inconnu : {key}"))?;
        // Merge a switch into the latest saved list inside the serialized save, so
        // quickly changing two different shortcuts never loses the first one.
        if key == "sidebar_categories" && let Some(changes) = value.as_object() {
            let mut keys: Vec<String> = serde_json::from_value(old.clone()).map_err(|err| err.to_string())?;
            for (name, enabled) in changes {
                if !crate::templates::ALL.into_iter().any(|kind| kind.key() == name) {
                    return Err(crate::language::tr("Unknown sidebar category.").into());
                }
                keys.retain(|entry| entry != name);
                if enabled.as_bool().ok_or(crate::language::tr("Invalid shortcut setting."))? {
                    keys.push(name.clone());
                }
            }
            fields.insert(key.clone(), Value::from(keys));
            continue;
        }
        if std::mem::discriminant(old) != std::mem::discriminant(value) {
            return Err(format!("valeur refusée pour le réglage {key}"));
        }
        fields.insert(key.clone(), value.clone());
    }
    serde_json::from_value(current).map_err(|err| format!("réglages illisibles : {err}"))
}

/// What the backend's `status` tells of the account this window has open.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct AccountState {
    pub email: String,
    pub has_totp_guard: bool,
    pub has_recovery_code: bool,
    /// A password is remembered for Touch ID.
    pub touch_id: bool,
    pub sync_folder: String,
}

pub fn account_state(status: &Value, account_id: &str) -> AccountState {
    let Some(account) = status["accounts"].as_array().and_then(|accounts| accounts.iter().find(|account| account["id"] == account_id))
    else {
        return AccountState::default();
    };
    AccountState {
        email: account["email"].as_str().unwrap_or_default().to_string(),
        has_totp_guard: account["has_totp_guard"].as_bool().unwrap_or(false),
        has_recovery_code: account["has_recovery_code"].as_bool().unwrap_or(false),
        touch_id: account["touch_id"].as_bool().unwrap_or(false),
        sync_folder: account["sync_folder_path"].as_str().unwrap_or_default().trim().to_string(),
    }
}

/// `getBiometricUi()`: whether this computer reads fingerprints, and how it names that.
pub fn biometric(status: &Value) -> (bool, String, String) {
    (
        status["biometric_supported"].as_bool().unwrap_or(true),
        status["biometric_label"].as_str().unwrap_or("Touch ID sur ce Mac").to_string(),
        status["biometric_short_label"].as_str().unwrap_or("Touch ID").to_string(),
    )
}

/// A whole number as French writes it: thousands apart by a narrow space.
pub fn french_count(number: u64) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push('\u{202f}');
        }
        out.push(digit);
    }
    out
}

/// `formatBytes()`.
pub fn format_bytes(bytes: u64) -> String {
    if bytes == 0 {
        return "0 o".into();
    }
    if bytes < 1024 * 1024 {
        return format!("{} Ko", ((bytes as f64 / 1024.).round() as u64).max(1));
    }
    format!("{:.1} Mo", bytes as f64 / (1024. * 1024.))
}

fn moment<Tz: TimeZone>(seconds: u64, zone: &Tz) -> Option<DateTime<Tz>> {
    zone.timestamp_opt(i64::try_from(seconds).ok()?, 0).single()
}

/// `formatUnix()`: day, month, hour and minute, or "jamais".
pub fn format_unix<Tz: TimeZone>(seconds: u64, zone: &Tz) -> String {
    match moment(seconds, zone).filter(|_| seconds != 0) {
        Some(at) => format!("{:02}/{:02} {:02}:{:02}", at.day(), at.month(), at.hour(), at.minute()),
        None => "jamais".into(),
    }
}

const MONTHS: [&str; 12] =
    ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."];

/// `formatRelativeFrench()`: how long ago, then the date once a day has passed.
pub fn format_relative<Tz: TimeZone>(seconds: u64, now: u64, zone: &Tz) -> String {
    if seconds == 0 {
        return "Jamais".into();
    }
    let ago = now.saturating_sub(seconds);
    match ago {
        0..60 => "À l'instant".into(),
        60..3600 => format!("Il y a {} min", ago / 60),
        3600..86400 => format!("Il y a {} h", ago / 3600),
        _ => match moment(seconds, zone) {
            Some(at) => {
                format!("{:02} {} à {:02}:{:02}", at.day(), MONTHS[at.month0() as usize], at.hour(), at.minute())
            }
            None => "Jamais".into(),
        },
    }
}

/// The banner of the backup pane: whether a copy exists outside this computer, and its two lines.
pub fn backup_banner(info: &Value) -> (bool, &'static str, String) {
    let count = |name: &str| info[name].as_array().map_or(0, Vec::len);
    if info["protected"].as_bool().unwrap_or(false) {
        (
            true,
            "Protection anti-vol active",
            format!(
                "{} snapshot(s) .lvbk · {} proche(s) gardien(s) · Kit de récupération {}",
                count("snapshots"),
                count("guardians"),
                if info["has_recovery_code"].as_bool().unwrap_or(false) { "prêt" } else { "non créé" },
            ),
        )
    } else {
        (
            false,
            "Aucune sauvegarde hors appareil configurée",
            "En cas de vol de tous vos appareils, choisissez iCloud Drive / Google Drive / clé USB ci-dessous.".into(),
        )
    }
}

/// The snapshots of the backup folder: the name of each file, then its size and its date.
pub fn snapshot_rows<Tz: TimeZone>(info: &Value, zone: &Tz) -> Vec<(String, String)> {
    info["snapshots"]
        .as_array()
        .map(|snapshots| {
            snapshots
                .iter()
                .map(|snapshot| {
                    (
                        snapshot["filename"].as_str().unwrap_or("localvault.lvbk").to_string(),
                        format!(
                            "{} · {}",
                            format_bytes(snapshot["size_bytes"].as_u64().unwrap_or(0)),
                            format_unix(snapshot["modified_unix"].as_u64().unwrap_or(0), zone),
                        ),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A folder a cloud service keeps on this computer, as `detect_cloud_folders` lists them.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct CloudFolder {
    pub label: String,
    pub root: String,
    /// The backup folder is inside this one.
    pub current: bool,
}

fn inside(folder: &str, root: &str) -> bool {
    let (folder, root) = (folder.trim_end_matches('/'), root.trim_end_matches('/'));
    !folder.is_empty() && !root.is_empty() && (folder == root || folder.starts_with(&format!("{root}/")))
}

pub fn cloud_folders(answer: &Value, current: &str) -> Vec<CloudFolder> {
    let text = |value: &Value| value.as_str().unwrap_or_default().trim().to_string();
    answer["providers"]
        .as_array()
        .map(|providers| {
            providers
                .iter()
                .filter_map(|provider| {
                    let root = Some(text(&provider["root"])).filter(|root| !root.is_empty()).unwrap_or_else(|| text(&provider["path"]));
                    let label = text(&provider["label"]);
                    (!root.is_empty() && !label.is_empty()).then(|| CloudFolder {
                        current: inside(current, &root) || (!current.is_empty() && current == text(&provider["path"])),
                        label,
                        root,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The three files the data can leave in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ExportFormat {
    Lvbk,
    Cxf,
    Csv,
}

impl ExportFormat {
    pub const ALL: [ExportFormat; 3] = [ExportFormat::Lvbk, ExportFormat::Cxf, ExportFormat::Csv];

    pub fn title(self) -> &'static str {
        match self {
            ExportFormat::Lvbk => "Sauvegarde chiffrée LocalVault (.lvbk) · Recommandé",
            ExportFormat::Cxf => "Export portable FIDO CXF (.cxf) avec clés d'accès",
            ExportFormat::Csv => "Tableau CSV (.csv)",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            ExportFormat::Lvbk => {
                "Conserve tous vos coffres, clés d'accès (passkeys), pièces jointes, codes 2FA et champs personnalisés, chiffrés avec Argon2id + XChaCha20-Poly1305."
            }
            ExportFormat::Cxf => {
                "Format standard FIDO Credential Exchange v1.0 : inclut vos clés d'accès (passkeys), mots de passe, codes 2FA, notes et coffres."
            }
            ExportFormat::Csv => {
                "Format lisible par les tableurs et gestionnaires sans CXF (sans clés d'accès ni pièces jointes)."
            }
        }
    }

    /// What a file that is not encrypted exposes.
    pub fn warning(self) -> Option<&'static str> {
        match self {
            ExportFormat::Lvbk => None,
            ExportFormat::Cxf => Some(
                "Attention : un fichier .cxf contient vos clés d'accès (clés privées), mots de passe et codes 2FA en clair, sans chiffrement. Stockez-le en lieu sûr et supprimez-le (Corbeille vidée) après transfert.",
            ),
            ExportFormat::Csv => Some(
                "Attention : un fichier CSV contient vos mots de passe en clair, sans chiffrement. Stockez-le en lieu sûr et supprimez-le (Corbeille vidée) dès qu'il n'est plus nécessaire.",
            ),
        }
    }

    pub fn button(self) -> &'static str {
        match self {
            ExportFormat::Lvbk => "Exporter en .lvbk…",
            ExportFormat::Cxf => "Exporter en .cxf…",
            ExportFormat::Csv => "Exporter en .csv…",
        }
    }
}

/// An export that reached the disk: where, and the sentence that tells what it holds.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Exported {
    pub path: String,
    pub summary: String,
}

/// Reads the answer of an export. `None`: the person closed the panel without choosing a file.
pub fn exported(format: ExportFormat, answer: &Value) -> Option<Exported> {
    if answer["cancelled"].as_bool().unwrap_or(false) {
        return None;
    }
    let count = answer["count"].as_u64().unwrap_or(0);
    let summary = match format {
        ExportFormat::Cxf => format!(
            "{count} élément(s) et {} clé(s) d'accès exporté(s) au format FIDO CXF.",
            answer["passkeys_count"].as_u64().unwrap_or(0)
        ),
        ExportFormat::Csv if count > 0 => format!("{count} élément(s) exporté(s) avec succès."),
        _ => "Votre sauvegarde chiffrée a été enregistrée avec succès.".into(),
    };
    Some(Exported { path: answer["path"].as_str().unwrap_or_default().to_string(), summary })
}

/// `mcpConfigSnippet()`: what a client pastes in its `mcp.json`.
pub fn mcp_config_snippet(status: &Value) -> String {
    let command = status["mcp_path"].as_str().filter(|path| !path.is_empty()).unwrap_or("/Applications/LocalVault.app/Contents/MacOS/vault-mcp");
    let config = json!({ "mcpServers": { "localvault": { "command": command } } });
    // A value made of maps and strings always writes.
    serde_json::to_string_pretty(&config).unwrap_or_default()
}

/// The two commands the terminal page shows, for the `vault-cli` of this install.
pub fn cli_commands(status: &Value) -> (String, String) {
    let cli = status["cli_path"].as_str().filter(|path| !path.is_empty()).unwrap_or("localvault");
    (format!("{cli} list --path coffre.vault --vault Personnel"), format!("{cli} gen-password --length 20"))
}

/// A vault the agents may be let into while LocalVault is locked.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct AgentVault {
    pub id: String,
    pub name: String,
    pub open: bool,
}

/// The vaults of the open account that can stay readable by agents: not the personal one, and
/// only those agents have access to. `open` tells which ones the settings keep open today.
pub fn agent_vaults(vaults: &Value, account_id: &str, settings: &Value) -> Vec<AgentVault> {
    let kept: Vec<&str> = settings["agent_open_vaults"]
        .as_array()
        .map(|entries| entries.iter().filter(|entry| entry["account_id"] == account_id).filter_map(|entry| entry["vault_id"].as_str()).collect())
        .unwrap_or_default();
    vaults
        .as_array()
        .map(|vaults| {
            vaults
                .iter()
                .filter(|vault| vault["account_id"] == account_id && matches!(vault["kind"].as_str(), Some("shared" | "imported")))
                .filter(|vault| vault["access"]["agents"].as_str().is_some_and(|agents| matches!(agents, "read" | "write")))
                .filter_map(|vault| {
                    let id = vault["id"].as_str()?.to_string();
                    Some(AgentVault { open: kept.contains(&id.as_str()), name: vault["name"].as_str()?.to_string(), id })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The size of the interface after one step, kept between 80 and 130 %.
pub fn zoom_step(current: u64, up: bool) -> u64 {
    let next = if up { current.saturating_add(10) } else { current.saturating_sub(10) };
    next.clamp(80, 130)
}

/// `copiedToast()`: what was copied, and when the clipboard forgets it.
pub fn copied_toast(label: &str, settings: &Value) -> String {
    let seconds = settings["clipboard_clear_seconds"].as_u64().unwrap_or(90);
    if settings["clipboard_clear_enabled"].as_bool().unwrap_or(true) && seconds > 0 {
        format!("{label} copié · effacé dans {seconds} s.")
    } else {
        format!("{label} copié.")
    }
}

/// The first characters of a key that waits for an approval, as the shipped banner shows it.
pub fn pending_host_label(key: &str) -> String {
    format!("Client local (Chrome ou MCP) en attente d'autorisation : {}…", key.chars().take(16).collect::<String>())
}

#[cfg(test)]
mod tests {
    // Named one by one: the interface kit exports a `test` attribute of its own.
    use super::{
        AccountState, ExportFormat, PRESETS, account_state, agent_vaults, backup_banner, cli_commands, cloud_folders, copied_toast,
        detect_security_preset, digits, exported, format_bytes, format_relative, format_unix, french_count,
        is_solid_master_password, kit_problem, mcp_config_snippet, merged, password_change_problem,
        password_criteria, password_strength, pending_host_label, snapshot_rows, totp_setup_problem, zoom_step,
    };
    use crate::settings::Settings;
    use chrono::Utc;
    use serde_json::json;

    #[test]
    fn a_password_is_solid_from_twelve_characters_and_the_level_bon() {
        assert_eq!(password_strength(""), None);
        assert_eq!(password_strength("abc").unwrap().label, "Faible");
        // 8 and 12 characters, a digit: three points.
        assert_eq!(password_strength("abcdefghijk1").unwrap().label, "Moyen");
        assert_eq!(password_strength("Abcdefghijk1").unwrap().label, "Bon");
        assert_eq!(password_strength("Abcdefghijk1!").unwrap().label, "Fort");
        assert!(!is_solid_master_password("abcdefghijk1"));
        assert!(is_solid_master_password("Abcdefghijk1"));
        // Strong by its signs, but too short for an account.
        assert_eq!(password_strength("Ab1!efgh").unwrap().label, "Bon");
        assert!(!is_solid_master_password("Ab1!efgh"));
        assert_eq!(password_criteria("Abcdefghijk1").map(|(_, met)| met), [true, true, true, false]);
    }

    #[test]
    fn the_forms_of_the_account_say_what_is_missing_in_the_order_of_their_fields() {
        assert_eq!(digits("123 456"), "123456");
        assert!(password_change_problem("court", "court", false, "").unwrap().contains("solide"));
        assert!(password_change_problem("Abcdefghijk1", "autre", false, "").unwrap().contains("identiques"));
        assert!(password_change_problem("Abcdefghijk1", "Abcdefghijk1", true, "12345").unwrap().contains("2FA"));
        assert_eq!(password_change_problem("Abcdefghijk1", "Abcdefghijk1", true, "123 456"), None);
        assert_eq!(password_change_problem("Abcdefghijk1", "Abcdefghijk1", false, ""), None);

        assert!(totp_setup_problem("", false, "", "123456").unwrap().contains("mot de passe"));
        assert!(totp_setup_problem("secret", true, "1", "123456").unwrap().contains("ancienne"));
        assert!(totp_setup_problem("secret", false, "", "12").unwrap().contains("6 chiffres"));
        assert_eq!(totp_setup_problem("secret", true, "654321", "123456"), None);

        assert!(kit_problem("", false, "").is_some());
        assert!(kit_problem("secret", true, "").is_some());
        assert_eq!(kit_problem("secret", false, ""), None);
    }

    #[test]
    fn a_preset_is_recognised_and_writes_only_settings_that_exist() {
        let defaults = json!(Settings::default());
        for preset in &PRESETS {
            let applied = json!(merged(defaults.clone(), &preset.values()).unwrap());
            assert_eq!(detect_security_preset(&applied), preset.label);
        }
        let mut custom = json!(merged(defaults.clone(), &PRESETS[1].values()).unwrap());
        custom["auto_lock_minutes"] = json!(30);
        assert_eq!(detect_security_preset(&custom), "Personnalisé");
        assert!(merged(defaults.clone(), &json!({ "no_such_setting": true })).is_err());
        assert!(merged(defaults, &json!({ "auto_lock_minutes": "5" })).is_err());
    }

    #[test]
    fn the_state_of_the_open_account_is_read_from_its_own_line_of_the_status() {
        let status = json!({
            "biometric_supported": true,
            "accounts": [
                { "id": "primary", "email": "", "has_totp_guard": false, "has_recovery_code": false, "touch_id": true },
                { "id": "travail", "email": "camille@exemple.fr", "has_totp_guard": true, "has_recovery_code": true,
                  "touch_id": false, "sync_folder_path": " /Volumes/Cle/LocalVault " },
            ],
        });
        assert_eq!(
            account_state(&status, "travail"),
            AccountState {
                email: "camille@exemple.fr".into(),
                has_totp_guard: true,
                has_recovery_code: true,
                touch_id: false,
                sync_folder: "/Volumes/Cle/LocalVault".into(),
            }
        );
        assert!(account_state(&status, "primary").touch_id);
        // An account the backend does not list has nothing turned on.
        assert_eq!(account_state(&status, "inconnu"), AccountState::default());
    }

    #[test]
    fn sizes_dates_and_counts_read_like_the_shipped_app() {
        assert_eq!(format_bytes(0), "0 o");
        assert_eq!(format_bytes(300), "1 Ko");
        assert_eq!(format_bytes(20 * 1024), "20 Ko");
        assert_eq!(format_bytes(3 * 1024 * 1024 / 2), "1.5 Mo");
        assert_eq!(french_count(1654), "1\u{202f}654");
        assert_eq!(french_count(999), "999");
        assert_eq!(french_count(1_234_567), "1\u{202f}234\u{202f}567");
        // 14 December 2026, 09:05 UTC.
        let at = 1_797_239_100;
        assert_eq!(format_unix(at, &Utc), "14/12 09:05");
        assert_eq!(format_unix(0, &Utc), "jamais");
        assert_eq!(format_relative(0, at, &Utc), "Jamais");
        assert_eq!(format_relative(at - 30, at, &Utc), "À l'instant");
        assert_eq!(format_relative(at - 600, at, &Utc), "Il y a 10 min");
        assert_eq!(format_relative(at - 7200, at, &Utc), "Il y a 2 h");
        assert_eq!(format_relative(at, at + 3 * 86400, &Utc), "14 déc. à 09:05");
    }

    #[test]
    fn the_backup_banner_and_its_snapshots_follow_the_backend_answer() {
        let none = json!({ "protected": false, "snapshots": [], "guardians": [] });
        let (protected, title, _) = backup_banner(&none);
        assert!(!protected);
        assert_eq!(title, "Aucune sauvegarde hors appareil configurée");
        assert!(snapshot_rows(&none, &Utc).is_empty());

        let some = json!({
            "protected": true,
            "has_recovery_code": true,
            "guardians": [],
            "snapshots": [{ "filename": "localvault-1.lvbk", "size_bytes": 4096, "modified_unix": 1_797_239_100u64 }],
        });
        let (protected, title, line) = backup_banner(&some);
        assert!(protected);
        assert_eq!(title, "Protection anti-vol active");
        assert_eq!(line, "1 snapshot(s) .lvbk · 0 proche(s) gardien(s) · Kit de récupération prêt");
        assert_eq!(snapshot_rows(&some, &Utc), [("localvault-1.lvbk".to_string(), "4 Ko · 14/12 09:05".to_string())]);
    }

    #[test]
    fn a_cloud_folder_is_current_when_the_backup_folder_is_inside_it() {
        let answer = json!({ "providers": [
            { "label": "iCloud Drive", "root": "/Users/camille/iCloud", "path": "/Users/camille/iCloud/LocalVault/Sync" },
            { "label": "Dropbox", "root": "/Users/camille/Dropbox/", "path": "/Users/camille/Dropbox/LocalVault" },
            { "label": "", "root": "/tmp" },
        ] });
        let found = cloud_folders(&answer, "/Users/camille/iCloud/LocalVault/Sync");
        assert_eq!(found.len(), 2);
        assert!(found[0].current && !found[1].current);
        // A folder whose name only starts the same is not inside.
        assert!(!cloud_folders(&answer, "/Users/camille/iCloud2")[0].current);
        assert!(cloud_folders(&answer, "").iter().all(|folder| !folder.current));
    }

    #[test]
    fn an_export_tells_what_it_wrote_or_that_it_was_given_up() {
        assert_eq!(exported(ExportFormat::Csv, &json!({ "cancelled": true })), None);
        let csv = exported(ExportFormat::Csv, &json!({ "path": "/tmp/a.csv", "count": 12 })).unwrap();
        assert_eq!((csv.path.as_str(), csv.summary.as_str()), ("/tmp/a.csv", "12 élément(s) exporté(s) avec succès."));
        let cxf = exported(ExportFormat::Cxf, &json!({ "path": "/tmp/a.cxf", "count": 12, "passkeys_count": 2 })).unwrap();
        assert_eq!(cxf.summary, "12 élément(s) et 2 clé(s) d'accès exporté(s) au format FIDO CXF.");
        let lvbk = exported(ExportFormat::Lvbk, &json!({ "path": "/tmp/a.lvbk" })).unwrap();
        assert_eq!(lvbk.summary, "Votre sauvegarde chiffrée a été enregistrée avec succès.");
        // Only the files that are not encrypted carry a warning.
        assert_eq!(ExportFormat::ALL.map(|format| format.warning().is_some()), [false, true, true]);
    }

    #[test]
    fn the_developer_texts_name_the_programs_of_this_install() {
        let status = json!({ "mcp_path": "/opt/lv/vault-mcp", "cli_path": "/opt/lv/vault-cli" });
        let snippet: serde_json::Value = serde_json::from_str(&mcp_config_snippet(&status)).unwrap();
        assert_eq!(snippet["mcpServers"]["localvault"]["command"], "/opt/lv/vault-mcp");
        assert_eq!(cli_commands(&status).0, "/opt/lv/vault-cli list --path coffre.vault --vault Personnel");
        let bare: serde_json::Value = serde_json::from_str(&mcp_config_snippet(&json!({}))).unwrap();
        assert_eq!(bare["mcpServers"]["localvault"]["command"], "/Applications/LocalVault.app/Contents/MacOS/vault-mcp");
        assert_eq!(cli_commands(&json!({})).1, "localvault gen-password --length 20");
        assert_eq!(copied_toast("Clé 2FA", &json!({ "clipboard_clear_seconds": 30 })), "Clé 2FA copié · effacé dans 30 s.");
        assert_eq!(copied_toast("Clé 2FA", &json!({ "clipboard_clear_enabled": false })), "Clé 2FA copié.");
        assert_eq!(
            pending_host_label("0123456789abcdef0123"),
            "Client local (Chrome ou MCP) en attente d'autorisation : 0123456789abcdef…"
        );
    }

    #[test]
    fn only_shared_vaults_open_to_agents_can_stay_readable_while_locked() {
        let vaults = json!([
            { "id": "a", "name": "Personnel", "kind": "personal", "account_id": "primary", "access": { "agents": "read" } },
            { "id": "b", "name": "Agents", "kind": "shared", "account_id": "primary", "access": { "agents": "read" } },
            { "id": "c", "name": "Famille", "kind": "shared", "account_id": "primary", "access": { "agents": "none" } },
            { "id": "d", "name": "Ailleurs", "kind": "shared", "account_id": "travail", "access": { "agents": "write" } },
        ]);
        let settings = json!({ "agent_open_vaults": [{ "account_id": "primary", "vault_id": "b", "vault_name": "Agents" }] });
        let found = agent_vaults(&vaults, "primary", &settings);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].id.as_str(), found[0].name.as_str(), found[0].open), ("b", "Agents", true));
        assert!(!agent_vaults(&vaults, "travail", &settings)[0].open);
        let other = json!({ "agent_open_vaults": [{ "account_id": "other", "vault_id": "b" }] });
        assert!(!agent_vaults(&vaults, "primary", &other)[0].open);
    }

    #[test]
    fn the_zoom_moves_by_ten_between_80_and_130() {
        assert_eq!(zoom_step(100, true), 110);
        assert_eq!(zoom_step(130, true), 130);
        assert_eq!(zoom_step(80, false), 80);
        assert_eq!(zoom_step(100, false), 90);
    }
}
