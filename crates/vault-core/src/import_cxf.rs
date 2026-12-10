use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use zeroize::Zeroizing;

use crate::error::{Error, Result};
use crate::model::{CustomField, ItemDraft, ItemKind, Passkey};

const MAX_CXF_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CxfPreview {
    pub exporter: String,
    pub total_items: u64,
    pub passkeys_count: u64,
    pub collections: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CxfImportReport {
    pub exporter: String,
    pub items_created: u64,
    pub items_updated: u64,
    pub passkeys_imported: u64,
    pub passkeys_skipped: u64,
    pub total_items: u64,
}

pub(crate) struct ParsedCxf {
    pub exporter: String,
    pub collections: Vec<String>,
    pub items: Vec<ParsedCxfItem>,
}

pub(crate) struct ParsedCxfItem {
    pub collection_name: Option<String>,
    pub draft: ItemDraft,
}

pub fn preview_cxf_file(path: &Path) -> Result<CxfPreview> {
    let meta = fs::metadata(path)
        .map_err(|err| Error::Message(format!("impossible de lire le fichier CXF : {err}")))?;
    if meta.len() > MAX_CXF_BYTES {
        return Err(Error::Message("fichier CXF trop volumineux (> 128 Mo)".into()));
    }
    let raw = fs::read_to_string(path)
        .map_err(|err| Error::Message(format!("lecture du fichier CXF impossible : {err}")))?;
    preview_cxf_json(&raw)
}

pub fn preview_cxf_json(json_str: &str) -> Result<CxfPreview> {
    let parsed = parse_cxf_json(json_str)?;
    let passkeys_count: u64 = parsed
        .items
        .iter()
        .map(|entry| entry.draft.passkeys.len() as u64)
        .sum();
    Ok(CxfPreview {
        exporter: parsed.exporter,
        total_items: parsed.items.len() as u64,
        passkeys_count,
        collections: parsed.collections,
    })
}

pub(crate) fn parse_cxf_file(path: &Path) -> Result<ParsedCxf> {
    let meta = fs::metadata(path)
        .map_err(|err| Error::Message(format!("impossible de lire le fichier CXF : {err}")))?;
    if meta.len() > MAX_CXF_BYTES {
        return Err(Error::Message("fichier CXF trop volumineux (> 128 Mo)".into()));
    }
    let raw = fs::read_to_string(path)
        .map_err(|err| Error::Message(format!("lecture du fichier CXF impossible : {err}")))?;
    parse_cxf_json(&raw)
}

pub(crate) fn parse_cxf_json(json_str: &str) -> Result<ParsedCxf> {
    let root: Value = serde_json::from_str(json_str)
        .map_err(|err| Error::Message(format!("format CXF JSON invalide : {err}")))?;
    let obj = root
        .as_object()
        .ok_or_else(|| Error::Message("format CXF attendu : objet JSON racine".into()))?;

    let exporter = obj
        .get("exporter")
        .or_else(|| obj.get("exporterDisplayName"))
        .or_else(|| obj.get("exporterRelyingPartyIdentifier"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Credential Exchange")
        .to_string();

    let mut parsed_items = Vec::new();
    let mut collection_names = Vec::new();
    let mut seen_collections = HashSet::new();

    if let Some(accounts) = obj.get("accounts").and_then(Value::as_array) {
        for account in accounts {
            let Some(acc_obj) = account.as_object() else {
                continue;
            };
            let mut item_to_collection: HashMap<String, String> = HashMap::new();
            if let Some(collections) = acc_obj.get("collections").and_then(Value::as_array) {
                for coll in collections {
                    collect_collection_links(
                        coll,
                        &mut item_to_collection,
                        &mut collection_names,
                        &mut seen_collections,
                    );
                }
            }
            if let Some(items) = acc_obj.get("items").and_then(Value::as_array) {
                for raw_item in items {
                    if let Some(parsed) = parse_cxf_item(raw_item, &item_to_collection) {
                        parsed_items.push(parsed);
                    }
                }
            }
        }
    } else if let Some(items) = obj.get("items").and_then(Value::as_array) {
        let empty_map = HashMap::new();
        for raw_item in items {
            if let Some(parsed) = parse_cxf_item(raw_item, &empty_map) {
                parsed_items.push(parsed);
            }
        }
    } else {
        return Err(Error::Message(
            "aucun compte ni élément trouvé dans ce fichier CXF".into(),
        ));
    }

    Ok(ParsedCxf {
        exporter,
        collections: collection_names,
        items: parsed_items,
    })
}

fn collect_collection_links(
    coll: &Value,
    item_to_collection: &mut HashMap<String, String>,
    collection_names: &mut Vec<String>,
    seen_collections: &mut HashSet<String>,
) {
    let Some(obj) = coll.as_object() else {
        return;
    };
    let title = obj
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    if !title.is_empty() && seen_collections.insert(title.to_lowercase()) {
        collection_names.push(title.clone());
    }
    if let Some(linked_items) = obj.get("items").and_then(Value::as_array) {
        for link in linked_items {
            if let Some(id) = link
                .as_object()
                .and_then(|o| o.get("item").or_else(|| o.get("itemId")).or_else(|| o.get("id")))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                && !title.is_empty()
            {
                item_to_collection
                    .entry(id.to_string())
                    .or_insert_with(|| title.clone());
            }
        }
    }
    if let Some(subs) = obj.get("subCollections").or_else(|| obj.get("subcollections")).and_then(Value::as_array) {
        for sub in subs {
            collect_collection_links(sub, item_to_collection, collection_names, seen_collections);
        }
    }
}

fn parse_cxf_item(
    raw: &Value,
    item_to_collection: &HashMap<String, String>,
) -> Option<ParsedCxfItem> {
    let obj = raw.as_object()?;
    let item_id = obj
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let collection_name = if !item_id.is_empty() {
        item_to_collection.get(item_id).cloned()
    } else {
        None
    };

    let item_created = parse_timestamp_field(
        obj.get("creationAt")
            .or_else(|| obj.get("createdAt"))
            .or_else(|| obj.get("created"))
            .or_else(|| obj.get("creation_at")),
    );

    let mut title = obj
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let favorite = obj.get("favorite").and_then(Value::as_bool).unwrap_or(false);
    let mut tags: Vec<String> = obj
        .get("tags")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    tags.dedup();

    let mut urls: Vec<String> = Vec::new();
    if let Some(scope_urls) = obj
        .get("scope")
        .and_then(Value::as_object)
        .and_then(|s| s.get("urls"))
        .and_then(Value::as_array)
    {
        for u in scope_urls {
            if let Some(s) = u.as_str().map(str::trim).filter(|s| !s.is_empty())
                && !urls.iter().any(|existing| existing == s)
            {
                urls.push(s.to_string());
            }
        }
    }

    let mut username = String::new();
    let mut password = String::new();
    let mut totp_uri: Option<String> = None;
    let mut notes = String::new();
    let mut custom_fields: Vec<CustomField> = Vec::new();
    let mut passkeys: Vec<Passkey> = Vec::new();
    let mut inferred_kind: Option<ItemKind> = None;

    let credentials = obj
        .get("credentials")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    for cred in &credentials {
        let Some(cobj) = cred.as_object() else {
            continue;
        };
        let ctype = cobj
            .get("type")
            .or_else(|| cobj.get("credentialType"))
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_default();

        match ctype.as_str() {
            "passkey" => {
                inferred_kind = Some(ItemKind::Login);
                if let Some(pk) = parse_cxf_passkey(cobj, item_created) {
                    if urls.is_empty() && !pk.rp_id.is_empty() {
                        urls.push(format!("https://{}", pk.rp_id));
                    }
                    if username.is_empty() && !pk.user_name.is_empty() {
                        username = pk.user_name.clone();
                    }
                    if title.is_empty() {
                        title = if !pk.rp_name.is_empty() {
                            pk.rp_name.clone()
                        } else {
                            pk.rp_id.clone()
                        };
                    }
                    passkeys.push(pk);
                }
            }
            "basic-auth" | "basicauthentication" | "basic_auth" => {
                inferred_kind = Some(ItemKind::Login);
                if let Some(u) = editable_field_value(
                    cobj.get("userName")
                        .or_else(|| cobj.get("username")),
                ) && username.is_empty()
                {
                    username = u;
                }
                if let Some(p) = editable_field_value(cobj.get("password"))
                    && password.is_empty()
                {
                    password = p;
                }
                if let Some(urls_arr) = cobj.get("urls").and_then(Value::as_array) {
                    for u in urls_arr {
                        if let Some(s) = u.as_str().map(str::trim).filter(|s| !s.is_empty())
                            && !urls.iter().any(|existing| existing == s)
                        {
                            urls.push(s.to_string());
                        }
                    }
                }
                if let Some(inline_totp) = editable_field_value(cobj.get("totp"))
                    && totp_uri.is_none()
                {
                    totp_uri = Some(build_totp_uri_from_cxf(cobj, &inline_totp, &title, &username));
                }
            }
            "totp" | "one-time-password" | "onetimepassword" | "otp" => {
                if let Some(secret) = editable_field_value(
                    cobj.get("secret")
                        .or_else(|| cobj.get("uri"))
                        .or_else(|| cobj.get("otpauth"))
                        .or_else(|| cobj.get("value")),
                ) {
                    let uri = build_totp_uri_from_cxf(cobj, &secret, &title, &username);
                    if totp_uri.is_none() {
                        totp_uri = Some(uri);
                    }
                }
            }
            "note" => {
                if let Some(content) = editable_field_value(cobj.get("content")) {
                    if notes.is_empty() {
                        notes = content;
                    } else {
                        notes.push_str("\n\n");
                        notes.push_str(&content);
                    }
                }
                if inferred_kind.is_none() {
                    inferred_kind = Some(ItemKind::SecureNote);
                }
            }
            "custom-fields" | "customfields" | "custom_fields" => {
                let section = cobj
                    .get("label")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("")
                    .to_string();
                if let Some(fields) = cobj.get("fields").and_then(Value::as_array) {
                    for f in fields {
                        let Some(fobj) = f.as_object() else {
                            continue;
                        };
                        let Some(val) = fobj
                            .get("value")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        else {
                            continue;
                        };
                        let name = fobj
                            .get("label")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .unwrap_or("Champ")
                            .to_string();
                        let raw_type = fobj
                            .get("fieldType")
                            .and_then(Value::as_str)
                            .unwrap_or("string")
                            .to_ascii_lowercase();
                        let field_id = fobj
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim()
                            .to_ascii_lowercase();
                        let looks_like_totp = raw_type.contains("totp")
                            || raw_type == "otp"
                            || field_id.starts_with("totp_")
                            || val.to_ascii_lowercase().starts_with("otpauth://");
                        if looks_like_totp && totp_uri.is_none() {
                            let uri = build_totp_uri_from_cxf(fobj, val, &title, &username);
                            if crate::totp::totp_now(&uri).is_ok() {
                                totp_uri = Some(uri);
                                continue;
                            }
                        }
                        let kind = if raw_type.contains("concealed") || raw_type.contains("password") {
                            "password"
                        } else if raw_type.contains("email") {
                            "email"
                        } else if raw_type.contains("url") {
                            "url"
                        } else {
                            "text"
                        };
                        custom_fields.push(CustomField {
                            name,
                            value: Zeroizing::new(val.to_string()),
                            kind: kind.to_string(),
                            section: section.clone(),
                        });
                    }
                }
            }
            "credit-card" | "creditcard" => {
                if inferred_kind.is_none() {
                    inferred_kind = Some(ItemKind::Card);
                }
                push_opt_field(&mut custom_fields, "Titulaire", cobj.get("fullName"), "text");
                push_opt_field(&mut custom_fields, "Numéro", cobj.get("number"), "text");
                push_opt_field(&mut custom_fields, "Type", cobj.get("cardType"), "text");
                push_opt_field(&mut custom_fields, "Expiration", cobj.get("expiryDate"), "text");
                push_opt_field(&mut custom_fields, "CVV", cobj.get("verificationNumber"), "password");
                push_opt_field(&mut custom_fields, "Code PIN", cobj.get("pin"), "password");
            }
            "ssh-key" | "sshkey" => {
                if inferred_kind.is_none() {
                    inferred_kind = Some(ItemKind::Ssh);
                }
                if let Some(pk) = cobj.get("privateKey").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    custom_fields.push(CustomField {
                        name: "Clé privée".into(),
                        value: Zeroizing::new(pk.to_string()),
                        kind: "password".into(),
                        section: String::new(),
                    });
                }
                if let Some(kt) = cobj.get("keyType").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    custom_fields.push(CustomField {
                        name: "Type de clé".into(),
                        value: Zeroizing::new(kt.to_string()),
                        kind: "text".into(),
                        section: String::new(),
                    });
                }
            }
            "wifi" => {
                if inferred_kind.is_none() {
                    inferred_kind = Some(ItemKind::Wifi);
                }
                push_opt_field(&mut custom_fields, "SSID", cobj.get("ssid"), "text");
                push_opt_field(&mut custom_fields, "Mot de passe Wi-Fi", cobj.get("networkSecurityKey"), "password");
            }
            "api-key" | "apikey" => {
                if inferred_kind.is_none() {
                    inferred_kind = Some(ItemKind::Api);
                }
                push_opt_field(&mut custom_fields, "Clé API", cobj.get("key"), "password");
                push_opt_field(&mut custom_fields, "Identifiant", cobj.get("userName"), "text");
            }
            _ => {}
        }
    }

    if title.is_empty() {
        title = urls
            .first()
            .and_then(|u| crate::model::normalize_host(u))
            .unwrap_or_else(|| "Sans titre".to_string());
    }

    // Skip completely empty entries with no useful payload
    if passkeys.is_empty()
        && username.is_empty()
        && password.is_empty()
        && totp_uri.is_none()
        && notes.is_empty()
        && custom_fields.is_empty()
    {
        return None;
    }

    let kind = inferred_kind.unwrap_or(ItemKind::Login);

    Some(ParsedCxfItem {
        collection_name,
        draft: ItemDraft {
            id: None,
            kind,
            title,
            urls,
            username,
            password: Zeroizing::new(password),
            totp_uri: totp_uri.map(Zeroizing::new),
            notes: Zeroizing::new(notes),
            custom_fields,
            tags,
            favorite,
            attachments: Vec::new(),
            passkeys,
        },
    })
}

pub(crate) fn parse_cxf_passkey(
    obj: &serde_json::Map<String, Value>,
    fallback_created: Option<u64>,
) -> Option<Passkey> {
    let credential_id = obj
        .get("credentialId")
        .or_else(|| obj.get("credentialID"))
        .or_else(|| obj.get("credential_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();

    let rp_id = obj
        .get("rpId")
        .or_else(|| obj.get("relyingPartyIdentifier"))
        .or_else(|| obj.get("rp_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();

    let rp_name = obj
        .get("rpName")
        .or_else(|| obj.get("rp_name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();

    let user_name = obj
        .get("userName")
        .or_else(|| obj.get("username"))
        .or_else(|| obj.get("user_name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();

    let user_display_name = obj
        .get("userDisplayName")
        .or_else(|| obj.get("user_display_name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();

    let user_handle_b64 = obj
        .get("userHandle")
        .or_else(|| obj.get("user_handle"))
        .or_else(|| obj.get("user_handle_b64"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();

    let private_key_pkcs8_b64 = obj
        .get("key")
        .or_else(|| obj.get("privateKey"))
        .or_else(|| obj.get("private_key_pkcs8_b64"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();

    if credential_id.is_empty() && rp_id.is_empty() && private_key_pkcs8_b64.is_empty() {
        return None;
    }

    let created_at_unix = parse_timestamp_field(
        obj.get("creationAt")
            .or_else(|| obj.get("creationDate"))
            .or_else(|| obj.get("createdAt"))
            .or_else(|| obj.get("created_at"))
            .or_else(|| obj.get("created_at_unix")),
    )
    .or(fallback_created);

    let sign_count = obj
        .get("signCount")
        .or_else(|| obj.get("sign_count"))
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(0);

    Some(Passkey {
        credential_id,
        rp_id,
        rp_name,
        user_name,
        user_display_name,
        user_handle_b64,
        private_key_pkcs8_b64: Zeroizing::new(private_key_pkcs8_b64),
        created_at_unix,
        sign_count,
    })
}

fn editable_field_value(value: Option<&Value>) -> Option<String> {
    let val = value?;
    if let Some(s) = val.as_str() {
        let trimmed = s.trim();
        return (!trimmed.is_empty()).then(|| trimmed.to_string());
    }
    if let Some(obj) = val.as_object() {
        return obj
            .get("value")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
    }
    None
}

fn push_opt_field(
    out: &mut Vec<CustomField>,
    name: &str,
    value: Option<&Value>,
    kind: &str,
) {
    if let Some(v) = editable_field_value(value) {
        out.push(CustomField {
            name: name.to_string(),
            value: Zeroizing::new(v),
            kind: kind.to_string(),
            section: String::new(),
        });
    }
}

fn build_totp_uri_from_cxf(
    obj: &serde_json::Map<String, Value>,
    secret: &str,
    fallback_title: &str,
    fallback_user: &str,
) -> String {
    if secret.to_ascii_lowercase().starts_with("otpauth://") {
        return secret.to_string();
    }
    let clean_secret: String = secret
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let issuer = obj
        .get("issuer")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| (!fallback_title.is_empty()).then_some(fallback_title))
        .unwrap_or("LocalVault");
    let account = obj
        .get("username")
        .or_else(|| obj.get("userName"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| (!fallback_user.is_empty()).then_some(fallback_user))
        .unwrap_or("compte");
    let digits = obj.get("digits").and_then(Value::as_u64).unwrap_or(6);
    let period = obj.get("period").and_then(Value::as_u64).unwrap_or(30);
    let algo = obj
        .get("algorithm")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| matches!(s.as_str(), "SHA1" | "SHA256" | "SHA512"))
        .unwrap_or_else(|| "SHA1".to_string());
    format!(
        "otpauth://totp/{}:{}?secret={}&issuer={}&algorithm={}&digits={}&period={}",
        url_encode_basic(issuer),
        url_encode_basic(account),
        clean_secret,
        url_encode_basic(issuer),
        algo,
        digits,
        period
    )
}

fn url_encode_basic(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

pub(crate) fn parse_timestamp_field(value: Option<&Value>) -> Option<u64> {
    let val = value?;
    if let Some(n) = val.as_u64() {
        return normalize_unix_seconds(n);
    }
    if let Some(n) = val.as_i64()
        && n > 0
    {
        return normalize_unix_seconds(n as u64);
    }
    if let Some(f) = val.as_f64()
        && f > 0.0
    {
        return normalize_unix_seconds(f as u64);
    }
    if let Some(s) = val.as_str() {
        let trimmed = s.trim();
        if let Ok(n) = trimmed.parse::<u64>() {
            return normalize_unix_seconds(n);
        }
        return parse_iso8601_to_unix(trimmed);
    }
    None
}

fn normalize_unix_seconds(raw: u64) -> Option<u64> {
    if raw == 0 {
        return None;
    }
    // Heuristic: timestamps above year ~5138 in seconds are milliseconds
    if raw > 100_000_000_000 {
        Some(raw / 1000)
    } else {
        Some(raw)
    }
}

/// Parses basic ISO-8601 UTC date/datetime strings like `2026-08-31T14:42:40Z` or `2026-08-31`.
fn parse_iso8601_to_unix(input: &str) -> Option<u64> {
    let bytes = input.as_bytes();
    if bytes.len() < 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year: i64 = input[0..4].parse().ok()?;
    let month: u32 = input[5..7].parse().ok()?;
    let day: u32 = input[8..10].parse().ok()?;
    if !(1970..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let (hour, min, sec) = if bytes.len() >= 19 && (bytes[10] == b'T' || bytes[10] == b' ') {
        let h: u32 = input[11..13].parse().ok()?;
        let m: u32 = input[14..16].parse().ok()?;
        let s: u32 = input[17..19].parse().ok()?;
        if h > 23 || m > 59 || s > 59 {
            return None;
        }
        (h, m, s)
    } else {
        (0, 0, 0)
    };
    let days = days_from_civil(year, month, day)?;
    let total = days
        .checked_mul(86_400)?
        .checked_add(i64::from(hour) * 3_600 + i64::from(min) * 60 + i64::from(sec))?;
    u64::try_from(total).ok()
}

/// Howard Hinnant's civil-to-days algorithm (days since 1970-01-01).
fn days_from_civil(year: i64, month: u32, day: u32) -> Option<i64> {
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = y.div_euclid(400);
    let yoe = (y - era * 400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + (doe as i64) - 719_468)
}
