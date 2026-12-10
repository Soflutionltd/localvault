//! Embedded 2FA Directory TOTP lookup (100% offline by default, optional overlay refresh).
//! Data sourced from 2FA Directory by 2factorauth (MIT License): https://2fa.directory

use std::collections::HashMap;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Error, Result};
use crate::model::normalize_host;

pub const TFA_DIRECTORY_ATTRIBUTION: &str =
    "Data sourced from 2FA Directory by 2factorauth (MIT License).";
pub const TFA_DIRECTORY_TOTP_URL: &str = "https://api.2fa.directory/v4/totp.json";

const BUNDLED_TFA_JSON: &str = include_str!("../data/tfa_directory.json");

static BUNDLED_MAP: OnceLock<HashMap<String, String>> = OnceLock::new();

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TfaDirectoryMatch {
    pub domain: String,
    pub documentation_url: Option<String>,
}

fn bundled_map() -> &'static HashMap<String, String> {
    BUNDLED_MAP.get_or_init(|| serde_json::from_str(BUNDLED_TFA_JSON).unwrap_or_default())
}

pub fn bundled_domain_count() -> usize {
    bundled_map().len()
}

/// Well-known aliases whose canonical TOTP entry lives on a sister domain in 2FA Directory.
fn domain_alias(domain: &str) -> Option<&'static str> {
    match domain {
        "google.com" | "accounts.google.com" | "mail.google.com" => Some("gmail.com"),
        "ovhcloud.com" => Some("ovh.com"),
        "live.com" | "microsoft.com" | "office.com" | "login.live.com" => Some("outlook.com"),
        "meta.com" => Some("facebook.com"),
        "amzn.to" => Some("amazon.com"),
        _ => None,
    }
}

fn is_public_suffix_only(host: &str) -> bool {
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() < 2 {
        return true;
    }
    if parts.len() == 2 {
        matches!(
            (parts[0], parts[1]),
            ("co" | "org" | "gov" | "ac" | "com" | "net" | "edu", "uk" | "jp" | "au" | "nz" | "br" | "in" | "fr")
        )
    } else {
        false
    }
}

fn lookup_exact(
    candidate: &str,
    overlay: Option<&HashMap<String, String>>,
) -> Option<TfaDirectoryMatch> {
    if let Some(map) = overlay
        && let Some(doc) = map.get(candidate)
    {
        return Some(TfaDirectoryMatch {
            domain: candidate.to_string(),
            documentation_url: (!doc.is_empty()).then(|| doc.clone()),
        });
    }
    bundled_map().get(candidate).map(|doc| TfaDirectoryMatch {
        domain: candidate.to_string(),
        documentation_url: (!doc.is_empty()).then(|| doc.clone()),
    })
}

/// Check whether a URL or host supports RFC-6238 TOTP according to 2FA Directory.
pub fn lookup_tfa_support(
    url_or_host: &str,
    overlay: Option<&HashMap<String, String>>,
) -> Option<TfaDirectoryMatch> {
    let raw = normalize_host(url_or_host)?;
    let host = raw.strip_prefix("www.").unwrap_or(&raw);
    if host.is_empty() || !host.contains('.') {
        return None;
    }

    // 1. Exact host match (handles subdomains like aws.amazon.com, drive.google.com).
    if let Some(hit) = lookup_exact(host, overlay) {
        return Some(hit);
    }
    if let Some(alias) = domain_alias(host)
        && let Some(hit) = lookup_exact(alias, overlay)
    {
        return Some(hit);
    }

    // 2. Walk up parent domains (e.g., dashboard.stripe.com -> stripe.com).
    let mut current = host;
    while let Some((_, parent)) = current.split_once('.') {
        if is_public_suffix_only(parent) {
            break;
        }
        if let Some(hit) = lookup_exact(parent, overlay) {
            return Some(hit);
        }
        if let Some(alias) = domain_alias(parent)
            && let Some(hit) = lookup_exact(alias, overlay)
        {
            return Some(hit);
        }
        current = parent;
    }

    None
}

/// Parse a fresh `https://api.2fa.directory/v4/totp.json` response into a compact
/// `domain -> documentation_url` overlay map.
pub fn parse_tfa_directory_v4_totp_json(raw: &str) -> Result<HashMap<String, String>> {
    let parsed: Value = serde_json::from_str(raw)
        .map_err(|e| Error::Message(format!("2fa directory json: {e}")))?;
    let Some(obj) = parsed.as_object() else {
        return Err(Error::Message(
            "2fa directory root must be an object".into(),
        ));
    };
    let mut out = HashMap::with_capacity(obj.len());
    for (domain, entry) in obj {
        let clean_domain = domain.trim().to_ascii_lowercase();
        if clean_domain.is_empty() || !clean_domain.contains('.') {
            continue;
        }
        let Some(entry_obj) = entry.as_object() else {
            continue;
        };
        let supports_totp = entry_obj
            .get("methods")
            .and_then(Value::as_array)
            .is_some_and(|arr| arr.iter().any(|m| m.as_str() == Some("totp")));
        if !supports_totp {
            continue;
        }
        let doc = entry_obj
            .get("documentation")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|u| u.starts_with("https://") || u.starts_with("http://"))
            .unwrap_or("")
            .to_string();
        out.insert(clean_domain, doc);
    }
    if out.is_empty() {
        return Err(Error::Message(
            "2fa directory payload contained no entries".into(),
        ));
    }
    Ok(out)
}
