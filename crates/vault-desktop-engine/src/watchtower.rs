//! Opt-in Watchtower network helpers:
//! - HIBP Pwned Passwords Range API (k-anonymity, Add-Padding: true)
//! - Optional 2FA Directory v4 TOTP refresh (MIT License, 2factorauth)

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use std::time::Duration;

use uuid::Uuid;
use vault_core::{
    TFA_DIRECTORY_TOTP_URL, hibp_prefix_and_suffix, parse_hibp_range_response,
    parse_tfa_directory_v4_totp_json,
};
use vault_native_host::localvault_dir;
use zeroize::Zeroizing;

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
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
        .user_agent(USER_AGENT)
        .build()
        .map_err(|e| format!("client HTTP : {e}"))
}

/// These are the only public data sources. No value from a vault or a
/// downloaded document is interpolated into a directory request.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Directory {
    Totp,
    Passkeys,
    Incidents,
}

pub async fn download_directory(source: Directory) -> Result<String, String> {
    let (url, limit) = match source {
        Directory::Totp => (TFA_DIRECTORY_TOTP_URL, 4_000_000),
        Directory::Passkeys => (
            "https://passkeys-api.2fa.directory/v1/supported.json",
            4_000_000,
        ),
        Directory::Incidents => ("https://haveibeenpwned.com/api/v3/breaches", 12_000_000),
    };
    limited_text(build_http_client()?.get(url), limit).await
}

async fn limited_text(request: reqwest::RequestBuilder, limit: usize) -> Result<String, String> {
    // reqwest errors may contain the request URL, including a hash prefix.
    let mut response = request.send().await.map_err(|_| "service inaccessible")?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(format!("HTTP {}", response.status().as_u16()));
    }
    if response
        .content_length()
        .is_some_and(|size| size > limit as u64)
    {
        return Err("réponse trop volumineuse".into());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "réponse interrompue")? {
        if chunk.len() > limit - bytes.len() {
            return Err("réponse trop volumineuse".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    String::from_utf8(bytes).map_err(|_| "réponse invalide".into())
}

pub async fn refresh_tfa_directory_overlay() -> Result<HashMap<String, String>, String> {
    let body = download_directory(Directory::Totp).await?;
    let mut map = parse_tfa_directory_v4_totp_json(&body).map_err(|_| "annuaire invalide")?;
    for value in map.values_mut() {
        value.clear();
    }
    save_tfa_overlay(&map)?;
    Ok(map)
}

/// Constructed locally from complete, saved passwords only. Never serialize
/// this type. Only the prefix can enter an HTTP request.
#[derive(Default)]
pub struct PasswordRanges(HashMap<String, Vec<(Uuid, Zeroizing<String>)>>);

impl PasswordRanges {
    pub fn add(&mut self, id: Uuid, password: &str) {
        if !password.is_empty() {
            let (prefix, suffix) = hibp_prefix_and_suffix(password);
            self.0
                .entry(prefix)
                .or_default()
                .push((id, Zeroizing::new(suffix)));
        }
    }

    pub async fn check(self) -> Result<HashMap<Uuid, u64>, String> {
        let mut hits = HashMap::new();
        if self.0.is_empty() {
            return Ok(hits);
        }
        let client = build_http_client()?;
        // Dropping the operation (lock, opt-out or error) aborts all workers.
        let mut tasks = tokio::task::JoinSet::new();
        for (prefix, entries) in self.0 {
            if tasks.len() == MAX_CONCURRENT_HIBP_REQUESTS {
                hits.extend(
                    tasks
                        .join_next()
                        .await
                        .unwrap()
                        .map_err(|_| "vérification interrompue")??,
                );
            }
            let client = client.clone();
            tasks.spawn(async move {
                let request = client
                    .get(format!("{HIBP_RANGE_BASE}{prefix}"))
                    .header("Add-Padding", "true");
                let body = limited_text(request, 2_000_000).await?;
                validate_range(&body)?;
                Ok::<Vec<(Uuid, u64)>, String>(
                    entries
                        .into_iter()
                        .filter_map(|(id, suffix)| {
                            parse_hibp_range_response(&body, &suffix).map(|count| (id, count))
                        })
                        .collect(),
                )
            });
        }
        while let Some(result) = tasks.join_next().await {
            hits.extend(result.map_err(|_| "vérification interrompue")??);
        }
        Ok(hits)
    }
}

fn validate_range(body: &str) -> Result<(), String> {
    let mut count = 0;
    for line in body.lines() {
        let Some((hash, frequency)) = line.split_once(':') else {
            return Err("réponse invalide".into());
        };
        if hash.len() != 35
            || !hash.bytes().all(|c| c.is_ascii_hexdigit())
            || frequency.parse::<u64>().is_err()
        {
            return Err("réponse invalide".into());
        }
        count += 1;
    }
    if count < 800 {
        return Err("réponse incomplète".into());
    }
    Ok(())
}

pub async fn check_passwords_hibp(
    items: Vec<(Uuid, String)>,
) -> Result<HashMap<Uuid, u64>, String> {
    let mut ranges = PasswordRanges::default();
    for (id, secret) in items {
        ranges.add(id, &Zeroizing::new(secret));
    }
    ranges.check().await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn padded_range_must_be_complete_and_well_formed() {
        let line = format!("{}:0\r\n", "A".repeat(35));
        assert!(validate_range(&line.repeat(800)).is_ok());
        assert!(validate_range(&line.repeat(799)).is_err());
        assert!(validate_range(&("wrong:0\n".to_owned() + &line.repeat(810))).is_err());
        assert!(validate_range("").is_err());
        let mut ranges = PasswordRanges::default();
        for secret in ["", "sample", "sample"] {
            ranges.add(Uuid::new_v4(), secret);
        }
        assert_eq!(ranges.0.len(), 1);
        assert!(
            ranges
                .0
                .iter()
                .all(|(p, group)| p.len() == 5 && group.len() == 2)
        );
    }
}
