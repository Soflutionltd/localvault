//! Local Watchtower security audit engine + HIBP k-anonymity helpers (shared by Desktop & Mobile).

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::model::{Item, ItemKind};
use crate::tfa_directory::lookup_tfa_support;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertSeverity {
    Notice,
    Warning,
    Critical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecurityAlertKind {
    BreachedPassword,
    WeakPassword,
    ReusedPassword,
    InsecureHttp,
    TwoFaAvailable,
    AccountNoTotp,
    AccountNoRecoveryKit,
}

impl SecurityAlertKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BreachedPassword => "breached_password",
            Self::WeakPassword => "weak_password",
            Self::ReusedPassword => "reused_password",
            Self::InsecureHttp => "insecure_http",
            Self::TwoFaAvailable => "two_fa_available",
            Self::AccountNoTotp => "account_no_totp",
            Self::AccountNoRecoveryKit => "account_no_recovery_kit",
        }
    }

    pub fn alert_key(self, target_id: &str) -> String {
        format!("{}:{}", self.as_str(), target_id)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecurityAlert {
    pub key: String,
    pub kind: SecurityAlertKind,
    pub severity: AlertSeverity,
    pub item_id: Option<String>,
    pub vault_id: Option<String>,
    pub account_id: Option<String>,
    pub title: String,
    pub detail: String,
    pub action_url: Option<String>,
    pub count: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecurityAlertCounts {
    pub total: u32,
    pub critical: u32,
    pub warning: u32,
    pub notice: u32,
    pub breached: u32,
    pub weak: u32,
    pub reused: u32,
    pub two_fa_available: u32,
    pub insecure_http: u32,
    pub account: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecurityAuditReport {
    pub total_logins: u32,
    pub score: u32,
    pub alerts: Vec<SecurityAlert>,
    pub dismissed_count: u32,
    pub counts: SecurityAlertCounts,
    pub weak_ids: Vec<String>,
    pub reused_ids: Vec<String>,
    pub no_totp_ids: Vec<String>,
    pub two_fa_available_ids: Vec<String>,
    pub breached_ids: Vec<String>,
    pub insecure_http_ids: Vec<String>,
    pub item_severities: HashMap<String, AlertSeverity>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityEvent {
    pub id: i64,
    pub created_at: u64,
    pub kind: String,
    pub title: String,
    pub detail: String,
    pub item_id: Option<String>,
    pub vault_id: Option<String>,
}

pub fn is_very_weak_password(pw: &str) -> bool {
    let len = pw.chars().count();
    if len < 8 {
        return true;
    }
    let lower = pw.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "password"
            | "12345678"
            | "123456789"
            | "1234567890"
            | "qwerty123"
            | "azerty123"
            | "motdepasse"
            | "admin123"
            | "welcome1"
    )
}

pub fn is_weak_password(pw: &str) -> bool {
    let len = pw.chars().count();
    if len < 10 {
        return true;
    }
    let has_lower = pw.chars().any(|c| c.is_ascii_lowercase());
    let has_upper = pw.chars().any(|c| c.is_ascii_uppercase());
    let has_digit = pw.chars().any(|c| c.is_ascii_digit());
    let has_sym = pw.chars().any(|c| !c.is_alphanumeric());
    let classes = [has_lower, has_upper, has_digit, has_sym]
        .into_iter()
        .filter(|b| *b)
        .count();
    if len < 12 { classes < 3 } else { classes < 2 }
}

/// Detect public `http://` login URLs while ignoring local/private network addresses.
pub fn is_insecure_http_url(raw_url: &str) -> bool {
    let trimmed = raw_url.trim();
    if !trimmed.to_ascii_lowercase().starts_with("http://") {
        return false;
    }
    let Ok(parsed) = url::Url::parse(trimmed) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let lower = host.to_ascii_lowercase();
    if lower == "localhost"
        || lower.ends_with(".local")
        || lower.ends_with(".localhost")
        || lower.ends_with(".internal")
        || lower == "::1"
        || lower == "[::1]"
    {
        return false;
    }
    if let Ok(ip) = lower.parse::<std::net::Ipv4Addr>()
        && (ip.is_loopback() || ip.is_private() || ip.is_link_local())
    {
        return false;
    }
    true
}

/// Compute uppercase SHA-1 hex digest for HIBP Pwned Passwords k-anonymity range lookup.
/// Only the first 5 hex characters are ever sent to `api.pwnedpasswords.com/range/{prefix}`.
pub fn sha1_hex_upper(secret: &str) -> String {
    let mut hasher = sha1_smol::Sha1::new();
    hasher.update(secret.as_bytes());
    let bytes = hasher.digest().bytes();
    hex::encode_upper(bytes)
}

pub fn hibp_prefix_and_suffix(secret: &str) -> (String, String) {
    let full = zeroize::Zeroizing::new(sha1_hex_upper(secret));
    let (prefix, suffix) = full.split_at(5);
    (prefix.to_string(), suffix.to_string())
}

/// Parse an HIBP `/range/{prefix}` response body (`SUFFIX:COUNT` lines, including `Add-Padding` zero-count lines).
pub fn parse_hibp_range_response(body: &str, suffix_upper: &str) -> Option<u64> {
    for line in body.lines() {
        let trimmed = line.trim();
        let Some((suffix, count_str)) = trimmed.split_once(':') else {
            continue;
        };
        if suffix.eq_ignore_ascii_case(suffix_upper) {
            let count = count_str.trim().parse::<u64>().ok()?;
            return (count > 0).then_some(count);
        }
    }
    None
}

fn push_severity(map: &mut HashMap<String, AlertSeverity>, item_id: &str, sev: AlertSeverity) {
    map.entry(item_id.to_string())
        .and_modify(|existing| {
            if sev > *existing {
                *existing = sev;
            }
        })
        .or_insert(sev);
}

/// Run a full local Watchtower audit across active items.
pub fn audit_items(
    items: &[Item],
    breached_counts: &HashMap<Uuid, u64>,
    tfa_overlay: Option<&HashMap<String, String>>,
    dismissed_keys: &HashSet<String>,
) -> SecurityAuditReport {
    let mut pw_groups: HashMap<&str, Vec<&Item>> = HashMap::new();
    let mut total_logins = 0u32;

    let mut weak_ids = Vec::new();
    let mut no_totp_ids = Vec::new();
    let mut two_fa_available_ids = Vec::new();
    let mut breached_ids = Vec::new();
    let mut insecure_http_ids = Vec::new();

    let mut alerts = Vec::new();
    let mut dismissed_count = 0u32;
    let mut item_severities: HashMap<String, AlertSeverity> = HashMap::new();

    let active_items: Vec<&Item> = items
        .iter()
        .filter(|it| !it.archived && !it.deleted)
        .collect();

    for item in &active_items {
        if item.kind != ItemKind::Login && item.password.is_empty() {
            continue;
        }
        total_logins += 1;
        let item_id_str = item.id.to_string();
        let vault_id_str = item.vault_id.to_string();
        let display_title = if item.title.trim().is_empty() {
            "Élément sans titre".to_string()
        } else {
            item.title.trim().to_string()
        };

        // 1. Breached password (from opt-in HIBP check)
        if let Some(&breach_count) = breached_counts.get(&item.id)
            && breach_count > 0
        {
            breached_ids.push(item_id_str.clone());
            let key = SecurityAlertKind::BreachedPassword.alert_key(&item_id_str);
            if dismissed_keys.contains(&key) {
                dismissed_count += 1;
            } else {
                push_severity(&mut item_severities, &item_id_str, AlertSeverity::Critical);
                alerts.push(SecurityAlert {
                    key,
                    kind: SecurityAlertKind::BreachedPassword,
                    severity: AlertSeverity::Critical,
                    item_id: Some(item_id_str.clone()),
                    vault_id: Some(vault_id_str.clone()),
                    account_id: None,
                    title: display_title.clone(),
                    detail: format!(
                        "Mot de passe exposé dans {} fuite{} de données connue{}. Changez-le immédiatement.",
                        breach_count,
                        if breach_count > 1 { "s" } else { "" },
                        if breach_count > 1 { "s" } else { "" },
                    ),
                    action_url: item.urls.first().cloned(),
                    count: Some(breach_count),
                });
            }
        }

        // 2. Weak password
        let pw = item.password.as_str();
        if !pw.is_empty() {
            pw_groups.entry(pw).or_default().push(item);
            if is_weak_password(pw) {
                weak_ids.push(item_id_str.clone());
                let key = SecurityAlertKind::WeakPassword.alert_key(&item_id_str);
                if dismissed_keys.contains(&key) {
                    dismissed_count += 1;
                } else {
                    let sev = if is_very_weak_password(pw) {
                        AlertSeverity::Critical
                    } else {
                        AlertSeverity::Warning
                    };
                    push_severity(&mut item_severities, &item_id_str, sev);
                    alerts.push(SecurityAlert {
                        key,
                        kind: SecurityAlertKind::WeakPassword,
                        severity: sev,
                        item_id: Some(item_id_str.clone()),
                        vault_id: Some(vault_id_str.clone()),
                        account_id: None,
                        title: display_title.clone(),
                        detail: if sev == AlertSeverity::Critical {
                            "Mot de passe très faible (trop court ou courant). Remplacez-le par un mot de passe généré.".to_string()
                        } else {
                            "Mot de passe peu robuste. Utilisez au moins 12 caractères variés.".to_string()
                        },
                        action_url: None,
                        count: None,
                    });
                }
            }
        }

        // 3. Insecure HTTP URL
        if item.kind == ItemKind::Login
            && let Some(http_url) = item.urls.iter().find(|u| is_insecure_http_url(u))
        {
            insecure_http_ids.push(item_id_str.clone());
            let key = SecurityAlertKind::InsecureHttp.alert_key(&item_id_str);
            if dismissed_keys.contains(&key) {
                dismissed_count += 1;
            } else {
                push_severity(&mut item_severities, &item_id_str, AlertSeverity::Warning);
                alerts.push(SecurityAlert {
                    key,
                    kind: SecurityAlertKind::InsecureHttp,
                    severity: AlertSeverity::Warning,
                    item_id: Some(item_id_str.clone()),
                    vault_id: Some(vault_id_str.clone()),
                    account_id: None,
                    title: display_title.clone(),
                    detail: format!(
                        "Adresse non chiffrée ({http_url}). Passez en HTTPS si le site le prend en charge."
                    ),
                    action_url: None,
                    count: None,
                });
            }
        }

        // 4. Missing 2FA on a 2FA-capable site (ignore if TOTP or Passkey already configured)
        if item.kind == ItemKind::Login && item.totp_uri.is_none() {
            no_totp_ids.push(item_id_str.clone());
            if item.passkeys.is_empty() {
                let matched_tfa = item
                    .urls
                    .iter()
                    .find_map(|u| lookup_tfa_support(u, tfa_overlay));
                if let Some(hit) = matched_tfa {
                    two_fa_available_ids.push(item_id_str.clone());
                    let key = SecurityAlertKind::TwoFaAvailable.alert_key(&item_id_str);
                    if dismissed_keys.contains(&key) {
                        dismissed_count += 1;
                    } else {
                        push_severity(&mut item_severities, &item_id_str, AlertSeverity::Notice);
                        alerts.push(SecurityAlert {
                            key,
                            kind: SecurityAlertKind::TwoFaAvailable,
                            severity: AlertSeverity::Notice,
                            item_id: Some(item_id_str.clone()),
                            vault_id: Some(vault_id_str.clone()),
                            account_id: None,
                            title: display_title,
                            detail: format!(
                                "{} accepte la double authentification (2FA). Activez-la pour sécuriser ce compte.",
                                hit.domain
                            ),
                            action_url: hit.documentation_url,
                            count: None,
                        });
                    }
                }
            }
        }
    }

    // 5. Reused passwords
    let mut reused_ids = Vec::new();
    for group in pw_groups.values() {
        if group.len() < 2 {
            continue;
        }
        let reuse_count = group.len() as u64;
        for item in group {
            let item_id_str = item.id.to_string();
            reused_ids.push(item_id_str.clone());
            let key = SecurityAlertKind::ReusedPassword.alert_key(&item_id_str);
            if dismissed_keys.contains(&key) {
                dismissed_count += 1;
            } else {
                let display_title = if item.title.trim().is_empty() {
                    "Élément sans titre".to_string()
                } else {
                    item.title.trim().to_string()
                };
                push_severity(&mut item_severities, &item_id_str, AlertSeverity::Warning);
                alerts.push(SecurityAlert {
                    key,
                    kind: SecurityAlertKind::ReusedPassword,
                    severity: AlertSeverity::Warning,
                    item_id: Some(item_id_str),
                    vault_id: Some(item.vault_id.to_string()),
                    account_id: None,
                    title: display_title,
                    detail: format!(
                        "Mot de passe réutilisé sur {reuse_count} sites. Utilisez un mot de passe unique pour chaque compte."
                    ),
                    action_url: None,
                    count: Some(reuse_count),
                });
            }
        }
    }
    reused_ids.sort();
    reused_ids.dedup();

    // Sort alerts: Critical first, then Warning, then Notice, then alphabetically by title
    alerts.sort_by(|a, b| {
        b.severity
            .cmp(&a.severity)
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
    });

    let counts = compute_alert_counts(&alerts);
    let score = compute_security_score(
        total_logins,
        breached_ids.len() as u32,
        weak_ids.len() as u32,
        reused_ids.len() as u32,
        two_fa_available_ids.len() as u32,
    );

    SecurityAuditReport {
        total_logins,
        score,
        alerts,
        dismissed_count,
        counts,
        weak_ids,
        reused_ids,
        no_totp_ids,
        two_fa_available_ids,
        breached_ids,
        insecure_http_ids,
        item_severities,
    }
}

pub fn compute_alert_counts(alerts: &[SecurityAlert]) -> SecurityAlertCounts {
    let mut counts = SecurityAlertCounts {
        total: alerts.len() as u32,
        ..SecurityAlertCounts::default()
    };
    for alert in alerts {
        match alert.severity {
            AlertSeverity::Critical => counts.critical += 1,
            AlertSeverity::Warning => counts.warning += 1,
            AlertSeverity::Notice => counts.notice += 1,
        }
        match alert.kind {
            SecurityAlertKind::BreachedPassword => counts.breached += 1,
            SecurityAlertKind::WeakPassword => counts.weak += 1,
            SecurityAlertKind::ReusedPassword => counts.reused += 1,
            SecurityAlertKind::TwoFaAvailable => counts.two_fa_available += 1,
            SecurityAlertKind::InsecureHttp => counts.insecure_http += 1,
            SecurityAlertKind::AccountNoTotp | SecurityAlertKind::AccountNoRecoveryKit => {
                counts.account += 1;
            }
        }
    }
    counts
}

pub fn compute_security_score(
    total_logins: u32,
    breached: u32,
    weak: u32,
    reused: u32,
    two_fa_available: u32,
) -> u32 {
    if total_logins == 0 {
        return 100;
    }
    let breach_pen = (breached * 60).min(60);
    let weak_pen = (weak * 35) / total_logins;
    let reuse_pen = (reused * 35) / total_logins;
    let tfa_pen = (two_fa_available * 20) / total_logins;
    100u32.saturating_sub(breach_pen + weak_pen + reuse_pen + tfa_pen)
}
