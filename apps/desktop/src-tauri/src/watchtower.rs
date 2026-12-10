//! Opt-in Watchtower network helpers:
//! - HIBP Pwned Passwords Range API (k-anonymity, Add-Padding: true, zero password leakage)
//! - Optional 2FA Directory v4 TOTP refresh (MIT License, 2factorauth)

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Semaphore;
use uuid::Uuid;
use vault_core::{
    TFA_DIRECTORY_TOTP_URL, hibp_prefix_and_suffix, parse_hibp_range_response,
    parse_tfa_directory_v4_totp_json,
};
use vault_native_host::localvault_dir;

const USER_AGENT: &str = "LocalVault-Desktop/0.1";
const HIBP_RANGE_BASE: &str = "https://api.pwnedpasswords.com/range/";
const MAX_CONCURRENT_HIBP_REQUESTS: usize = 6;

pub fn overlay_path() -> PathBuf {
    localvault_dir().join("tfa_directory_overlay.json")
}

pub fn load_tfa_overlay() -> Option<HashMap<String, String>> {
    let raw = fs::read_to_string(overlay_path()).ok()?;
    let parsed: HashMap<String, String> = serde_json::from_str(&raw).ok()?;
    (!parsed.is_empty()).then_some(parsed)
}

fn save_tfa_overlay(map: &HashMap<String, String>) -> Result<(), String> {
    let path = overlay_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("dossier données : {e}"))?;
    }
    let bytes = serde_json::to_vec(map).map_err(|e| format!("sérialisation 2FA : {e}"))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, bytes).map_err(|e| format!("écriture annuaire 2FA : {e}"))?;
    fs::rename(&tmp, &path).map_err(|e| format!("enregistrement annuaire 2FA : {e}"))?;
    Ok(())
}

fn build_http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent(USER_AGENT)
        .build()
        .map_err(|e| format!("client HTTP : {e}"))
}

pub async fn refresh_tfa_directory_overlay() -> Result<HashMap<String, String>, String> {
    let client = build_http_client()?;
    let resp = client
        .get(TFA_DIRECTORY_TOTP_URL)
        .send()
        .await
        .map_err(|e| format!("impossible de joindre 2FA Directory : {e}"))?;
    if !resp.status().is_success() {
        return Err(format!(
            "2FA Directory a répondu HTTP {}",
            resp.status().as_u16()
        ));
    }
    let body = resp
        .text()
        .await
        .map_err(|e| format!("lecture réponse 2FA Directory : {e}"))?;
    let map = parse_tfa_directory_v4_totp_json(&body).map_err(|e| e.to_string())?;
    save_tfa_overlay(&map)?;
    Ok(map)
}

/// Check passwords against Have I Been Pwned Pwned Passwords Range API using strict k-anonymity.
/// Only the first 5 uppercase hex chars of each local SHA-1 digest are sent (with `Add-Padding: true`).
pub async fn check_passwords_hibp(
    items: Vec<(Uuid, String)>,
) -> Result<HashMap<Uuid, u64>, String> {
    if items.is_empty() {
        return Ok(HashMap::new());
    }

    // Group items by 5-char SHA-1 prefix so each prefix is queried at most once.
    let mut by_prefix: HashMap<String, Vec<(Uuid, String)>> = HashMap::new();
    for (id, password) in items {
        if password.is_empty() {
            continue;
        }
        let (prefix, suffix) = hibp_prefix_and_suffix(&password);
        by_prefix.entry(prefix).or_default().push((id, suffix));
    }

    if by_prefix.is_empty() {
        return Ok(HashMap::new());
    }

    let client = build_http_client()?;
    let semaphore = Arc::new(Semaphore::new(MAX_CONCURRENT_HIBP_REQUESTS));
    let mut handles = Vec::with_capacity(by_prefix.len());

    for (prefix, entries) in by_prefix {
        let client = client.clone();
        let sem = Arc::clone(&semaphore);
        handles.push(tokio::spawn(async move {
            let _permit = sem
                .acquire_owned()
                .await
                .map_err(|_| "interruption interne".to_string())?;
            let url = format!("{HIBP_RANGE_BASE}{prefix}");
            let resp = client
                .get(&url)
                .header("Add-Padding", "true")
                .send()
                .await
                .map_err(|e| format!("impossible de joindre Have I Been Pwned : {e}"))?;
            if !resp.status().is_success() {
                return Err(format!(
                    "Have I Been Pwned a répondu HTTP {}",
                    resp.status().as_u16()
                ));
            }
            let body = resp
                .text()
                .await
                .map_err(|e| format!("lecture réponse Have I Been Pwned : {e}"))?;
            let mut found = Vec::new();
            for (item_id, suffix) in entries {
                if let Some(count) = parse_hibp_range_response(&body, &suffix) {
                    found.push((item_id, count));
                }
            }
            Ok::<Vec<(Uuid, u64)>, String>(found)
        }));
    }

    let mut breached = HashMap::new();
    let mut first_err: Option<String> = None;
    for handle in handles {
        match handle.await {
            Ok(Ok(hits)) => {
                for (item_id, count) in hits {
                    breached.insert(item_id, count);
                }
            }
            Ok(Err(err)) => {
                if first_err.is_none() {
                    first_err = Some(err);
                }
            }
            Err(_) => {
                if first_err.is_none() {
                    first_err = Some("erreur de tâche pendant la vérification HIBP".into());
                }
            }
        }
    }

    if let Some(err) = first_err {
        return Err(err);
    }

    Ok(breached)
}
