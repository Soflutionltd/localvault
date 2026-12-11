use std::collections::HashSet;

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use url::Url;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::error::{Error, Result};
use crate::model::{Item, ItemDraft, ItemKind, normalize_host};
use crate::store::Store;
use crate::totp::{encode_base32, extract_totp_secret_normalized, totp_now};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GoogleAuthEntry {
    pub issuer: String,
    pub account: String,
    pub totp_uri: String,
    pub is_hotp: bool,
    pub digits: u8,
    pub algorithm: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GoogleAuthBatch {
    pub batch_size: i32,
    pub batch_index: i32,
    pub batch_id: i32,
    pub entries: Vec<GoogleAuthEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GoogleAuthMatch {
    pub issuer: String,
    pub account: String,
    pub totp_uri: String,
    pub is_hotp: bool,
    /// One of: "attach", "create", "skip_duplicate", "skip_has_totp", "unsupported_hotp"
    pub suggested_action: String,
    pub matched_item_id: Option<String>,
    pub matched_item_title: Option<String>,
    pub matched_item_username: Option<String>,
    pub matched_vault_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GoogleAuthDecision {
    /// One of: "attach", "replace", "create", "skip"
    pub action: String,
    pub target_item_id: Option<String>,
    pub vault_id: Option<String>,
    pub title: String,
    pub username: String,
    pub totp_uri: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct GoogleAuthImportReport {
    pub attached: u32,
    pub replaced: u32,
    pub created: u32,
    pub skipped: u32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct MoveTotpReport {
    pub moved_recovery_codes: bool,
}

/// Validates and normalizes a single-item 2FA QR payload (`otpauth://totp/...`, raw Base32,
/// or a single-entry `otpauth-migration://` QR). Rejects multi-account migration QRs with
/// a clear French message pointing to the bulk importer.
pub fn normalize_single_totp_qr(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(Error::Totp("QR code 2FA vide.".into()));
    }
    if trimmed
        .to_ascii_lowercase()
        .starts_with("otpauth-migration://")
    {
        let batch = parse_google_auth_qr(trimmed)?;
        let totp_entries: Vec<&GoogleAuthEntry> =
            batch.entries.iter().filter(|e| !e.is_hotp).collect();
        if totp_entries.len() == 1 && batch.batch_size <= 1 {
            return Ok(totp_entries[0].totp_uri.clone());
        }
        return Err(Error::Totp(format!(
            "Ce QR code contient {} compte(s) Google Authenticator. Utilisez Réglages > Avancé > Importer depuis Google Authenticator.",
            batch.entries.len()
        )));
    }
    if trimmed
        .to_ascii_lowercase()
        .starts_with("otpauth://hotp/")
    {
        return Err(Error::Totp(
            "Les codes à compteur (HOTP) ne sont pas pris en charge, seuls les codes temporaires (TOTP) le sont.".into(),
        ));
    }
    // Verify it produces a valid TOTP code right now.
    totp_now(trimmed)?;
    Ok(trimmed.to_string())
}

/// Parses a Google Authenticator export QR (`otpauth-migration://offline?data=...`)
/// or a single standard `otpauth://totp/...` URI into a batch of entries.
pub fn parse_google_auth_qr(raw: &str) -> Result<GoogleAuthBatch> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(Error::Totp("QR code vide.".into()));
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("otpauth://totp/") {
        let entry = parse_single_otpauth_entry(trimmed)?;
        return Ok(GoogleAuthBatch {
            batch_size: 1,
            batch_index: 0,
            batch_id: 0,
            entries: vec![entry],
        });
    }
    if !lower.starts_with("otpauth-migration://") {
        return Err(Error::Totp(
            "Ce QR code n'est pas un export Google Authenticator (otpauth-migration://).".into(),
        ));
    }

    let data_b64 = extract_migration_data_param(trimmed)?;
    let bytes = decode_migration_base64(&data_b64)?;
    decode_migration_payload(&bytes)
}

fn parse_single_otpauth_entry(uri: &str) -> Result<GoogleAuthEntry> {
    totp_now(uri)?;
    let safe = uri.replace(' ', "%20");
    let parsed = Url::parse(&safe).map_err(|_| Error::Totp("URI otpauth invalide.".into()))?;
    let raw_label = percent_decode(parsed.path().trim_start_matches('/'));
    let mut query_issuer = String::new();
    let mut digits: u8 = 6;
    let mut algorithm = "SHA1".to_string();
    for (k, v) in parsed.query_pairs() {
        match k.to_ascii_lowercase().as_str() {
            "issuer" => query_issuer = v.into_owned(),
            "digits" => {
                if let Ok(d) = v.trim().parse::<u8>()
                    && (4..=8).contains(&d)
                {
                    digits = d;
                }
            }
            "algorithm" => {
                algorithm = v.trim().to_ascii_uppercase();
            }
            _ => {}
        }
    }
    let (issuer, account) = split_issuer_and_account(&query_issuer, &raw_label);
    Ok(GoogleAuthEntry {
        issuer,
        account,
        totp_uri: uri.to_string(),
        is_hotp: false,
        digits,
        algorithm,
    })
}

fn extract_migration_data_param(raw: &str) -> Result<String> {
    let q_pos = raw
        .find('?')
        .ok_or_else(|| Error::Totp("Paramètre data manquant dans le QR Google Authenticator.".into()))?;
    let query = &raw[q_pos + 1..];
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=')
            && k.eq_ignore_ascii_case("data")
        {
            let decoded = percent_decode(v);
            if !decoded.trim().is_empty() {
                return Ok(decoded);
            }
        }
    }
    Err(Error::Totp(
        "Paramètre data vide dans le QR Google Authenticator.".into(),
    ))
}

fn decode_migration_base64(input: &str) -> Result<Vec<u8>> {
    // Some QR parsers turn unescaped `+` into spaces in query strings.
    let repaired: String = input
        .trim()
        .chars()
        .filter(|c| !matches!(*c, '\r' | '\n' | '\t'))
        .map(|c| if c == ' ' { '+' } else { c })
        .collect();

    for engine in [&STANDARD, &STANDARD_NO_PAD, &URL_SAFE, &URL_SAFE_NO_PAD] {
        if let Ok(bytes) = engine.decode(repaired.as_bytes())
            && !bytes.is_empty()
        {
            return Ok(bytes);
        }
    }
    // Retry after stripping padding characters in case padding length was off.
    let no_pad = repaired.trim_end_matches('=');
    for engine in [&STANDARD_NO_PAD, &URL_SAFE_NO_PAD] {
        if let Ok(bytes) = engine.decode(no_pad.as_bytes())
            && !bytes.is_empty()
        {
            return Ok(bytes);
        }
    }
    Err(Error::Totp(
        "Impossible de décoder les données du QR Google Authenticator.".into(),
    ))
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn percent_encode_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        let is_unreserved =
            byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b'_' | b'.' | b'~');
        if is_unreserved {
            out.push(*byte as char);
        } else {
            out.push_str(&format!("%{:02X}", byte));
        }
    }
    out
}

fn read_varint(buf: &[u8], pos: &mut usize) -> Result<u64> {
    let mut result: u64 = 0;
    let mut shift: u32 = 0;
    loop {
        if *pos >= buf.len() {
            return Err(Error::Totp("Flux protobuf Google Authenticator tronqué.".into()));
        }
        let byte = buf[*pos];
        *pos += 1;
        if shift >= 64 {
            return Err(Error::Totp("Entier protobuf invalide.".into()));
        }
        result |= u64::from(byte & 0x7f) << shift;
        if (byte & 0x80) == 0 {
            return Ok(result);
        }
        shift += 7;
    }
}

fn read_length_delimited<'a>(buf: &'a [u8], pos: &mut usize) -> Result<&'a [u8]> {
    let len = read_varint(buf, pos)? as usize;
    let end = pos
        .checked_add(len)
        .ok_or_else(|| Error::Totp("Longueur protobuf invalide.".into()))?;
    if end > buf.len() {
        return Err(Error::Totp("Bloc protobuf tronqué.".into()));
    }
    let slice = &buf[*pos..end];
    *pos = end;
    Ok(slice)
}

fn skip_field(buf: &[u8], pos: &mut usize, wire_type: u64) -> Result<()> {
    match wire_type {
        0 => {
            let _ = read_varint(buf, pos)?;
            Ok(())
        }
        1 => {
            if *pos + 8 > buf.len() {
                return Err(Error::Totp("Champ protobuf 64 bits tronqué.".into()));
            }
            *pos += 8;
            Ok(())
        }
        2 => {
            let _ = read_length_delimited(buf, pos)?;
            Ok(())
        }
        5 => {
            if *pos + 4 > buf.len() {
                return Err(Error::Totp("Champ protobuf 32 bits tronqué.".into()));
            }
            *pos += 4;
            Ok(())
        }
        _ => Err(Error::Totp("Type de champ protobuf inconnu.".into())),
    }
}

fn decode_migration_payload(buf: &[u8]) -> Result<GoogleAuthBatch> {
    let mut pos = 0usize;
    let mut entries = Vec::new();
    let mut batch_size: i32 = 1;
    let mut batch_index: i32 = 0;
    let mut batch_id: i32 = 0;

    while pos < buf.len() {
        let tag = read_varint(buf, &mut pos)?;
        let field_number = tag >> 3;
        let wire_type = tag & 0x7;
        match (field_number, wire_type) {
            (1, 2) => {
                let sub = read_length_delimited(buf, &mut pos)?;
                if let Some(entry) = decode_otp_parameters(sub)? {
                    entries.push(entry);
                }
            }
            (2, 0) => {
                let _version = read_varint(buf, &mut pos)?;
            }
            (3, 0) => {
                batch_size = (read_varint(buf, &mut pos)? as i32).max(1);
            }
            (4, 0) => {
                batch_index = read_varint(buf, &mut pos)? as i32;
            }
            (5, 0) => {
                batch_id = read_varint(buf, &mut pos)? as i32;
            }
            _ => skip_field(buf, &mut pos, wire_type)?,
        }
    }

    if entries.is_empty() {
        return Err(Error::Totp(
            "Aucun code 2FA trouvé dans ce QR Google Authenticator.".into(),
        ));
    }

    Ok(GoogleAuthBatch {
        batch_size,
        batch_index,
        batch_id,
        entries,
    })
}

fn decode_otp_parameters(buf: &[u8]) -> Result<Option<GoogleAuthEntry>> {
    let mut pos = 0usize;
    let mut secret_bytes = Zeroizing::new(Vec::<u8>::new());
    let mut raw_name = String::new();
    let mut raw_issuer = String::new();
    let mut algorithm_code: u64 = 1;
    let mut digits_code: u64 = 1;
    let mut otp_type_code: u64 = 2;

    while pos < buf.len() {
        let tag = read_varint(buf, &mut pos)?;
        let field_number = tag >> 3;
        let wire_type = tag & 0x7;
        match (field_number, wire_type) {
            (1, 2) => {
                let s = read_length_delimited(buf, &mut pos)?;
                secret_bytes = Zeroizing::new(s.to_vec());
            }
            (2, 2) => {
                let s = read_length_delimited(buf, &mut pos)?;
                raw_name = String::from_utf8_lossy(s).trim().to_string();
            }
            (3, 2) => {
                let s = read_length_delimited(buf, &mut pos)?;
                raw_issuer = String::from_utf8_lossy(s).trim().to_string();
            }
            (4, 0) => algorithm_code = read_varint(buf, &mut pos)?,
            (5, 0) => digits_code = read_varint(buf, &mut pos)?,
            (6, 0) => otp_type_code = read_varint(buf, &mut pos)?,
            (7, 0) => {
                let _counter = read_varint(buf, &mut pos)?;
            }
            _ => skip_field(buf, &mut pos, wire_type)?,
        }
    }

    if secret_bytes.is_empty() {
        return Ok(None);
    }

    let secret_b32 = Zeroizing::new(encode_base32(&secret_bytes));
    let (issuer, account) = split_issuer_and_account(&raw_issuer, &raw_name);
    let algorithm = match algorithm_code {
        2 => "SHA256",
        3 => "SHA512",
        4 => "MD5",
        _ => "SHA1",
    };
    let digits: u8 = match digits_code {
        2 => 8,
        _ => 6,
    };
    let is_hotp = otp_type_code == 1;

    let label = match (issuer.is_empty(), account.is_empty()) {
        (false, false) => format!(
            "{}:{}",
            percent_encode_component(&issuer),
            percent_encode_component(&account)
        ),
        (false, true) => percent_encode_component(&issuer),
        (true, false) => percent_encode_component(&account),
        (true, true) => "Compte".to_string(),
    };
    let scheme_kind = if is_hotp { "hotp" } else { "totp" };
    let mut uri = format!(
        "otpauth://{scheme_kind}/{label}?secret={}&algorithm={algorithm}&digits={digits}&period=30",
        secret_b32.as_str()
    );
    if !issuer.is_empty() {
        uri.push_str("&issuer=");
        uri.push_str(&percent_encode_component(&issuer));
    }

    if !is_hotp {
        totp_now(&uri)?;
    }

    Ok(Some(GoogleAuthEntry {
        issuer,
        account,
        totp_uri: uri,
        is_hotp,
        digits,
        algorithm: algorithm.to_string(),
    }))
}

fn split_issuer_and_account(raw_issuer: &str, raw_name: &str) -> (String, String) {
    let issuer_in = raw_issuer.trim();
    let name_in = raw_name.trim();

    if !issuer_in.is_empty() {
        if let Some((prefix, rest)) = name_in.split_once(':')
            && prefix.trim().eq_ignore_ascii_case(issuer_in)
        {
            return (issuer_in.to_string(), rest.trim().to_string());
        }
        return (issuer_in.to_string(), name_in.to_string());
    }

    if let Some((prefix, rest)) = name_in.split_once(':') {
        let p = prefix.trim();
        let r = rest.trim();
        if !p.is_empty() && !r.is_empty() {
            return (p.to_string(), r.to_string());
        }
    }

    if name_in.contains('@') {
        (String::new(), name_in.to_string())
    } else {
        (name_in.to_string(), String::new())
    }
}

fn normalize_service_token(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return String::new();
    }
    // Strip common domain suffixes if the issuer is a hostname like "github.com".
    let host_candidate = normalize_host(&trimmed);
    let base = if let Some(ref host) = host_candidate
        && !host.is_empty()
        && trimmed.contains('.')
        && !trimmed.contains(' ')
    {
        strip_public_tld(host)
    } else {
        trimmed
    };
    let mut cleaned: String = base
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    for suffix in ["account", "accounts", "login", "auth", "cloud", "com", "fr", "net", "org", "io"]
    {
        if cleaned.len() > suffix.len() + 2 && cleaned.ends_with(suffix) {
            cleaned.truncate(cleaned.len() - suffix.len());
            break;
        }
    }
    cleaned
}

fn strip_public_tld(host: &str) -> String {
    let parts: Vec<&str> = host.split('.').filter(|p| !p.is_empty()).collect();
    if parts.len() >= 2 {
        // Use the registrable label (e.g. "mail.google.com" -> "google", "github.com" -> "github").
        let candidate = parts[parts.len() - 2];
        if candidate.len() <= 3 && parts.len() >= 3 && matches!(candidate, "co" | "com" | "org" | "net" | "gov") {
            return parts[parts.len() - 3].to_string();
        }
        return candidate.to_string();
    }
    host.to_string()
}

fn service_matches_item(issuer_token: &str, item: &Item) -> bool {
    if issuer_token.len() < 2 {
        return false;
    }
    let title_token = normalize_service_token(&item.title);
    if !title_token.is_empty()
        && (title_token == issuer_token
            || (issuer_token.len() >= 3 && title_token.contains(issuer_token))
            || (title_token.len() >= 3 && issuer_token.contains(&title_token)))
    {
        return true;
    }
    for url in &item.urls {
        let Some(host) = normalize_host(url) else {
            continue;
        };
        if host.is_empty() {
            continue;
        }
        let host_base = normalize_service_token(&strip_public_tld(&host));
        if !host_base.is_empty()
            && (host_base == issuer_token
                || (issuer_token.len() >= 3 && host_base.contains(issuer_token))
                || (host_base.len() >= 3 && issuer_token.contains(&host_base)))
        {
            return true;
        }
    }
    false
}

fn username_match_score(account: &str, item_username: &str) -> u32 {
    let acc = account.trim().to_ascii_lowercase();
    let user = item_username.trim().to_ascii_lowercase();
    if acc.is_empty() || user.is_empty() {
        return 0;
    }
    if acc == user {
        return 50;
    }
    let acc_local = acc.split('@').next().unwrap_or("");
    let user_local = user.split('@').next().unwrap_or("");
    if !acc_local.is_empty() && acc_local == user_local && acc_local.len() >= 3 {
        return 25;
    }
    0
}

impl Store {
    /// Matches a list of Google Authenticator entries against all active items in this store
    /// without writing anything. Never attaches on email alone when the service differs.
    pub fn preview_google_auth_entries(
        &self,
        entries: &[GoogleAuthEntry],
    ) -> Result<Vec<GoogleAuthMatch>> {
        let items = self.list_all_items()?;
        let active_items: Vec<&Item> = items.iter().filter(|it| !it.deleted).collect();

        // Precompute normalized secrets of existing items for exact duplicate detection.
        let existing_secrets: Vec<(Option<String>, &Item)> = active_items
            .iter()
            .map(|it| {
                let secret = it
                    .totp_uri
                    .as_deref()
                    .and_then(|u| extract_totp_secret_normalized(u.as_str()));
                (secret, *it)
            })
            .collect();

        let mut seen_secrets_in_batch = HashSet::<String>::new();
        let mut matches = Vec::with_capacity(entries.len());

        for entry in entries {
            if entry.is_hotp {
                matches.push(GoogleAuthMatch {
                    issuer: entry.issuer.clone(),
                    account: entry.account.clone(),
                    totp_uri: entry.totp_uri.clone(),
                    is_hotp: true,
                    suggested_action: "unsupported_hotp".into(),
                    matched_item_id: None,
                    matched_item_title: None,
                    matched_item_username: None,
                    matched_vault_id: None,
                });
                continue;
            }

            let entry_secret = extract_totp_secret_normalized(&entry.totp_uri);

            // Deduplicate identical secrets within the scanned QR batches.
            if let Some(ref sec) = entry_secret {
                if !seen_secrets_in_batch.insert(sec.clone()) {
                    continue;
                }
                if let Some((_, dup_item)) = existing_secrets
                    .iter()
                    .find(|(s, _)| s.as_deref() == Some(sec.as_str()))
                {
                    matches.push(GoogleAuthMatch {
                        issuer: entry.issuer.clone(),
                        account: entry.account.clone(),
                        totp_uri: entry.totp_uri.clone(),
                        is_hotp: false,
                        suggested_action: "skip_duplicate".into(),
                        matched_item_id: Some(dup_item.id.to_string()),
                        matched_item_title: Some(dup_item.title.clone()),
                        matched_item_username: Some(dup_item.username.clone()),
                        matched_vault_id: Some(dup_item.vault_id.to_string()),
                    });
                    continue;
                }
            }

            let issuer_token = normalize_service_token(&entry.issuer);
            let mut best: Option<(u32, &Item)> = None;
            let mut service_only_matches: Vec<&Item> = Vec::new();

            for &item in &active_items {
                if item.kind != ItemKind::Login {
                    continue;
                }
                let svc = service_matches_item(&issuer_token, item);
                if !svc {
                    continue;
                }
                service_only_matches.push(item);
                let user_score = username_match_score(&entry.account, &item.username);
                if user_score > 0 {
                    // Strongly prefer items that do not already have a TOTP when scores tie.
                    let bonus = if item.totp_uri.is_none() { 5 } else { 0 };
                    let total = 50 + user_score + bonus;
                    if best.is_none_or(|(b, _)| total > b) {
                        best = Some((total, item));
                    }
                }
            }

            // If no username matched, only fall back to a service match when there is a single
            // unambiguous login for that service AND either side has no username.
            if best.is_none() && service_only_matches.len() == 1 {
                let solo = service_only_matches[0];
                if entry.account.trim().is_empty() || solo.username.trim().is_empty() {
                    best = Some((65, solo));
                }
            }

            if let Some((_, target)) = best {
                let action = if target.totp_uri.is_some() {
                    "skip_has_totp"
                } else {
                    "attach"
                };
                matches.push(GoogleAuthMatch {
                    issuer: entry.issuer.clone(),
                    account: entry.account.clone(),
                    totp_uri: entry.totp_uri.clone(),
                    is_hotp: false,
                    suggested_action: action.into(),
                    matched_item_id: Some(target.id.to_string()),
                    matched_item_title: Some(target.title.clone()),
                    matched_item_username: Some(target.username.clone()),
                    matched_vault_id: Some(target.vault_id.to_string()),
                });
            } else {
                matches.push(GoogleAuthMatch {
                    issuer: entry.issuer.clone(),
                    account: entry.account.clone(),
                    totp_uri: entry.totp_uri.clone(),
                    is_hotp: false,
                    suggested_action: "create".into(),
                    matched_item_id: None,
                    matched_item_title: None,
                    matched_item_username: None,
                    matched_vault_id: None,
                });
            }
        }

        Ok(matches)
    }

    /// Applies the user-confirmed Google Authenticator import decisions.
    pub fn apply_google_auth_import(
        &mut self,
        decisions: Vec<GoogleAuthDecision>,
        default_vault_id: Uuid,
    ) -> Result<GoogleAuthImportReport> {
        let mut report = GoogleAuthImportReport::default();

        for decision in decisions {
            let action = decision.action.trim();
            if action == "skip" || action.is_empty() {
                report.skipped += 1;
                continue;
            }
            let uri = decision.totp_uri.trim().to_string();
            if uri.is_empty() || totp_now(&uri).is_err() {
                report.skipped += 1;
                continue;
            }

            match action {
                "attach" | "replace" => {
                    let Some(raw_id) = decision.target_item_id.as_deref() else {
                        report.skipped += 1;
                        continue;
                    };
                    let target_id = Uuid::parse_str(raw_id)
                        .map_err(|_| Error::Message("Identifiant de fiche invalide.".into()))?;
                    let mut item = self.get_item(target_id)?;
                    if item.deleted {
                        report.skipped += 1;
                        continue;
                    }
                    self.ensure_can_write_vault(item.vault_id)?;
                    if item.totp_uri.is_some() && action == "attach" {
                        report.skipped += 1;
                        continue;
                    }
                    let was_replace = item.totp_uri.is_some();
                    item.totp_uri = Some(Zeroizing::new(uri));
                    if item.username.trim().is_empty() && !decision.username.trim().is_empty() {
                        item.username = decision.username.trim().to_string();
                    }
                    self.commit_updated_item(item)?;
                    if was_replace {
                        report.replaced += 1;
                    } else {
                        report.attached += 1;
                    }
                }
                "create" => {
                    let vault_id = match decision.vault_id.as_deref() {
                        Some(raw) if !raw.trim().is_empty() => Uuid::parse_str(raw)
                            .map_err(|_| Error::Message("Identifiant de coffre invalide.".into()))?,
                        _ => default_vault_id,
                    };
                    let title = if !decision.title.trim().is_empty() {
                        decision.title.trim().to_string()
                    } else if !decision.username.trim().is_empty() {
                        decision.username.trim().to_string()
                    } else {
                        "Compte 2FA".to_string()
                    };
                    let draft = ItemDraft {
                        id: None,
                        kind: ItemKind::Login,
                        title,
                        urls: Vec::new(),
                        username: decision.username.trim().to_string(),
                        password: Zeroizing::new(String::new()),
                        totp_uri: Some(Zeroizing::new(uri)),
                        notes: Zeroizing::new(String::new()),
                        custom_fields: Vec::new(),
                        tags: Vec::new(),
                        favorite: false,
                        attachments: Vec::new(),
                        passkeys: Vec::new(),
                    };
                    self.put_item(vault_id, draft)?;
                    report.created += 1;
                }
                _ => {
                    report.skipped += 1;
                }
            }
        }

        if report.attached + report.replaced + report.created > 0 {
            let _ = self.record_activity(
                "gauth_import",
                "Import Google Authenticator",
                &format!(
                    "{} associé(s), {} remplacé(s), {} créé(s), {} ignoré(s)",
                    report.attached, report.replaced, report.created, report.skipped
                ),
                None,
                Some(default_vault_id),
            );
        }

        Ok(report)
    }

    /// Moves the 2FA TOTP secret (and optionally recovery codes) from one item to another.
    /// Writes the destination first before clearing the source so the secret is never lost.
    pub fn move_totp(
        &mut self,
        from_item_id: Uuid,
        to_item_id: Uuid,
        include_recovery_codes: bool,
        overwrite_target: bool,
    ) -> Result<MoveTotpReport> {
        if from_item_id == to_item_id {
            return Err(Error::Message(
                "Choisissez une autre fiche de destination.".into(),
            ));
        }

        let mut source = self.get_item(from_item_id)?;
        let mut target = self.get_item(to_item_id)?;
        if source.deleted || target.deleted {
            return Err(Error::Message(
                "Impossible de déplacer un 2FA vers ou depuis la corbeille.".into(),
            ));
        }
        self.ensure_can_write_vault(source.vault_id)?;
        self.ensure_can_write_vault(target.vault_id)?;
        let Some(totp_uri) = source.totp_uri.clone() else {
            return Err(Error::Message(
                "La fiche source ne contient pas de code 2FA.".into(),
            ));
        };
        if target.totp_uri.is_some() && !overwrite_target {
            return Err(Error::Message(
                "La fiche cible possède déjà un code 2FA.".into(),
            ));
        }

        let mut moved_recovery_codes = false;
        let mut recovery_to_move = Vec::new();
        if include_recovery_codes {
            for f in &source.custom_fields {
                if f.kind == "recovery_codes" && !f.value.trim().is_empty() {
                    recovery_to_move.push(f.clone());
                }
            }
            if !recovery_to_move.is_empty() {
                moved_recovery_codes = true;
                for f in recovery_to_move {
                    target.custom_fields.push(f);
                }
            }
        }

        // Step 1: commit target first so the 2FA secret is safely stored before clearing source.
        target.totp_uri = Some(totp_uri);
        let target_id = target.id;
        let target_vault_id = target.vault_id;
        let target_title = target.title.clone();
        self.commit_updated_item(target)?;

        // Step 2: clear source TOTP (and moved recovery codes).
        source.totp_uri = None;
        if moved_recovery_codes {
            source
                .custom_fields
                .retain(|f| !(f.kind == "recovery_codes" && !f.value.trim().is_empty()));
        }
        let source_title = source.title.clone();
        self.commit_updated_item(source)?;

        let _ = self.record_activity(
            "totp_moved",
            "Code 2FA déplacé",
            &format!("{source_title} -> {target_title}"),
            Some(target_id),
            Some(target_vault_id),
        );

        Ok(MoveTotpReport {
            moved_recovery_codes,
        })
    }
}
