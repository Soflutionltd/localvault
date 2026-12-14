use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use sha2::{Digest, Sha256};
use vault_native_host::localvault_dir;

const MAX_ICON_BYTES: usize = 64 * 1024;
const MAX_BATCH_KEYS: usize = 500;

fn set_private_mode(path: &Path, mode: u32) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = fs::metadata(path) {
            let mut perms = meta.permissions();
            perms.set_mode(mode);
            let _ = fs::set_permissions(path, perms);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
    }
}

pub fn cache_dir() -> PathBuf {
    localvault_dir().join("favicons")
}

/// Normalize a URL or hostname into a lowercase host without leading `www.` or port.
pub fn normalize_host(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 512 {
        return None;
    }
    let without_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed);
    let authority = without_scheme.split(['/', '?', '#']).next()?.trim();
    if authority.is_empty() {
        return None;
    }
    let host_part = authority.rsplit('@').next().unwrap_or(authority);
    let host = if host_part.starts_with('[') {
        // IPv6 literal: skip caching favicons for raw IPv6 literals
        return None;
    } else {
        host_part.split(':').next().unwrap_or("")
    };
    let lower = host.trim().trim_end_matches('.').to_ascii_lowercase();
    let cleaned = lower.strip_prefix("www.").unwrap_or(&lower);
    if cleaned.is_empty() || cleaned.len() > 253 {
        return None;
    }
    if !cleaned
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '.' || ch == '-')
    {
        return None;
    }
    Some(cleaned.to_string())
}

fn detect_raster_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 8 && bytes[..8] == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
        return Some("image/png");
    }
    if bytes.len() >= 3 && bytes[..3] == [0xFF, 0xD8, 0xFF] {
        return Some("image/jpeg");
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    if bytes.len() >= 6 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
        return Some("image/gif");
    }
    if bytes.len() >= 4 && bytes[..4] == [0x00, 0x00, 0x01, 0x00] {
        return Some("image/x-icon");
    }
    None
}

fn key_path_in(dir: &Path, key: &str) -> PathBuf {
    let mut hasher = Sha256::new();
    hasher.update(key.as_bytes());
    let digest = hex::encode(hasher.finalize());
    dir.join(format!("{digest}.img"))
}

fn decode_icon_payload(input: &str) -> Result<(Vec<u8>, &'static str), String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("Icône vide.".into());
    }
    let b64_part = if let Some(rest) = trimmed.strip_prefix("data:") {
        let Some((header, data)) = rest.split_once(',') else {
            return Err("Format data URL invalide.".into());
        };
        if !header.to_ascii_lowercase().contains(";base64") {
            return Err("Encodage base64 requis pour les icônes.".into());
        }
        data.trim()
    } else {
        trimmed
    };
    if b64_part.len() > MAX_ICON_BYTES * 2 {
        return Err("Icône trop volumineuse (64 Ko maximum).".into());
    }
    let bytes = BASE64
        .decode(b64_part)
        .map_err(|_| "Données d'icône base64 invalides.".to_string())?;
    if bytes.is_empty() || bytes.len() > MAX_ICON_BYTES {
        return Err("Taille d'icône hors limite (64 Ko maximum).".into());
    }
    let mime = detect_raster_mime(&bytes)
        .ok_or_else(|| "Format d'image non pris en charge (PNG, JPEG, WebP, GIF ou ICO uniquement).".to_string())?;
    Ok((bytes, mime))
}

fn save_key_in(dir: &Path, key: &str, data_url: &str) -> Result<String, String> {
    let (bytes, mime) = decode_icon_payload(data_url)?;
    fs::create_dir_all(dir).map_err(|err| err.to_string())?;
    set_private_mode(dir, 0o700);

    let dest = key_path_in(dir, key);
    let tmp = dest.with_extension(format!("tmp.{}", uuid::Uuid::new_v4()));
    {
        let mut file = File::create(&tmp).map_err(|err| err.to_string())?;
        file.write_all(&bytes).map_err(|err| err.to_string())?;
        file.sync_all().map_err(|err| err.to_string())?;
    }
    set_private_mode(&tmp, 0o600);
    fs::rename(&tmp, &dest).map_err(|err| {
        let _ = fs::remove_file(&tmp);
        err.to_string()
    })?;
    set_private_mode(&dest, 0o600);

    Ok(format!("data:{mime};base64,{}", BASE64.encode(&bytes)))
}

fn load_key_in(dir: &Path, key: &str) -> Option<String> {
    let path = key_path_in(dir, key);
    let bytes = fs::read(path).ok()?;
    if bytes.is_empty() || bytes.len() > MAX_ICON_BYTES {
        return None;
    }
    let mime = detect_raster_mime(&bytes)?;
    Some(format!("data:{mime};base64,{}", BASE64.encode(&bytes)))
}

fn delete_key_in(dir: &Path, key: &str) -> Result<(), String> {
    let path = key_path_in(dir, key);
    if path.exists() {
        fs::remove_file(path).map_err(|err| err.to_string())?;
    }
    Ok(())
}

pub fn save_host_icon(raw_host_or_url: &str, data_url: &str) -> Result<(String, String), String> {
    let host = normalize_host(raw_host_or_url)
        .ok_or_else(|| "Nom de domaine invalide pour le cache de favicon.".to_string())?;
    let encoded = save_key_in(&cache_dir(), &format!("host:{host}"), data_url)?;
    Ok((host, encoded))
}

pub fn save_item_icon(item_id: &str, data_url: &str) -> Result<String, String> {
    let clean = item_id.trim();
    if clean.is_empty() || clean.len() > 128 {
        return Err("Identifiant de fiche invalide.".into());
    }
    save_key_in(&cache_dir(), &format!("item:{clean}"), data_url)
}

pub fn delete_host_icon(raw_host_or_url: &str) -> Result<(), String> {
    let Some(host) = normalize_host(raw_host_or_url) else {
        return Ok(());
    };
    delete_key_in(&cache_dir(), &format!("host:{host}"))
}

pub fn delete_item_icon(item_id: &str) -> Result<(), String> {
    let clean = item_id.trim();
    if clean.is_empty() {
        return Ok(());
    }
    delete_key_in(&cache_dir(), &format!("item:{clean}"))
}

pub fn load_icons_batch(
    hosts: &[String],
    item_ids: &[String],
) -> (HashMap<String, String>, HashMap<String, String>) {
    load_icons_batch_in(&cache_dir(), hosts, item_ids)
}

fn load_icons_batch_in(
    dir: &Path,
    hosts: &[String],
    item_ids: &[String],
) -> (HashMap<String, String>, HashMap<String, String>) {
    let mut by_host = HashMap::new();
    let mut seen_hosts = HashSet::new();
    for raw in hosts.iter().take(MAX_BATCH_KEYS) {
        let Some(host) = normalize_host(raw) else {
            continue;
        };
        if !seen_hosts.insert(host.clone()) {
            continue;
        }
        if let Some(data_url) = load_key_in(dir, &format!("host:{host}")) {
            by_host.insert(host, data_url);
        }
    }

    let mut by_item = HashMap::new();
    let mut seen_items = HashSet::new();
    for raw_id in item_ids.iter().take(MAX_BATCH_KEYS) {
        let id = raw_id.trim();
        if id.is_empty() || id.len() > 128 || !seen_items.insert(id.to_string()) {
            continue;
        }
        if let Some(data_url) = load_key_in(dir, &format!("item:{id}")) {
            by_item.insert(id.to_string(), data_url);
        }
    }

    (by_host, by_item)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TINY_PNG_B64: &str =
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";

    #[test]
    fn normalizes_urls_and_bare_hosts() {
        assert_eq!(
            normalize_host("https://WWW.LightFrame.example.workers.dev:443/login?a=1"),
            Some("lightframe.example.workers.dev".into())
        );
        assert_eq!(normalize_host("example.fr/dashboard"), Some("example.fr".into()));
        assert_eq!(normalize_host(""), None);
        assert_eq!(normalize_host("bad host with spaces"), None);
    }

    #[test]
    fn rejects_svg_and_oversized_payloads() {
        let svg = format!("data:image/svg+xml;base64,{}", BASE64.encode(b"<svg><script/></svg>"));
        assert!(decode_icon_payload(&svg).is_err());

        let huge = vec![0u8; MAX_ICON_BYTES + 10];
        let huge_b64 = BASE64.encode(huge);
        assert!(decode_icon_payload(&huge_b64).is_err());
    }

    #[test]
    fn saves_loads_and_deletes_with_opaque_hashed_filenames() {
        let dir = std::env::temp_dir().join(format!("lv-favicons-test-{}", uuid::Uuid::new_v4()));
        let data_url = format!("data:image/png;base64,{TINY_PNG_B64}");

        let host = normalize_host("https://lightframe.demo.workers.dev/").unwrap();
        let saved = save_key_in(&dir, &format!("host:{host}"), &data_url).expect("save png");
        assert!(saved.starts_with("data:image/png;base64,"));

        // Ensure plaintext domain does NOT appear in any filename on disk
        for entry in fs::read_dir(&dir).unwrap() {
            let name = entry.unwrap().file_name().to_string_lossy().to_string();
            assert!(!name.contains("lightframe"));
            assert!(!name.contains("workers"));
        }

        let (by_host, by_item) = load_icons_batch_in(
            &dir,
            &["https://lightframe.demo.workers.dev/settings".into()],
            &["item-1".into()],
        );
        assert_eq!(by_host.get("lightframe.demo.workers.dev"), Some(&saved));
        assert!(by_item.is_empty());

        save_key_in(&dir, "item:item-1", &data_url).expect("save item icon");
        let (_, by_item_after) = load_icons_batch_in(&dir, &[], &["item-1".into()]);
        assert_eq!(by_item_after.get("item-1"), Some(&saved));

        delete_key_in(&dir, "item:item-1").expect("delete item icon");
        let (_, by_item_deleted) = load_icons_batch_in(&dir, &[], &["item-1".into()]);
        assert!(by_item_deleted.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }
}
