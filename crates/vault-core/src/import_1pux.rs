use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::{Cursor, Read, Seek};
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;
use zeroize::Zeroizing;
use zip::ZipArchive;

use crate::error::{Error, Result};
use crate::import_cxf::{parse_cxf_passkey, parse_timestamp_field};
use crate::model::{Attachment, CustomField, ItemDraft, ItemKind, MAX_ATTACHMENT_BYTES, Passkey};

const MAX_ATTRIBUTES_BYTES: u64 = 1024 * 1024;
const MAX_EXPORT_DATA_BYTES: u64 = 128 * 1024 * 1024;
const MAX_SUPPORTED_VERSION: u64 = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OnePuxImportMode {
    PreserveVaults,
    SingleVault(Uuid),
    AttachOnly,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnePuxVaultPreview {
    pub name: String,
    pub vault_type: String,
    pub active_count: u64,
    pub archived_count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnePuxPreview {
    #[serde(default)]
    pub passwords_count: u64,
    pub account_name: String,
    pub vaults: Vec<OnePuxVaultPreview>,
    pub total_items: u64,
    pub total_archived: u64,
    pub skipped_trashed: u64,
    #[serde(default)]
    pub attachments_count: u64,
    #[serde(default)]
    pub passkeys_count: u64,
    #[serde(default)]
    pub logins_without_passkeys: u64,
    pub attachments_skipped: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnePuxImportReport {
    #[serde(default)]
    pub passwords_added: u64,
    #[serde(default)]
    pub account_name: String,
    pub imported: u64,
    #[serde(default)]
    pub items_updated: u64,
    #[serde(default)]
    pub items_skipped: u64,
    #[serde(default)]
    pub items_ambiguous: u64,
    #[serde(default)]
    pub items_conflicting: u64,
    pub archived: u64,
    pub vaults_created: Vec<String>,
    pub skipped_trashed: u64,
    #[serde(default)]
    pub attachments_imported: u64,
    #[serde(default)]
    pub passkeys_imported: u64,
    pub attachments_skipped: Vec<String>,
}

pub(crate) struct Parsed1Pux {
    pub account_name: String,
    pub vaults: Vec<Parsed1PuxVault>,
    pub skipped_trashed: u64,
    pub attachments_count: u64,
    pub attachments_skipped: Vec<String>,
}

struct PendingAttachmentRef {
    document_id: String,
    file_name: String,
}

pub(crate) struct Parsed1PuxVault {
    pub name: String,
    pub vault_type: String,
    pub items: Vec<Parsed1PuxItem>,
}

pub(crate) struct Parsed1PuxItem {
    pub draft: ItemDraft,
    pub archived: bool,
}

#[derive(Deserialize)]
struct ExportAttributes {
    version: Option<u64>,
}

#[derive(Deserialize)]
struct ExportData {
    #[serde(default)]
    accounts: Vec<AccountEntry>,
}

#[derive(Deserialize)]
struct AccountEntry {
    attrs: Option<AccountAttrs>,
    #[serde(default)]
    vaults: Vec<VaultEntry>,
}

#[derive(Deserialize)]
struct AccountAttrs {
    #[serde(rename = "accountName")]
    account_name: Option<String>,
    name: Option<String>,
    email: Option<String>,
}

#[derive(Deserialize)]
struct VaultEntry {
    attrs: Option<VaultAttrs>,
    #[serde(default)]
    items: Vec<ItemEntry>,
}

#[derive(Deserialize)]
struct VaultAttrs {
    name: Option<String>,
    #[serde(rename = "type")]
    vault_type: Option<String>,
}

#[derive(Deserialize)]
struct ItemEntry {
    state: Option<String>,
    #[serde(rename = "categoryUuid")]
    category_uuid: Option<String>,
    #[serde(default, rename = "favIndex")]
    fav_index: i64,
    #[serde(default, rename = "createdAt")]
    created_at: Option<Value>,
    overview: Option<Overview>,
    details: Option<Details>,
}

#[derive(Deserialize)]
struct Overview {
    title: Option<String>,
    url: Option<String>,
    #[serde(default)]
    urls: Vec<OverviewUrl>,
    #[serde(default)]
    tags: Vec<String>,
}

#[derive(Deserialize)]
struct OverviewUrl {
    url: Option<String>,
}

#[derive(Deserialize)]
struct Details {
    #[serde(default, rename = "loginFields")]
    login_fields: Vec<LoginField>,
    #[serde(rename = "notesPlain")]
    notes_plain: Option<String>,
    #[serde(default)]
    sections: Vec<Section>,
    password: Option<String>,
    #[serde(rename = "documentAttributes")]
    document_attributes: Option<Value>,
}

#[derive(Deserialize)]
struct LoginField {
    value: Option<String>,
    name: Option<String>,
    id: Option<String>,
    #[serde(rename = "fieldType")]
    field_type: Option<String>,
    #[serde(rename = "type")]
    alt_type: Option<String>,
    designation: Option<String>,
}

#[derive(Deserialize)]
struct Section {
    title: Option<String>,
    #[serde(default)]
    fields: Vec<SectionField>,
}

#[derive(Deserialize)]
struct SectionField {
    title: Option<String>,
    id: Option<String>,
    value: Option<BTreeMap<String, Value>>,
}

pub fn preview_1password_1pux_file(path: &Path) -> Result<OnePuxPreview> {
    let parsed = parse_1pux_file(path)?;
    Ok(build_preview(&parsed))
}

pub fn preview_1password_1pux_bytes(bytes: &[u8]) -> Result<OnePuxPreview> {
    let parsed = parse_1pux_bytes(bytes)?;
    Ok(build_preview(&parsed))
}

pub(crate) fn parse_1pux_file(path: &Path) -> Result<Parsed1Pux> {
    let file = File::open(path)
        .map_err(|err| Error::Import1Pux(format!("impossible d'ouvrir le fichier : {err}")))?;
    parse_1pux_reader(file)
}

pub(crate) fn parse_1pux_bytes(bytes: &[u8]) -> Result<Parsed1Pux> {
    parse_1pux_reader(Cursor::new(bytes))
}

fn build_preview(parsed: &Parsed1Pux) -> OnePuxPreview {
    let mut vaults = Vec::with_capacity(parsed.vaults.len());
    let mut passwords_count = 0u64;
    let mut total_items = 0u64;
    let mut total_archived = 0u64;
    let mut passkeys_count = 0u64;
    let mut logins_without_passkeys = 0u64;
    for vault in &parsed.vaults {
        let archived_count = vault.items.iter().filter(|item| item.archived).count() as u64;
        let active_count = (vault.items.len() as u64).saturating_sub(archived_count);
        passwords_count += vault.items.iter().filter(|item| !item.draft.password.is_empty()).count() as u64;
        total_items += vault.items.len() as u64;
        total_archived += archived_count;
        // Watchtower exclusions are preferences, not evidence that a key exists.
        logins_without_passkeys += vault.items.iter().filter(|item| {
            item.draft.kind == ItemKind::Login && item.draft.passkeys.is_empty()
        }).count() as u64;
        passkeys_count += vault
            .items
            .iter()
            .map(|item| item.draft.passkeys.len() as u64)
            .sum::<u64>();
        vaults.push(OnePuxVaultPreview {
            name: vault.name.clone(),
            vault_type: vault.vault_type.clone(),
            active_count,
            archived_count,
        });
    }
    OnePuxPreview {
        passwords_count,
        account_name: parsed.account_name.clone(),
        vaults,
        total_items,
        total_archived,
        skipped_trashed: parsed.skipped_trashed,
        attachments_count: parsed.attachments_count,
        passkeys_count,
        logins_without_passkeys,
        attachments_skipped: parsed.attachments_skipped.clone(),
    }
}

fn collect_zip_file_paths<R: Read + Seek>(archive: &mut ZipArchive<R>) -> Vec<String> {
    let mut paths = Vec::new();
    for idx in 0..archive.len() {
        if let Ok(entry) = archive.by_index(idx)
            && !entry.is_dir()
            && let Ok(name) = entry.name()
            && name.starts_with("files/")
        {
            paths.push(name.into_owned());
        }
    }
    paths
}

fn find_zip_attachment_path<'a>(
    zip_files: &'a [String],
    doc_id: &str,
    file_name: &str,
) -> Option<&'a str> {
    let doc_id = doc_id.trim();
    let file_name = file_name.trim();
    if !doc_id.is_empty() && !file_name.is_empty() {
        let exact_double = format!("files/{doc_id}__{file_name}");
        if let Some(found) = zip_files.iter().find(|p| p.as_str() == exact_double) {
            return Some(found.as_str());
        }
        let exact_single = format!("files/{doc_id}_{file_name}");
        if let Some(found) = zip_files.iter().find(|p| p.as_str() == exact_single) {
            return Some(found.as_str());
        }
    }
    if !doc_id.is_empty() {
        let exact_id = format!("files/{doc_id}");
        if let Some(found) = zip_files.iter().find(|p| p.as_str() == exact_id) {
            return Some(found.as_str());
        }
        let prefix_double = format!("files/{doc_id}__").to_ascii_lowercase();
        if let Some(found) = zip_files
            .iter()
            .find(|p| p.to_ascii_lowercase().starts_with(&prefix_double))
        {
            return Some(found.as_str());
        }
        let prefix_single = format!("files/{doc_id}_").to_ascii_lowercase();
        if let Some(found) = zip_files
            .iter()
            .find(|p| p.to_ascii_lowercase().starts_with(&prefix_single))
        {
            return Some(found.as_str());
        }
    }
    if !file_name.is_empty() {
        let suffix_double = format!("__{file_name}").to_ascii_lowercase();
        if let Some(found) = zip_files
            .iter()
            .find(|p| p.to_ascii_lowercase().ends_with(&suffix_double))
        {
            return Some(found.as_str());
        }
        let exact_name = format!("files/{file_name}").to_ascii_lowercase();
        if let Some(found) = zip_files
            .iter()
            .find(|p| p.to_ascii_lowercase() == exact_name)
        {
            return Some(found.as_str());
        }
    }
    None
}

fn parse_1pux_reader<R: Read + Seek>(reader: R) -> Result<Parsed1Pux> {
    let mut archive = ZipArchive::new(reader)
        .map_err(|err| Error::Import1Pux(format!("archive .1pux invalide : {err}")))?;

    if let Some(attr_bytes) = read_optional_entry(&mut archive, "export.attributes", MAX_ATTRIBUTES_BYTES)? {
        let attrs: ExportAttributes = serde_json::from_slice(&attr_bytes).map_err(|err| {
            Error::Import1Pux(format!("fichier export.attributes illisible : {err}"))
        })?;
        if let Some(version) = attrs.version
            && version > MAX_SUPPORTED_VERSION
        {
            return Err(Error::Import1Pux(format!(
                "version de format .1pux non prise en charge ({version})"
            )));
        }
    }

    let data_bytes = read_optional_entry(&mut archive, "export.data", MAX_EXPORT_DATA_BYTES)?
        .ok_or_else(|| Error::Import1Pux("fichier export.data absent de l'archive .1pux".into()))?;
    let data: ExportData = serde_json::from_slice(&data_bytes)
        .map_err(|err| Error::Import1Pux(format!("JSON export.data invalide : {err}")))?;

    let zip_files = collect_zip_file_paths(&mut archive);

    let mut account_names = Vec::new();
    let mut vaults = Vec::new();
    let mut skipped_trashed = 0u64;
    let mut attachments_count = 0u64;
    let mut attachments_skipped = Vec::new();

    for account in data.accounts {
        if let Some(attrs) = account.attrs {
            let label = attrs
                .account_name
                .or(attrs.name)
                .or(attrs.email)
                .unwrap_or_default()
                .trim()
                .to_string();
            if !label.is_empty() && !account_names.contains(&label) {
                account_names.push(label);
            }
        }

        for vault in account.vaults {
            let (vault_name, vault_type) = match vault.attrs {
                Some(attrs) => (
                    attrs
                        .name
                        .as_deref()
                        .map(str::trim)
                        .filter(|name| !name.is_empty())
                        .unwrap_or("Sans nom")
                        .to_string(),
                    attrs.vault_type.unwrap_or_else(|| "U".into()),
                ),
                None => ("Sans nom".into(), "U".into()),
            };

            let mut parsed_items = Vec::new();
            for entry in vault.items {
                let state = entry.state.as_deref().unwrap_or("active").to_ascii_lowercase();
                if state == "trashed" || state == "deleted" {
                    skipped_trashed += 1;
                    continue;
                }
                let archived = state == "archived";
                let (mut draft, pending_files) = convert_item(entry);
                let mut item_had_skipped = false;
                for file_ref in pending_files {
                    if let Some(zip_path) = find_zip_attachment_path(
                        &zip_files,
                        &file_ref.document_id,
                        &file_ref.file_name,
                    ) {
                        match read_optional_entry(
                            &mut archive,
                            zip_path,
                            MAX_ATTACHMENT_BYTES as u64,
                        ) {
                            Ok(Some(bytes)) => {
                                let name = if !file_ref.file_name.is_empty() {
                                    file_ref.file_name.clone()
                                } else {
                                    zip_path
                                        .rsplit('/')
                                        .next()
                                        .unwrap_or("fichier")
                                        .to_string()
                                };
                                if let Ok(att) = Attachment::from_bytes(name, None, &bytes) {
                                    draft.attachments.push(att);
                                    attachments_count += 1;
                                } else {
                                    item_had_skipped = true;
                                }
                            }
                            _ => {
                                item_had_skipped = true;
                            }
                        }
                    } else {
                        item_had_skipped = true;
                    }
                }
                if item_had_skipped {
                    attachments_skipped.push(draft.title.clone());
                }
                parsed_items.push(Parsed1PuxItem { draft, archived });
            }

            if !parsed_items.is_empty() || !vault_name.is_empty() {
                vaults.push(Parsed1PuxVault {
                    name: vault_name,
                    vault_type,
                    items: parsed_items,
                });
            }
        }
    }

    Ok(Parsed1Pux {
        account_name: account_names.join(", "),
        vaults,
        skipped_trashed,
        attachments_count,
        attachments_skipped,
    })
}

fn read_optional_entry<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    name: &str,
    max_bytes: u64,
) -> Result<Option<Vec<u8>>> {
    let entry = match archive.by_name(name) {
        Ok(entry) => entry,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(err) => {
            return Err(Error::Import1Pux(format!(
                "lecture de {name} impossible : {err}"
            )));
        }
    };
    let mut limited = entry.take(max_bytes.saturating_add(1));
    let mut buffer = Vec::new();
    limited
        .read_to_end(&mut buffer)
        .map_err(|err| Error::Import1Pux(format!("décompression de {name} impossible : {err}")))?;
    if buffer.len() as u64 > max_bytes {
        return Err(Error::Import1Pux(format!(
            "entrée {name} trop volumineuse (> {} Mo)",
            max_bytes / (1024 * 1024)
        )));
    }
    Ok(Some(buffer))
}

fn extract_attachment_ref(value: &Value, fallback_name: &str) -> Option<PendingAttachmentRef> {
    let obj = value.as_object()?;
    let document_id = obj
        .get("documentId")
        .or_else(|| obj.get("document_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let file_name = obj
        .get("fileName")
        .or_else(|| obj.get("file_name"))
        .or_else(|| obj.get("name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_name)
        .to_string();
    if document_id.is_empty() && file_name.is_empty() {
        return None;
    }
    Some(PendingAttachmentRef {
        document_id,
        file_name,
    })
}

fn convert_item(entry: ItemEntry) -> (ItemDraft, Vec<PendingAttachmentRef>) {
    let category = entry.category_uuid.as_deref().unwrap_or("001");
    let kind = map_category(category);
    let favorite = entry.fav_index > 0;
    let item_created_unix = parse_timestamp_field(entry.created_at.as_ref());
    let mut passkeys: Vec<Passkey> = Vec::new();

    let overview = entry.overview.unwrap_or(Overview {
        title: None,
        url: None,
        urls: Vec::new(),
        tags: Vec::new(),
    });

    let title = overview
        .title
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("Sans titre")
        .to_string();

    let mut urls = Vec::new();
    let mut seen_urls = HashSet::new();
    if let Some(primary) = overview.url.as_deref().map(str::trim)
        && !primary.is_empty()
        && seen_urls.insert(primary.to_string())
    {
        urls.push(primary.to_string());
    }
    for url_obj in overview.urls {
        if let Some(candidate) = url_obj.url.as_deref().map(str::trim)
            && !candidate.is_empty()
            && seen_urls.insert(candidate.to_string())
        {
            urls.push(candidate.to_string());
        }
    }

    let mut tags = Vec::new();
    let mut seen_tags = HashSet::new();
    for raw_tag in overview.tags {
        let trimmed = raw_tag.trim();
        if !trimmed.is_empty() && seen_tags.insert(trimmed.to_lowercase()) {
            tags.push(trimmed.to_string());
        }
    }

    let details = entry.details.unwrap_or(Details {
        login_fields: Vec::new(),
        notes_plain: None,
        sections: Vec::new(),
        password: None,
        document_attributes: None,
    });

    let mut username = String::new();
    let mut password = String::new();
    let mut totp_uri: Option<String> = None;
    let mut custom_fields: Vec<CustomField> = Vec::new();
    let mut pending_files: Vec<PendingAttachmentRef> = Vec::new();
    if let Some(doc_attrs) = details.document_attributes.as_ref()
        && let Some(att_ref) = extract_attachment_ref(doc_attrs, &title)
    {
        pending_files.push(att_ref);
    }

    for login_field in details.login_fields {
        let value = login_field.value.unwrap_or_default();
        let designation = login_field
            .designation
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase();
        let field_type = login_field
            .field_type
            .as_deref()
            .or(login_field.alt_type.as_deref())
            .unwrap_or("")
            .to_ascii_uppercase();

        if designation == "username" {
            if username.is_empty() && !value.is_empty() {
                username = value;
            }
            continue;
        }
        if designation == "password" {
            if password.is_empty() && !value.is_empty() {
                password = value;
            }
            continue;
        }
        let login_id_lower = login_field
            .id
            .as_deref()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if totp_uri.is_none()
            && is_totp_designation_or_value(&designation, &field_type, &login_id_lower, &value)
            && let Some(normalized) = try_normalize_totp(&value, &title, &username)
        {
            totp_uri = Some(normalized);
            continue;
        }

        if matches!(field_type.as_str(), "C" | "I" | "B" | "R") || value.trim().is_empty() {
            continue;
        }
        if field_type == "P" && password.is_empty() {
            password = value;
            continue;
        }
        let label = login_field
            .name
            .as_deref()
            .or(login_field.id.as_deref())
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or("Champ");
        let kind_str = if field_type == "P" {
            "password"
        } else if field_type == "E" {
            "email"
        } else if field_type == "U" {
            "url"
        } else if field_type == "TEL" {
            "phone"
        } else {
            "text"
        };
        custom_fields.push(CustomField {
            name: label.to_string(),
            value: Zeroizing::new(value),
            kind: kind_str.to_string(),
            section: "Formulaire web".to_string(),
        });
    }

    if password.is_empty()
        && let Some(direct_password) = details.password
        && !direct_password.is_empty()
    {
        password = direct_password;
    }

    for section in details.sections {
        let section_name = section.title.as_deref().unwrap_or("").trim().to_string();
        for field in section.fields {
            let field_id = field.id.as_deref().unwrap_or("").trim();
            let raw_title = field.title.as_deref().unwrap_or("").trim();
            let Some(mut value_map) = field.value else {
                continue;
            };
            let picked = pick_typed_field_entry(&mut value_map);
            let Some((type_key, raw_value)) = picked else {
                continue;
            };
            let type_key_lower = type_key.to_ascii_lowercase();

            if type_key_lower == "file" {
                if let Some(att_ref) = extract_attachment_ref(&raw_value, raw_title) {
                    pending_files.push(att_ref);
                }
                continue;
            }

            if type_key_lower == "sshkey" {
                append_ssh_fields(&raw_value, &section_name, &mut custom_fields);
                continue;
            }

            if type_key_lower == "passkey" {
                if let Some(obj) = raw_value.as_object()
                    && let Some(pk) = parse_cxf_passkey(obj, item_created_unix)
                {
                    passkeys.push(pk);
                }
                continue;
            }

            if is_totp_type_key(&type_key_lower) {
                if let Some(raw_totp) = extract_totp_string(&raw_value)
                    && let Some(normalized) = try_normalize_totp(&raw_totp, &title, &username)
                {
                    if totp_uri.is_none() {
                        totp_uri = Some(normalized);
                    } else {
                        custom_fields.push(CustomField {
                            name: if raw_title.is_empty() {
                                "Code 2FA".into()
                            } else {
                                raw_title.to_string()
                            },
                            value: Zeroizing::new(normalized),
                            kind: "password".into(),
                            section: section_name.clone(),
                        });
                    }
                }
                continue;
            }

            let Some((formatted_value, mut field_kind)) = format_typed_value(&type_key, &raw_value)
            else {
                continue;
            };

            // 1Password exports sometimes store TOTP secrets in `string`, `concealed`, or `url`
            // fields (e.g. legacy `TOTP_...` IDs or `otpauth://` URIs pasted into a section field).
            let field_id_lower = field_id.to_ascii_lowercase();
            let looks_like_totp_field = formatted_value
                .trim()
                .to_ascii_lowercase()
                .starts_with("otpauth://")
                || field_id_lower.starts_with("totp_")
                || field_id_lower == "totp"
                || field_id_lower.starts_with("otp_");
            if looks_like_totp_field
                && totp_uri.is_none()
                && let Some(normalized) = try_normalize_totp(&formatted_value, &title, &username)
            {
                totp_uri = Some(normalized);
                continue;
            }

            if kind == ItemKind::Login && section_name.is_empty() {
                if username.is_empty() && matches!(field_id, "username" | "pop_username") {
                    username = formatted_value;
                    continue;
                }
                if password.is_empty() && matches!(field_id, "password" | "pop_password") {
                    password = formatted_value;
                    continue;
                }
            }

            let (mapped_name, forced_kind) = canonical_field_label(kind, field_id, raw_title);
            if let Some(forced) = forced_kind {
                field_kind = forced;
            }

            custom_fields.push(CustomField {
                name: mapped_name,
                value: Zeroizing::new(formatted_value),
                kind: field_kind.to_string(),
                section: section_name.clone(),
            });
        }
    }

    // Keep the original specialization without changing the wire kind understood by older clients.
    if let Some(key) = category_template(category) {
        custom_fields.push(CustomField {
            kind: "localvault_category_v1".into(),
            name: "Catégorie".into(),
            section: String::new(),
            value: Zeroizing::new(key.into()),
        });
    }
    let draft = ItemDraft {
        id: None,
        kind,
        title,
        urls,
        username,
        password: Zeroizing::new(password),
        totp_uri: totp_uri.map(Zeroizing::new),
        notes: Zeroizing::new(details.notes_plain.unwrap_or_default()),
        custom_fields,
        tags,
        favorite,
        attachments: Vec::new(),
        passkeys,
    };

    (draft, pending_files)
}

fn category_template(category: &str) -> Option<&'static str> {
    Some(match category.trim() {
        "005" => "password",
        "006" => "document",
        "103" => "driver",
        "104" => "outdoor",
        "105" => "membership",
        "106" => "passport",
        "107" => "reward",
        "108" => "social",
        "111" => "email",
        "113" => "medical",
        "115" => "crypto",
        _ => return None,
    })
}

fn map_category(category_uuid: &str) -> ItemKind {
    match category_uuid.trim() {
        "001" | "005" | "111" => ItemKind::Login,
        "002" => ItemKind::Card,
        "003" | "006" | "115" => ItemKind::SecureNote,
        "004" | "103" | "105" | "106" | "107" | "108" | "113" => ItemKind::Identity,
        "100" | "104" => ItemKind::License,
        "101" => ItemKind::Bank,
        "102" => ItemKind::Database,
        "109" => ItemKind::Wifi,
        "110" => ItemKind::Server,
        "112" => ItemKind::Api,
        "114" => ItemKind::Ssh,
        _ => ItemKind::SecureNote,
    }
}

fn canonical_field_label(
    kind: ItemKind,
    field_id: &str,
    raw_title: &str,
) -> (String, Option<&'static str>) {
    match kind {
        ItemKind::Card => match field_id {
            "cardholder" => ("Nom du titulaire de la carte".into(), None),
            "type" => ("Type".into(), None),
            "ccnum" => ("Numéro".into(), Some("text")),
            "cvv" => ("N° de vérification".into(), Some("password")),
            "expiry" => ("Date d'expiration".into(), None),
            "validFrom" => ("Valide à partir de".into(), None),
            "bank" => ("Banque émettrice".into(), None),
            "phoneLocal" => ("Téléphone (local)".into(), Some("phone")),
            "pin" => ("Code PIN".into(), Some("password")),
            "creditLimit" => ("Plafond de crédit".into(), None),
            _ => (fallback_title(raw_title, field_id), None),
        },
        ItemKind::Identity => match field_id {
            "username" => ("Identifiant / Pseudo".into(), Some("text")),
            "firstname" => ("Prénom".into(), Some("text")),
            "lastname" => ("Nom".into(), Some("text")),
            "email" => ("E-mail".into(), Some("email")),
            "company" => ("Organisation".into(), Some("text")),
            "defphone" | "cellphone" | "homephone" | "busphone" => {
                ("Téléphone".into(), Some("phone"))
            }
            _ => (fallback_title(raw_title, field_id), None),
        },
        ItemKind::Wifi => match field_id {
            "network_name" => ("Nom du réseau (SSID)".into(), Some("text")),
            "wireless_password" => ("Mot de passe Wi-Fi".into(), Some("password")),
            "wireless_security" => ("Sécurité".into(), Some("text")),
            "server" => ("Adresse IP du routeur".into(), Some("url")),
            "password" => ("Mot de passe admin".into(), Some("password")),
            _ => (fallback_title(raw_title, field_id), None),
        },
        _ => (fallback_title(raw_title, field_id), None),
    }
}

fn fallback_title(raw_title: &str, field_id: &str) -> String {
    if !raw_title.is_empty() {
        raw_title.to_string()
    } else if !field_id.is_empty() {
        field_id.to_string()
    } else {
        "Champ".to_string()
    }
}

fn append_ssh_fields(value: &Value, section_name: &str, out: &mut Vec<CustomField>) {
    let Some(obj) = value.as_object() else {
        return;
    };
    if let Some(metadata) = obj.get("metadata").and_then(Value::as_object) {
        if let Some(public_key) = metadata.get("publicKey").and_then(value_as_nonempty_string) {
            out.push(CustomField {
                name: "Clé publique".into(),
                value: Zeroizing::new(public_key),
                kind: "text".into(),
                section: section_name.to_string(),
            });
        }
        if let Some(fingerprint) = metadata.get("fingerprint").and_then(value_as_nonempty_string) {
            out.push(CustomField {
                name: "Empreinte".into(),
                value: Zeroizing::new(fingerprint),
                kind: "text".into(),
                section: section_name.to_string(),
            });
        }
    }
    if let Some(private_key) = obj.get("privateKey").and_then(value_as_nonempty_string) {
        out.push(CustomField {
            name: "Clé privée".into(),
            value: Zeroizing::new(private_key),
            kind: "password".into(),
            section: section_name.to_string(),
        });
    }
}

fn format_typed_value(type_key: &str, value: &Value) -> Option<(String, &'static str)> {
    if value.is_null() {
        return None;
    }
    match type_key {
        "concealed" => value_as_nonempty_string(value).map(|text| (text, "password")),
        "url" => value_as_nonempty_string(value).map(|text| (text, "url")),
        "email" => value_as_nonempty_string(value).map(|text| (text, "email")),
        "phone" => value_as_nonempty_string(value).map(|text| (text, "phone")),
        "creditCardNumber" | "creditCardType" | "string" | "menu" | "gender" => {
            value_as_nonempty_string(value).map(|text| (text, "text"))
        }
        "monthYear" => format_month_year(value).map(|text| (text, "text")),
        "date" => format_date(value).map(|text| (text, "date")),
        "address" => format_address(value).map(|text| (text, "text")),
        _ => value_as_nonempty_string(value).map(|text| (text, "text")),
    }
}

fn value_as_nonempty_string(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => {
            if text.trim().is_empty() {
                None
            } else {
                Some(text.clone())
            }
        }
        Value::Number(num) => Some(num.to_string()),
        Value::Bool(flag) => Some(if *flag { "Oui".into() } else { "Non".into() }),
        Value::Object(map) => {
            if let Some(email) = map.get("email_address").and_then(Value::as_str)
                && !email.trim().is_empty()
            {
                return Some(email.to_string());
            }
            None
        }
        _ => None,
    }
}

fn format_month_year(value: &Value) -> Option<String> {
    if let Some(raw) = value.as_i64()
        && raw > 0
    {
        let year = raw / 100;
        let month = raw % 100;
        if (1..=12).contains(&month) && year > 1900 {
            return Some(format!("{month:02} / {year}"));
        }
        return Some(raw.to_string());
    }
    value_as_nonempty_string(value)
}

fn format_date(value: &Value) -> Option<String> {
    if let Some(ts) = value.as_i64() {
        let days = ts.div_euclid(86_400);
        let (year, month, day) = civil_from_days(days);
        return Some(format!("{year:04}-{month:02}-{day:02}"));
    }
    value_as_nonempty_string(value)
}

pub(crate) fn civil_from_days(days_since_unix_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_unix_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let year = y + i64::from(month <= 2);
    (year, month, day)
}

fn format_address(value: &Value) -> Option<String> {
    let obj = value.as_object()?;
    let keys = ["street", "city", "state", "zip", "country"];
    let parts: Vec<&str> = keys
        .iter()
        .filter_map(|key| obj.get(*key).and_then(Value::as_str))
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(", "))
    }
}

fn is_totp_type_key(type_key_lower: &str) -> bool {
    matches!(
        type_key_lower,
        "totp" | "otp" | "onetimepassword" | "one_time_password" | "one-time-password"
    )
}

fn is_totp_designation_or_value(
    designation_lower: &str,
    field_type_upper: &str,
    id_lower: &str,
    value: &str,
) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return false;
    }
    trimmed.to_ascii_lowercase().starts_with("otpauth://")
        || matches!(designation_lower, "totp" | "otp")
        || matches!(field_type_upper, "TOTP" | "OTP")
        || id_lower.starts_with("totp_")
        || id_lower == "totp"
}

fn pick_typed_field_entry(value_map: &mut BTreeMap<String, Value>) -> Option<(String, Value)> {
    // Prefer an explicit TOTP key if a field's `value` object carries multiple keys.
    if let Some(totp_key) = value_map
        .keys()
        .find(|k| is_totp_type_key(&k.to_ascii_lowercase()))
        .cloned()
        && let Some(val) = value_map.remove(&totp_key)
    {
        return Some((totp_key, val));
    }
    let first_key = value_map.keys().next()?.clone();
    let val = value_map.remove(&first_key)?;
    Some((first_key, val))
}

fn extract_totp_string(value: &Value) -> Option<String> {
    if let Some(s) = value_as_nonempty_string(value) {
        return Some(s);
    }
    if let Some(obj) = value.as_object() {
        for key in ["totp", "uri", "otpauth", "secret", "value"] {
            if let Some(s) = obj
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                return Some(s.to_string());
            }
        }
    }
    None
}

fn try_normalize_totp(raw: &str, title: &str, username: &str) -> Option<String> {
    let normalized = normalize_totp(raw, title, username);
    if crate::totp::totp_now(&normalized).is_ok() {
        Some(normalized)
    } else {
        None
    }
}

pub(crate) fn normalize_totp(raw: &str, title: &str, username: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.to_ascii_lowercase().starts_with("otpauth://") {
        return trimmed.to_string();
    }
    let clean_secret: String = trimmed
        .chars()
        .filter(|ch| !ch.is_whitespace() && *ch != '-')
        .collect::<String>()
        .to_ascii_uppercase();
    let label = if !username.is_empty() {
        format!("{title}:{username}")
    } else {
        title.to_string()
    };
    let encoded_label: String = label
        .bytes()
        .flat_map(|byte| {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':' | b'@') {
                vec![byte as char]
            } else {
                format!("%{byte:02X}").chars().collect()
            }
        })
        .collect();
    format!("otpauth://totp/{encoded_label}?secret={clean_secret}")
}

#[cfg(test)]
mod category_tests {
    use super::*;
    #[test]
    fn specialization_survives_conversion_without_changing_plain_logins() {
        for (id, expected) in [("001", None), ("005", Some("password")), ("006", Some("document")),
            ("106", Some("passport")), ("111", Some("email")), ("115", Some("crypto"))] {
            let item = serde_json::from_value(serde_json::json!({"categoryUuid": id})).unwrap();
            let (draft, _) = convert_item(item);
            let marker = draft.custom_fields.iter().find(|f| f.kind == "localvault_category_v1");
            assert_eq!(marker.map(|f| f.value.as_str()), expected);
        }
    }
}
