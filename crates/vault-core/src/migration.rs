//! Identity matching shared by 1Password archives and Apple Credential Exchange.
use chrono::{Datelike, Local, TimeZone};

use crate::error::{Error, Result};
use crate::model::{Item, ItemDraft, ItemKind, Passkey, normalize_host};

const MONTH_NAMES: [&str; 12] = [
    "janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre", "novembre",
    "décembre",
];

// Older imports copied the login timestamp to undated passkeys. Do not present an
// exact match with an import marker as a verified creation date.
fn matches_import_tag(date: chrono::DateTime<Local>, tags: &[String]) -> bool {
    tags.iter().filter_map(|tag| tag.trim().strip_prefix("Imported ")).any(|marker| {
        let local = date.naive_local();
        let utc = date.naive_utc();
        [local, utc].into_iter().any(|time| {
            let suffix = time.format("%-d %Y %H:%M:%S").to_string();
            marker == format!("{} {suffix}", MONTH_NAMES[time.month0() as usize])
                || marker == format!("{} {suffix}", time.format("%B"))
        })
    })
}

/// Use the same evidence for display and for repairing a legacy import.
pub fn passkey_creation_seconds(stamp: Option<u64>, tags: &[String]) -> Option<u64> {
    let raw = stamp?;
    let seconds = if raw > 100_000_000_000 { raw / 1000 } else { raw };
    if seconds == 0 {
        return None;
    }
    let date = Local.timestamp_opt(i64::try_from(seconds).ok()?, 0).single()?;
    (!matches_import_tag(date, tags)).then_some(seconds)
}

fn normalized_id(value: &str) -> String {
    value
        .trim_end_matches('=')
        .replace('+', "-")
        .replace('/', "_")
}

fn same_key(left: &Passkey, right: &Passkey) -> bool {
    left.rp_id.eq_ignore_ascii_case(&right.rp_id)
        && !left.credential_id.is_empty()
        && normalized_id(&left.credential_id) == normalized_id(&right.credential_id)
}

pub(crate) fn matching_key(keys: &[Passkey], incoming: &Passkey) -> Result<Option<usize>> {
    if incoming.rp_id.is_empty()
        || incoming.credential_id.is_empty()
        || incoming.private_key_pkcs8_b64.is_empty()
        || incoming.user_handle_b64.is_empty()
    {
        return Err(Error::Message(
            "Incomplete passkey. The source must include the key and its identifiers.".into(),
        ));
    }
    let mut matches = keys.iter().enumerate().filter(|(_, key)| same_key(key, incoming));
    if let Some((index, saved)) = matches.next() {
        if matches.next().is_some() {
            return Err(Error::AmbiguousImport);
        }
        if normalized_id(&saved.user_handle_b64) != normalized_id(&incoming.user_handle_b64)
            || zeroize::Zeroizing::new(normalized_id(&saved.private_key_pkcs8_b64))
                != zeroize::Zeroizing::new(normalized_id(&incoming.private_key_pkcs8_b64))
        {
            return Err(Error::Message(
                "Conflicting passkey. The saved key was not replaced.".into(),
            ));
        }
        return Ok(Some(index));
    }
    Ok(None)
}

pub(crate) enum KeyMerge {
    Added,
    DateRepaired,
    Unchanged,
}

pub(crate) fn merge_key(
    keys: &mut Vec<Passkey>,
    incoming: Passkey,
    tags: &[String],
) -> Result<KeyMerge> {
    let Some(index) = matching_key(keys, &incoming)? else {
        keys.push(incoming);
        return Ok(KeyMerge::Added);
    };
    let saved = &mut keys[index];
    if let Some(seconds) = passkey_creation_seconds(incoming.created_at_unix, tags)
        && passkey_creation_seconds(saved.created_at_unix, tags).is_none()
    {
        saved.created_at_unix = Some(seconds);
        return Ok(KeyMerge::DateRepaired);
    }
    Ok(KeyMerge::Unchanged)
}

pub(crate) fn unique_keys(draft: &mut ItemDraft) -> Result<u64> {
    let mut skipped = 0;
    for key in std::mem::take(&mut draft.passkeys) {
        if !matches!(merge_key(&mut draft.passkeys, key, &draft.tags)?, KeyMerge::Added) {
            skipped += 1;
        }
    }
    Ok(skipped)
}

fn site_matches(item: &Item, draft: &ItemDraft) -> bool {
    item.urls
        .iter()
        .filter_map(|url| normalize_host(url))
        .any(|host| {
            draft
                .urls
                .iter()
                .filter_map(|url| normalize_host(url))
                .any(|other| other == host)
                || draft.passkeys.iter().any(|key| {
                    let rp = key.rp_id.to_ascii_lowercase();
                    host == rp || host.ends_with(&format!(".{rp}"))
                })
        })
}

pub(crate) fn conflicting_fields(item: &Item, draft: &ItemDraft) -> bool {
    (!item.password.is_empty() && !draft.password.is_empty() && item.password != draft.password)
        || (item.totp_uri.is_some() && draft.totp_uri.is_some() && item.totp_uri != draft.totp_uri)
        || (!item.notes.is_empty() && !draft.notes.is_empty() && item.notes != draft.notes)
        // An incoming tag must not turn a trusted date into an import marker,
        // either on this run or on a later replay.
        || (!draft.tags.is_empty() && item.passkeys.iter().any(|key| {
            passkey_creation_seconds(key.created_at_unix, &item.tags).is_some()
                && passkey_creation_seconds(key.created_at_unix, &draft.tags).is_none()
        }))
        || draft.custom_fields.iter().any(|field| {
            item.custom_fields.iter().any(|saved| {
                saved.section == field.section
                    && saved.name == field.name
                    && saved.kind == field.kind
                    && saved.value != field.value
            })
        })
}

pub(crate) fn find_item(
    items: &[Item],
    draft: &ItemDraft,
    vault: Option<uuid::Uuid>,
    attachments_only: bool,
) -> Result<Option<usize>> {
    let username = draft.username.trim();
    let title = draft.title.trim();
    let mut best = None;
    let mut ambiguous = false;
    for (index, item) in items.iter().enumerate() {
        if vault.is_some_and(|id| id != item.vault_id) {
            continue;
        }
        let key_match = draft
            .passkeys
            .iter()
            .any(|key| item.passkeys.iter().any(|old| same_key(old, key)));
        let same_title = !title.is_empty() && title.eq_ignore_ascii_case(item.title.trim());
        let old_user = item.username.trim();
        let same_user = !username.is_empty() && username.eq_ignore_ascii_case(old_user);
        if !key_match && !same_title && !same_user {
            continue;
        }
        let same_site = site_matches(item, draft);
        let has_site = |urls: &[String]| urls.iter().any(|url| !url.trim().is_empty());
        let site_conflict = has_site(&item.urls)
            && (has_site(&draft.urls) || !draft.passkeys.is_empty())
            && !same_site;

        let score = if key_match {
            4
        } else if site_conflict {
            continue;
        } else if item.kind == draft.kind && same_user && (same_site || same_title) {
            if same_title && same_site { 3 } else { 2 }
        } else if item.kind == draft.kind
            && same_title
            && (username.is_empty() || old_user.is_empty())
        {
            1
        } else if attachments_only
            && same_title
            && !draft.attachments.is_empty()
            && !has_site(&item.urls)
            && !has_site(&draft.urls)
            && (draft.kind != ItemKind::Login
                || (!item.password.is_empty() && item.password == draft.password))
        {
            // Legacy documents can be stored as logins. Only the files may cross types.
            1
        } else {
            continue;
        };
        match best {
            Some((prior, _)) if prior > score => (),
            Some((prior, _)) if prior == score => ambiguous = true,
            _ => {
                best = Some((score, index));
                ambiguous = false;
            }
        }
    }
    if ambiguous {
        return Err(Error::AmbiguousImport);
    }
    Ok(best.map(|(_, index)| index))
}
