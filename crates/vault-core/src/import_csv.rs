use crate::error::{Error, Result};
use crate::model::{CustomField, ItemDraft, ItemKind};
use zeroize::Zeroizing;

pub fn parse_1password_csv(text: &str) -> Result<Vec<ItemDraft>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut reader = csv::ReaderBuilder::new()
        .flexible(true)
        .trim(csv::Trim::All)
        .from_reader(text.as_bytes());
    let headers = reader
        .headers()
        .map_err(|err| Error::Csv(err.to_string()))?
        .iter()
        .map(|header| header.to_ascii_lowercase())
        .collect::<Vec<_>>();
    if headers.is_empty() {
        return Err(Error::Csv("en-tête manquant".into()));
    }
    let title_col = column(&headers, &["title", "name"])?;
    let url_col = optional_column(&headers, &["url", "website", "urls"]);
    let user_col = optional_column(&headers, &["username", "email", "login"]);
    let password_col = optional_column(&headers, &["password"]);
    let notes_col = optional_column(&headers, &["notes", "note"]);
    let otp_col = optional_column(
        &headers,
        &[
            "otpauth",
            "otp",
            "totp",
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
    let type_col = optional_column(&headers, &["type", "category"]);

    let mut items = Vec::new();
    for record in reader.records() {
        let record = record.map_err(|err| Error::Csv(err.to_string()))?;
        let title = field(&record, Some(title_col)).unwrap_or_default();
        if title.is_empty()
            && field(&record, user_col).unwrap_or_default().is_empty()
            && field(&record, password_col).unwrap_or_default().is_empty()
        {
            continue;
        }
        let url = field(&record, url_col).unwrap_or_default();
        let username = field(&record, user_col).unwrap_or_default();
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
        let resolved_title = if title.is_empty() {
            "Sans titre".into()
        } else {
            title
        };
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
        items.push(ItemDraft {
            id: None,
            kind: parse_kind(&field(&record, type_col).unwrap_or_default()),
            title: resolved_title,
            urls: if url.is_empty() { Vec::new() } else { vec![url] },
            username,
            password: Zeroizing::new(field(&record, password_col).unwrap_or_default()),
            totp_uri: normalized_otp,
            notes: Zeroizing::new(field(&record, notes_col).unwrap_or_default()),
            custom_fields: Vec::<CustomField>::new(),
            tags: Vec::new(),
            favorite: false,
            attachments: Vec::new(),
            passkeys: Vec::new(),
        });
    }
    Ok(items)
}

fn column(headers: &[String], names: &[&str]) -> Result<usize> {
    optional_column(headers, names).ok_or_else(|| Error::Csv(format!("colonne manquante : {names:?}")))
}

fn optional_column(headers: &[String], names: &[&str]) -> Option<usize> {
    headers.iter().position(|header| names.contains(&header.as_str()))
}

fn field(record: &csv::StringRecord, index: Option<usize>) -> Option<String> {
    index.and_then(|index| record.get(index)).map(str::trim).map(str::to_string)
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
