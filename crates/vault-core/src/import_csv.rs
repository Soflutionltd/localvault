use std::fs;
use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};
use url::Url;
use zeroize::Zeroizing;

use crate::error::{Error, Result};
use crate::model::{CustomField, ItemDraft, ItemKind};

const MAX_CSV_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ZIP_ENTRY_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CsvPreview {
    pub source_id: String,
    pub source_label: String,
    pub total_items: u64,
    pub logins_count: u64,
    pub with_totp: u64,
    pub with_notes: u64,
    pub favorites_count: u64,
    pub skipped_empty: u64,
    pub sample_titles: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CsvImportReport {
    pub source_id: String,
    pub source_label: String,
    pub imported: u64,
    pub items_updated: u64,
    pub items_skipped: u64,
    pub with_totp: u64,
}

pub(crate) struct ParsedCsv {
    pub source_id: &'static str,
    pub source_label: &'static str,
    pub items: Vec<ItemDraft>,
    pub skipped_empty: u64,
}

pub fn read_csv_or_zip_file(path: &Path) -> Result<String> {
    let meta = fs::metadata(path)
        .map_err(|err| Error::Csv(format!("fichier introuvable : {err}")))?;
    if meta.len() > MAX_CSV_BYTES {
        return Err(Error::Csv("fichier CSV trop volumineux (> 64 Mo)".into()));
    }
    let is_zip = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"));
    if !is_zip {
        return fs::read_to_string(path)
            .map_err(|err| Error::Csv(format!("lecture du CSV impossible : {err}")));
    }

    let file = fs::File::open(path)
        .map_err(|err| Error::Csv(format!("ouverture de l'archive impossible : {err}")))?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|err| Error::Csv(format!("archive ZIP invalide : {err}")))?;

    for idx in 0..archive.len() {
        let entry = archive
            .by_index(idx)
            .map_err(|err| Error::Csv(format!("entrée ZIP illisible : {err}")))?;
        let name = entry
            .name()
            .map_err(|err| Error::Csv(format!("nom d'entrée ZIP illisible : {err}")))?
            .to_ascii_lowercase();
        if entry.is_dir() || name.starts_with("__macosx/") || !name.ends_with(".csv") {
            continue;
        }
        if entry.size() > MAX_ZIP_ENTRY_BYTES {
            return Err(Error::Csv(
                "fichier CSV dans l'archive trop volumineux (> 64 Mo)".into(),
            ));
        }
        let mut out = String::new();
        entry
            .take(MAX_ZIP_ENTRY_BYTES + 1)
            .read_to_string(&mut out)
            .map_err(|err| Error::Csv(format!("lecture du CSV dans l'archive impossible : {err}")))?;
        if out.len() as u64 > MAX_ZIP_ENTRY_BYTES {
            return Err(Error::Csv(
                "fichier CSV dans l'archive trop volumineux (> 64 Mo)".into(),
            ));
        }
        return Ok(out);
    }

    Err(Error::Csv(
        "aucun fichier .csv trouvé dans cette archive ZIP".into(),
    ))
}

pub fn preview_csv_file(path: &Path) -> Result<CsvPreview> {
    let raw = read_csv_or_zip_file(path)?;
    preview_csv_text(&raw)
}

pub fn preview_csv_text(text: &str) -> Result<CsvPreview> {
    let parsed = parse_csv_universal(text)?;
    let total_items = parsed.items.len() as u64;
    let logins_count = parsed
        .items
        .iter()
        .filter(|it| it.kind == ItemKind::Login)
        .count() as u64;
    let with_totp = parsed
        .items
        .iter()
        .filter(|it| it.totp_uri.is_some())
        .count() as u64;
    let with_notes = parsed
        .items
        .iter()
        .filter(|it| !it.notes.trim().is_empty())
        .count() as u64;
    let favorites_count = parsed.items.iter().filter(|it| it.favorite).count() as u64;
    let sample_titles = parsed
        .items
        .iter()
        .take(5)
        .map(|it| it.title.clone())
        .collect();
    Ok(CsvPreview {
        source_id: parsed.source_id.to_string(),
        source_label: parsed.source_label.to_string(),
        total_items,
        logins_count,
        with_totp,
        with_notes,
        favorites_count,
        skipped_empty: parsed.skipped_empty,
        sample_titles,
    })
}

pub fn parse_1password_csv(text: &str) -> Result<Vec<ItemDraft>> {
    Ok(parse_csv_universal(text)?.items)
}

pub(crate) fn parse_csv_universal(text: &str) -> Result<ParsedCsv> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(Error::Csv("fichier CSV vide".into()));
    }

    let delimiter = detect_delimiter(trimmed);
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .flexible(true)
        .trim(csv::Trim::All)
        .from_reader(trimmed.as_bytes());
    let headers = reader
        .headers()
        .map_err(|err| Error::Csv(err.to_string()))?
        .iter()
        .map(|header| header.trim().trim_start_matches('\u{feff}').to_ascii_lowercase())
        .collect::<Vec<_>>();
    if headers.is_empty() {
        return Err(Error::Csv("en-tête manquant".into()));
    }

    let (source_id, source_label) = detect_source(&headers);

    let title_col = optional_column(&headers, &["title", "name", "titre", "nom", "account", "site"]);
    let url_col = optional_column(
        &headers,
        &[
            "url",
            "website",
            "urls",
            "login_uri",
            "uri",
            "web address",
            "site web",
            "adresse",
            "origin",
        ],
    );
    let user_col = optional_column(
        &headers,
        &[
            "username",
            "login_username",
            "login",
            "user",
            "nom d'utilisateur",
            "identifiant",
            "utilisateur",
            "username1",
        ],
    );
    let email_col = optional_column(&headers, &["email", "e-mail", "adresse e-mail", "username2"]);
    let password_col = optional_column(
        &headers,
        &["password", "login_password", "mot de passe", "pass", "pwd"],
    );
    let notes_col = optional_column(
        &headers,
        &["notes", "note", "extra", "comment", "comments", "commentaires"],
    );
    let otp_col = optional_column(
        &headers,
        &[
            "otpauth",
            "otp",
            "totp",
            "login_totp",
            "otpsecret",
            "otp_secret",
            "totp_secret",
            "one-time password",
            "one time password",
            "onetimepassword",
            "mot de passe à usage unique",
            "mot de passe a usage unique",
            "2fa",
            "code 2fa",
            "verification code",
        ],
    );
    let type_col = optional_column(&headers, &["type", "item_type"]);
    let folder_col = optional_column(
        &headers,
        &["folder", "grouping", "group", "category", "vault", "dossier", "catégorie", "categorie"],
    );
    let tags_col = optional_column(&headers, &["tags", "tag", "étiquettes", "etiquettes"]);
    let fav_col = optional_column(&headers, &["favorite", "fav", "favori", "starred"]);

    // Require credible password-export columns so arbitrary CSV files (e.g. bank statements)
    // are never accepted or suggested as password exports.
    let has_credential_signal = password_col.is_some()
        || (url_col.is_some() && (user_col.is_some() || email_col.is_some()))
        || (title_col.is_some() && (user_col.is_some() || otp_col.is_some()));
    if !has_credential_signal {
        return Err(Error::Csv(
            "colonnes de mots de passe introuvables (attendu : url, username/email, password ou title)"
                .into(),
        ));
    }

    let mut items = Vec::new();
    let mut skipped_empty = 0u64;

    for record in reader.records() {
        let record = record.map_err(|err| Error::Csv(err.to_string()))?;
        let raw_title = field(&record, title_col).unwrap_or_default();
        let raw_url = field(&record, url_col).unwrap_or_default();
        let primary_user = field(&record, user_col).unwrap_or_default();
        let fallback_email = field(&record, email_col).unwrap_or_default();
        let username = if !primary_user.is_empty() {
            primary_user
        } else {
            fallback_email
        };
        let password = field(&record, password_col).unwrap_or_default();
        let notes = field(&record, notes_col).unwrap_or_default();

        if raw_title.is_empty()
            && raw_url.is_empty()
            && username.is_empty()
            && password.is_empty()
            && notes.is_empty()
        {
            skipped_empty += 1;
            continue;
        }

        let urls = split_urls(&raw_url);
        let resolved_title = if !raw_title.is_empty() {
            raw_title
        } else if let Some(first_url) = urls.first() {
            title_from_url(first_url)
        } else if !username.is_empty() {
            username.clone()
        } else {
            "Sans titre".into()
        };

        let raw_otp = field(&record, otp_col)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                record
                    .iter()
                    .map(str::trim)
                    .find(|cell| cell.to_ascii_lowercase().starts_with("otpauth://"))
                    .map(str::to_string)
            })
            .unwrap_or_default();
        let normalized_otp = if raw_otp.is_empty() {
            None
        } else {
            let candidate = crate::import_1pux::normalize_totp(&raw_otp, &resolved_title, &username);
            if crate::totp::totp_now(&candidate).is_ok() {
                Some(Zeroizing::new(candidate))
            } else {
                None
            }
        };

        let mut tags = Vec::new();
        if let Some(folder) = field(&record, folder_col) {
            for part in folder.split(['/', '\\', ',']) {
                let clean = part.trim();
                if !clean.is_empty()
                    && !clean.eq_ignore_ascii_case("root")
                    && !clean.eq_ignore_ascii_case("personal")
                    && !clean.eq_ignore_ascii_case("personnel")
                    && !tags.iter().any(|t: &String| t.eq_ignore_ascii_case(clean))
                {
                    tags.push(clean.to_string());
                }
            }
        }
        if let Some(raw_tags) = field(&record, tags_col) {
            for part in raw_tags.split([',', ';']) {
                let clean = part.trim();
                if !clean.is_empty()
                    && !tags.iter().any(|t: &String| t.eq_ignore_ascii_case(clean))
                {
                    tags.push(clean.to_string());
                }
            }
        }

        let favorite = field(&record, fav_col)
            .map(|v| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "oui"))
            .unwrap_or(false);

        let kind = parse_kind(&field(&record, type_col).unwrap_or_default());

        items.push(ItemDraft {
            id: None,
            kind,
            title: resolved_title,
            urls,
            username,
            password: Zeroizing::new(password),
            totp_uri: normalized_otp,
            notes: Zeroizing::new(notes),
            custom_fields: Vec::<CustomField>::new(),
            tags,
            favorite,
            attachments: Vec::new(),
            passkeys: Vec::new(),
        });
    }

    Ok(ParsedCsv {
        source_id,
        source_label,
        items,
        skipped_empty,
    })
}

fn detect_delimiter(text: &str) -> u8 {
    let first_line = text.lines().next().unwrap_or("");
    let mut in_quotes = false;
    let mut commas = 0usize;
    let mut semicolons = 0usize;
    for ch in first_line.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            ',' if !in_quotes => commas += 1,
            ';' if !in_quotes => semicolons += 1,
            _ => {}
        }
    }
    if semicolons > commas { b';' } else { b',' }
}

fn detect_source(headers: &[String]) -> (&'static str, &'static str) {
    let has = |name: &str| headers.iter().any(|h| h == name);

    if has("login_uri") || has("login_username") || has("login_password") || has("login_totp") {
        return ("bitwarden", "Bitwarden");
    }
    if has("httprealm") || has("formactionorigin") || has("timepasswordchanged") {
        return ("firefox", "Firefox");
    }
    if has("extra") && has("grouping") && has("fav") {
        return ("lastpass", "LastPass");
    }
    if has("otpsecret") || (has("username2") && has("username3")) {
        return ("dashlane", "Dashlane");
    }
    if has("group") && has("title") && has("username") && has("password") {
        return ("keepass", "KeePassXC / KeePass");
    }
    if has("cardholdername") || (has("full_name") && has("address1")) {
        return ("nordpass", "NordPass");
    }
    if has("vault") && has("totp") && has("name") {
        return ("protonpass", "Proton Pass");
    }
    if (has("title") || has("titre"))
        && has("url")
        && (has("username") || has("nom d'utilisateur"))
        && (has("password") || has("mot de passe"))
        && has("otpauth")
        && !has("archived")
        && !has("tags")
    {
        return ("apple", "Safari / Apple Mots de passe");
    }
    if has("title") && (has("archived") || has("tags") || has("type")) {
        return ("1password", "1Password");
    }
    if has("name") && has("url") && has("username") && has("password") {
        return ("chrome", "Chrome / Brave / Edge");
    }
    ("csv", "Export CSV")
}

fn split_urls(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for piece in raw.split(['\n', '\r']) {
        let trimmed = piece.trim();
        if trimmed.is_empty() {
            continue;
        }
        // Only split on commas when multiple http(s) URLs are joined in one cell.
        if trimmed.contains(",http") || trimmed.contains(", http") {
            for sub in trimmed.split(',') {
                let s = sub.trim();
                if !s.is_empty() && !out.iter().any(|u: &String| u.eq_ignore_ascii_case(s)) {
                    out.push(s.to_string());
                }
            }
        } else if !out.iter().any(|u: &String| u.eq_ignore_ascii_case(trimmed)) {
            out.push(trimmed.to_string());
        }
    }
    out
}

fn title_from_url(raw_url: &str) -> String {
    let trimmed = raw_url.trim();
    let candidate = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    let host = Url::parse(&candidate)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_else(|| trimmed.to_string());
    let mut clean = host.trim_end_matches('.').to_ascii_lowercase();
    for prefix in [
        "www.",
        "accounts.",
        "account.",
        "login.",
        "signin.",
        "auth.",
        "sso.",
        "id.",
        "my.",
        "app.",
    ] {
        if let Some(stripped) = clean.strip_prefix(prefix) {
            if stripped.contains('.') {
                clean = stripped.to_string();
            }
        }
    }
    let label = clean.split('.').next().unwrap_or(&clean);
    if label.is_empty() {
        return "Sans titre".into();
    }
    let mut chars = label.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => "Sans titre".into(),
    }
}

fn optional_column(headers: &[String], names: &[&str]) -> Option<usize> {
    headers
        .iter()
        .position(|header| names.contains(&header.as_str()))
}

fn field(record: &csv::StringRecord, index: Option<usize>) -> Option<String> {
    index
        .and_then(|index| record.get(index))
        .map(str::trim)
        .map(str::to_string)
}

fn parse_kind(value: &str) -> ItemKind {
    let value = value.to_ascii_lowercase();
    if value.contains("note") {
        ItemKind::SecureNote
    } else if value.contains("card") || value.contains("credit") || value.contains("carte") {
        ItemKind::Card
    } else if value.contains("identity") || value.contains("identit") {
        ItemKind::Identity
    } else if value.contains("api") {
        ItemKind::Api
    } else if value.contains("ssh") {
        ItemKind::Ssh
    } else if value.contains("server") || value.contains("serveur") {
        ItemKind::Server
    } else if value.contains("database") || value.contains("base de donn") {
        ItemKind::Database
    } else if value.contains("wifi") || value.contains("wireless") {
        ItemKind::Wifi
    } else if value.contains("bank") || value.contains("banque") {
        ItemKind::Bank
    } else if value.contains("license") || value.contains("licence") {
        ItemKind::License
    } else {
        ItemKind::Login
    }
}
