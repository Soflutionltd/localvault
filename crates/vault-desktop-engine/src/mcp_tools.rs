//! Write tools of the MCP bridge (`crates/vault-mcp`). Every command here starts with `mcp_`, is accepted only from
//! an MCP client, and follows the same rules, enforced in the app rather than by the agent:
//! - a change is applied only when the call carries `confirm: true`; without it, nothing changes and the reply is
//!   the plan to show the person;
//! - vault roles are checked on every call: read-only vaults refuse changes, autofill-only vaults stay unreadable;
//! - no tool returns a password, except `mcp_get_field`, which returns the one field asked for;
//! - every call that reads a secret or changes something is written to the activity log (kind "agent").
//!
//! Permission checks run against the resolved vault inside each store callback.

use super::mcp_policy::{Access, Permission};
use super::*;

pub(crate) const AGENT_ACTIVITY_KIND: &str = "agent";
/// IPC frames are capped at 8 MiB and attachments travel base64-encoded (4/3 larger).
const AGENT_MAX_ATTACHMENT_BYTES: usize = 5 * 1024 * 1024;
const PASSWORD_HISTORY_SECTION: &str = "Anciens mots de passe";
const PASSWORD_HISTORY_KEEP: usize = 5;
const DEFAULT_GENERATED_LENGTH: usize = 24;

pub(crate) fn is_agent_command(cmd: &str) -> bool {
    cmd.starts_with("mcp_")
}

/// The system prompt's text ("LocalVault essaie de …") when this call must wait for Touch ID, or `None`.
/// Changes wait only once confirmed (the plan itself changes nothing); reads of a file wait on every call.
pub(crate) fn touch_reason(cmd: &str, request: &Value) -> Option<&'static str> {
    match cmd {
        "mcp_delete_item" if flag(request, "permanent") && flag(request, "confirm") => {
            Some("laisser un agent supprimer définitivement une fiche")
        }
        "mcp_move_item" if flag(request, "confirm") => {
            Some("laisser un agent déplacer une fiche vers un autre coffre")
        }
        "mcp_get_attachment" => Some("laisser un agent lire une pièce jointe"),
        _ => None,
    }
}

pub(crate) fn handle(state: &AppState, cmd: &str, request: &Value, access: &mut Access) -> Result<Value, String> {
    let mut result = match cmd {
        "mcp_create_item" => create_item(state, request, access),
        "mcp_update_item" => update_item(state, request, access),
        "mcp_set_password" => set_password(state, request, access),
        "mcp_move_item" => move_or_copy(state, request, false, access),
        "mcp_copy_item" => move_or_copy(state, request, true, access),
        "mcp_archive_item" => archive_item(state, request, access),
        "mcp_restore_item" => restore_item(state, request, access),
        "mcp_delete_item" => delete_item(state, request, access),
        "mcp_add_attachment" => add_attachment(state, request, access),
        "mcp_get_attachment" => get_attachment(state, request, access),
        "mcp_get_field" => get_field(state, request, access),
        "mcp_search_archived_titles" => {
            let vault_id = required_uuid(request, "vault_id")?;
            let query = text(request, "query").ok_or("Missing archive search term")?;
            let account_id = find_account_for_vault(state, vault_id)?;
            with_account_store(state, &account_id, |store| {
                if !agents_may_read(store, vault_id) || !access.searchable(vault_id) {
                    return Err("Archive search denied".into());
                }
                let titles = ui(store.search_archived_titles(vault_id, query))?;
                Ok(json!({ "titles": titles }))
            })
        }
        "mcp_password_health" => password_health(state, access),
        "mcp_audit_log" => audit_log(state, request, access),
        other => Err(format!("commande inconnue : {other}")),
    }?;
    if result["status"] == "plan" {
        result["waits_for_touch_id"] = json!(access.waits);
    }
    Ok(result)
}

/// Records an agent access in the item's account activity log. Logging must never block the action itself.
pub(crate) fn record_agent_access(store: &Store, action: &str, item: &Item) {
    let _ = store.record_activity(
        AGENT_ACTIVITY_KIND,
        &item.title,
        action,
        Some(item.id),
        Some(item.vault_id),
    );
}

fn flag(request: &Value, key: &str) -> bool {
    request.get(key).and_then(Value::as_bool) == Some(true)
}

fn text<'a>(request: &'a Value, key: &str) -> Option<&'a str> {
    request
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn required_uuid(request: &Value, key: &str) -> Result<Uuid, String> {
    parse_uuid(text(request, key).ok_or_else(|| format!("{key} manquant"))?)
}

fn string_list(request: &Value, key: &str) -> Option<Vec<String>> {
    request.get(key).and_then(Value::as_array).map(|entries| {
        entries
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .collect()
    })
}

/// The reply to an unconfirmed change: what would happen, and how to apply it.
fn plan(summary: String, changes: Vec<String>, waits_for_touch_id: bool) -> Value {
    json!({
        "status": "plan",
        "applied": false,
        "summary": summary,
        "changes": changes,
        "waits_for_touch_id": waits_for_touch_id,
        "next": "Nothing was changed. Show this plan to the user; once they agree, call the same tool again with the same arguments and confirm: true.",
    })
}

fn applied(summary: String, extra: Value) -> Value {
    let mut reply = json!({ "status": "applied", "applied": true, "summary": summary });
    if let (Some(target), Some(source)) = (reply.as_object_mut(), extra.as_object()) {
        for (key, value) in source {
            target.insert(key.clone(), value.clone());
        }
    }
    reply
}

fn vault_name(store: &Store, vault_id: Uuid) -> String {
    store
        .list_vaults()
        .ok()
        .and_then(|vaults| vaults.into_iter().find(|vault| vault.id == vault_id))
        .map(|vault| vault.name)
        .unwrap_or_else(|| vault_id.to_string())
}

fn require_writable(store: &Store, vault_id: Uuid) -> Result<(), String> {
    match ui(store.agent_access(vault_id))? {
        vault_core::AgentAccess::Write => {}
        vault_core::AgentAccess::Read => {
            return Err(format!(
                "le coffre « {} » est en lecture seule pour les agents IA",
                vault_name(store, vault_id)
            ));
        }
        vault_core::AgentAccess::None => return Err(closed_to_agents(store, vault_id)),
    }
    let role = ui(store.vault_role(vault_id))?;
    if role.can_write() {
        Ok(())
    } else {
        Err(format!(
            "le coffre « {} » est en lecture seule pour vous : modification refusée",
            vault_name(store, vault_id)
        ))
    }
}

/// Whether AI agents may see the vault at all.
pub(crate) fn agents_may_read(store: &Store, vault_id: Uuid) -> bool {
    store
        .agent_access(vault_id)
        .is_ok_and(|access| access != vault_core::AgentAccess::None)
}

fn closed_to_agents(store: &Store, vault_id: Uuid) -> String {
    format!(
        "le coffre « {} » est fermé aux agents IA",
        vault_name(store, vault_id)
    )
}

fn require_readable_secrets(store: &Store, vault_id: Uuid) -> Result<(), String> {
    if !agents_may_read(store, vault_id) {
        return Err(closed_to_agents(store, vault_id));
    }
    let role = ui(store.vault_role(vault_id))?;
    if role.can_reveal_secret() {
        Ok(())
    } else {
        Err(format!(
            "le coffre « {} » est en remplissage seul : ses secrets restent illisibles pour un agent",
            vault_name(store, vault_id)
        ))
    }
}

/// Password rules from `generate`: `{ "length": 24, "symbols": true, "digits": true }`.
fn password_options(spec: &Value) -> Result<PasswordOptions, String> {
    let length = match spec.get("length") {
        None | Some(Value::Null) => DEFAULT_GENERATED_LENGTH,
        Some(value) => value
            .as_u64()
            .and_then(|raw| usize::try_from(raw).ok())
            .ok_or("generate.length doit être un nombre entier")?,
    };
    let rule = |key: &str| spec.get(key).and_then(Value::as_bool).unwrap_or(true);
    Ok(PasswordOptions {
        length,
        lower: rule("lowercase"),
        upper: rule("uppercase"),
        digits: rule("digits"),
        symbols: rule("symbols"),
    })
}

enum NewPassword {
    Keep,
    Given(Zeroizing<String>),
    Generated(PasswordOptions),
}

impl NewPassword {
    fn from_request(request: &Value) -> Result<Self, String> {
        let given = request.get("password").and_then(Value::as_str);
        let generate = request.get("generate").filter(|value| !value.is_null());
        match (given, generate) {
            (Some(_), Some(_)) => Err("donnez password ou generate, pas les deux".into()),
            (Some(value), None) => Ok(Self::Given(Zeroizing::new(value.to_string()))),
            (None, Some(spec)) => {
                let options = password_options(spec)?;
                // Fail at the plan rather than after confirmation when the rules are impossible.
                ui(generate_password(options))?;
                Ok(Self::Generated(options))
            }
            (None, None) => Ok(Self::Keep),
        }
    }

    fn describe(&self) -> String {
        match self {
            Self::Keep => "Password: unchanged".into(),
            Self::Given(value) => format!(
                "Password: set to the value provided ({} characters)",
                value.chars().count()
            ),
            Self::Generated(options) => format!(
                "Password: generated by LocalVault ({} characters{}), never shown",
                options.length,
                if options.symbols { ", with symbols" } else { "" }
            ),
        }
    }

    fn resolve(self) -> Result<Option<Zeroizing<String>>, String> {
        match self {
            Self::Keep => Ok(None),
            Self::Given(value) => Ok(Some(value)),
            Self::Generated(options) => Ok(Some(Zeroizing::new(ui(generate_password(options))?))),
        }
    }
}

fn custom_fields_from(request: &Value) -> Option<Vec<CustomField>> {
    request.get("custom_fields").and_then(Value::as_array).map(|entries| {
        entries
            .iter()
            .filter_map(|entry| {
                let name = entry.get("name").and_then(Value::as_str)?.trim();
                if name.is_empty() {
                    return None;
                }
                Some(CustomField {
                    name: name.to_string(),
                    value: Zeroizing::new(
                        entry.get("value").and_then(Value::as_str).unwrap_or("").to_string(),
                    ),
                    kind: entry.get("kind").and_then(Value::as_str).unwrap_or("text").to_string(),
                    section: entry.get("section").and_then(Value::as_str).unwrap_or("").to_string(),
                })
            })
            .collect()
    })
}

fn draft_from(item: &Item) -> ItemDraft {
    ItemDraft {
        id: Some(item.id),
        kind: item.kind,
        title: item.title.clone(),
        urls: item.urls.clone(),
        username: item.username.clone(),
        password: item.password.clone(),
        totp_uri: item.totp_uri.clone(),
        notes: item.notes.clone(),
        custom_fields: item.custom_fields.clone(),
        tags: item.tags.clone(),
        favorite: item.favorite,
        attachments: item.attachments.clone(),
        passkeys: item.passkeys.clone(),
    }
}

fn create_item(state: &AppState, request: &Value, access: &mut Access) -> Result<Value, String> {
    let title = text(request, "title").ok_or("title manquant")?.to_string();
    let kind = match text(request, "kind") {
        Some(raw) => ItemKind::parse(raw).ok_or_else(|| format!("type de fiche inconnu : {raw}"))?,
        None => ItemKind::Login,
    };
    let requested_vault = text(request, "vault_id").map(parse_uuid).transpose()?;
    let account_id = match requested_vault {
        Some(vault_id) => find_account_for_vault(state, vault_id)?,
        None => resolve_account_id(state, None),
    };
    let username = text(request, "username").unwrap_or("").to_string();
    let urls = string_list(request, "urls").unwrap_or_default();
    let tags = string_list(request, "tags").unwrap_or_default();
    let notes = request.get("notes").and_then(Value::as_str).unwrap_or("").to_string();
    let custom_fields = custom_fields_from(request).unwrap_or_default();
    let totp_uri = text(request, "totp_uri")
        .map(|raw| normalize_totp_uri(raw, &title, &username))
        .transpose()?;
    let password = NewPassword::from_request(request)?;
    let confirmed = flag(request, "confirm");

    with_account_store_mut(state, &account_id, |store| {
        // A plan must not write: the personal vault is only created once the change is confirmed.
        let existing_personal = ui(store.list_vaults())?
            .into_iter()
            .find(|vault| vault.kind == VaultKind::Personal)
            .map(|vault| vault.id);
        access.require(requested_vault.or(existing_personal), &[Permission::Create], !confirmed)?;
        let vault_id = match (requested_vault, existing_personal) {
            (Some(vault_id), _) => Some(vault_id),
            (None, Some(personal)) => Some(personal),
            (None, None) if confirmed => Some(ui(store.ensure_personal_vault())?),
            (None, None) => None,
        };
        if let Some(vault_id) = vault_id {
            require_writable(store, vault_id)?;
        }
        let summary = format!(
            "Create the {} item “{}” in the vault “{}”",
            kind.as_str(),
            title,
            vault_id.map_or_else(|| "Personnel (created with it)".to_string(), |id| vault_name(store, id))
        );
        if !confirmed {
            let mut changes = Vec::new();
            if !username.is_empty() {
                changes.push(format!("Username: {username}"));
            }
            if !urls.is_empty() {
                changes.push(format!("Addresses: {}", urls.join(", ")));
            }
            changes.push(password.describe());
            if totp_uri.is_some() {
                changes.push("Two-factor code: set".into());
            }
            if !notes.is_empty() {
                changes.push(format!("Notes: {} characters", notes.chars().count()));
            }
            for field in &custom_fields {
                changes.push(format!("Field “{}”: set", field.name));
            }
            if !tags.is_empty() {
                changes.push(format!("Tags: {}", tags.join(", ")));
            }
            return Ok(plan(summary, changes, false));
        }
        let draft = ItemDraft {
            id: None,
            kind,
            title: title.clone(),
            urls,
            username,
            password: password.resolve()?.unwrap_or_else(|| Zeroizing::new(String::new())),
            totp_uri: totp_uri.map(Zeroizing::new),
            notes: Zeroizing::new(notes),
            custom_fields,
            tags,
            favorite: false,
            attachments: Vec::new(),
            passkeys: Vec::new(),
        };
        let vault_id = vault_id.ok_or("coffre de destination introuvable")?;
        let saved = ui(store.with_origin(vault_core::ItemOrigin::Agent, |store| store.put_item(vault_id, draft)))?;
        record_agent_access(store, "created by an agent", &saved);
        Ok(applied(summary, json!({ "item_id": saved.id, "vault_id": saved.vault_id })))
    })
}

fn update_item(state: &AppState, request: &Value, access: &mut Access) -> Result<Value, String> {
    let item_id = required_uuid(request, "item_id")?;
    if request.get("password").is_some() || request.get("generate").is_some() {
        return Err("changez le mot de passe avec set_password, qui garde l'ancien dans l'historique".into());
    }
    let confirmed = flag(request, "confirm");
    with_item_store_mut(state, item_id, |store| {
        let item = ui(store.get_item(item_id))?;
        require_writable(store, item.vault_id)?;
        access.require(Some(item.vault_id), &[Permission::Edit], !confirmed)?;
        let mut draft = draft_from(&item);
        let mut changes = Vec::new();
        if let Some(title) = text(request, "title")
            && title != item.title
        {
            changes.push(format!("Title: “{}” → “{}”", item.title, title));
            draft.title = title.to_string();
        }
        if let Some(username) = request.get("username").and_then(Value::as_str) {
            let username = username.trim();
            if username != item.username {
                changes.push(format!("Username: “{}” → “{}”", item.username, username));
                draft.username = username.to_string();
            }
        }
        if let Some(urls) = string_list(request, "urls")
            && urls != item.urls
        {
            changes.push(format!("Addresses: {} → {}", item.urls.join(", "), urls.join(", ")));
            draft.urls = urls;
        }
        if let Some(tags) = string_list(request, "tags")
            && tags != item.tags
        {
            changes.push(format!("Tags: {} → {}", item.tags.join(", "), tags.join(", ")));
            draft.tags = tags;
        }
        if let Some(notes) = request.get("notes").and_then(Value::as_str)
            && notes != item.notes.as_str()
        {
            changes.push(format!("Notes: replaced ({} characters)", notes.chars().count()));
            draft.notes = Zeroizing::new(notes.to_string());
        }
        if let Some(fields) = custom_fields_from(request) {
            changes.push(format!(
                "Custom fields: replaced ({} fields; earlier passwords kept)",
                fields.len()
            ));
            let history: Vec<CustomField> = item
                .custom_fields
                .iter()
                .filter(|field| field.section == PASSWORD_HISTORY_SECTION)
                .cloned()
                .collect();
            draft.custom_fields = fields
                .into_iter()
                .filter(|field| field.section != PASSWORD_HISTORY_SECTION)
                .chain(history)
                .collect();
        }
        if flag(request, "clear_totp") {
            if item.totp_uri.is_some() {
                changes.push("Two-factor code: removed".into());
                draft.totp_uri = None;
            }
        } else if let Some(raw) = text(request, "totp_uri") {
            let normalized = normalize_totp_uri(raw, &draft.title, &draft.username)?;
            changes.push(if item.totp_uri.is_some() {
                "Two-factor code: replaced".into()
            } else {
                "Two-factor code: set".into()
            });
            draft.totp_uri = Some(Zeroizing::new(normalized));
        }
        let summary = format!("Update the item “{}”", item.title);
        if changes.is_empty() {
            return Err("aucun changement : les valeurs données sont déjà celles de la fiche".into());
        }
        if !confirmed {
            return Ok(plan(summary, changes, false));
        }
        let saved = ui(store.with_origin(vault_core::ItemOrigin::Agent, |store| store.put_item(item.vault_id, draft)))?;
        record_agent_access(store, "updated by an agent", &saved);
        Ok(applied(summary, json!({ "item_id": saved.id, "changes": changes })))
    })
}

/// Today's date as YYYY-MM-DD (UTC), for naming earlier passwords.
fn today_utc() -> String {
    let days = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() / 86_400)
        .unwrap_or(0) as i64;
    // Civil-from-days (Howard Hinnant): days since 1970-01-01 to a Gregorian date.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

fn set_password(state: &AppState, request: &Value, access: &mut Access) -> Result<Value, String> {
    let item_id = required_uuid(request, "item_id")?;
    let password = NewPassword::from_request(request)?;
    if matches!(password, NewPassword::Keep) {
        return Err("donnez password, ou generate pour que LocalVault le crée".into());
    }
    let confirmed = flag(request, "confirm");
    with_item_store_mut(state, item_id, |store| {
        let item = ui(store.get_item(item_id))?;
        require_writable(store, item.vault_id)?;
        access.require(Some(item.vault_id), &[Permission::Edit], !confirmed)?;
        let summary = format!("Change the password of “{}”", item.title);
        if !confirmed {
            let mut changes = vec![password.describe()];
            if !item.password.is_empty() {
                changes.push(format!(
                    "The current password moves to the “{PASSWORD_HISTORY_SECTION}” section of the item (last {PASSWORD_HISTORY_KEEP} kept)"
                ));
            }
            return Ok(plan(summary, changes, false));
        }
        let new_password = password.resolve()?.ok_or("mot de passe manquant")?;
        let mut draft = draft_from(&item);
        if !item.password.is_empty() && item.password.as_str() != new_password.as_str() {
            draft.custom_fields.push(CustomField {
                name: format!("Mot de passe jusqu'au {}", today_utc()),
                value: item.password.clone(),
                kind: "password".into(),
                section: PASSWORD_HISTORY_SECTION.into(),
            });
            let history_count = draft
                .custom_fields
                .iter()
                .filter(|field| field.section == PASSWORD_HISTORY_SECTION)
                .count();
            let mut to_drop = history_count.saturating_sub(PASSWORD_HISTORY_KEEP);
            draft.custom_fields.retain(|field| {
                if to_drop > 0 && field.section == PASSWORD_HISTORY_SECTION {
                    to_drop -= 1;
                    false
                } else {
                    true
                }
            });
        }
        draft.password = new_password;
        let saved = ui(store.with_origin(vault_core::ItemOrigin::Agent, |store| store.put_item(item.vault_id, draft)))?;
        record_agent_access(store, "password changed by an agent", &saved);
        Ok(applied(summary, json!({ "item_id": saved.id })))
    })
}

fn move_or_copy(state: &AppState, request: &Value, copy: bool, access: &mut Access) -> Result<Value, String> {
    let item_id = required_uuid(request, "item_id")?;
    let target_vault = match text(request, "vault_id") {
        Some(raw) => Some(parse_uuid(raw)?),
        None if copy => None,
        None => return Err("vault_id manquant : le coffre de destination".into()),
    };
    let confirmed = flag(request, "confirm");
    let item_account = find_account_for_item(state, item_id)?;
    if let Some(vault_id) = target_vault
        && find_account_for_vault(state, vault_id)? != item_account
    {
        return Err("le coffre de destination appartient à un autre compte LocalVault : déplacez la fiche dans l'app".into());
    }
    with_account_store_mut(state, &item_account, |store| {
        let item = ui(store.get_item(item_id))?;
        // Moving or copying a secret out of an autofill-only vault would make it readable elsewhere.
        require_readable_secrets(store, item.vault_id)?;
        let destination = target_vault.unwrap_or(item.vault_id);
        require_writable(store, destination)?;
        if !copy {
            require_writable(store, item.vault_id)?;
            if destination == item.vault_id {
                return Err("la fiche est déjà dans ce coffre".into());
            }
        }
        let mut source = vec![Permission::Password];
        if !copy { source.push(Permission::Edit); }
        if item.totp_uri.is_some() { source.push(Permission::Totp); }
        if !item.attachments.is_empty() { source.push(Permission::Attachment); }
        // Check both sides before prompting. A copy cannot launder a denied secret.
        access.require(Some(item.vault_id), &source, true)?;
        access.require(Some(destination), &[Permission::Create], true)?;
        if confirmed {
            let from = access.require(Some(item.vault_id), &source, false);
            let to = access.require(Some(destination), &[Permission::Create], false);
            from?;
            to?;
        }
        let summary = format!(
            "{} “{}” from the vault “{}” to the vault “{}”",
            if copy { "Copy" } else { "Move" },
            item.title,
            vault_name(store, item.vault_id),
            vault_name(store, destination)
        );
        if !confirmed {
            let waits = access.waits;
            let mut changes = Vec::new();
            if !copy {
                changes.push("Everyone with access to the destination vault will see this item; people with access only to the current vault will no longer see it".into());
            }
            return Ok(plan(summary, changes, waits));
        }
        let result = if copy {
            ui(store.with_origin(vault_core::ItemOrigin::Agent, |store| store.duplicate_item(item_id, Some(destination))))?
        } else {
            ui(store.with_origin(vault_core::ItemOrigin::Agent, |store| store.move_item(item_id, destination)))?
        };
        record_agent_access(
            store,
            if copy { "copied by an agent" } else { "moved by an agent" },
            &result,
        );
        Ok(applied(summary, json!({ "item_id": result.id, "vault_id": result.vault_id })))
    })
}

fn archive_item(state: &AppState, request: &Value, access: &mut Access) -> Result<Value, String> {
    let item_id = required_uuid(request, "item_id")?;
    let confirmed = flag(request, "confirm");
    with_item_store_mut(state, item_id, |store| {
        let item = ui(store.get_item(item_id))?;
        require_writable(store, item.vault_id)?;
        access.require(Some(item.vault_id), &[Permission::Edit], !confirmed)?;
        if item.archived {
            return Err("la fiche est déjà archivée".into());
        }
        let summary = format!("Archive “{}”", item.title);
        if !confirmed {
            return Ok(plan(
                summary,
                vec!["The item leaves the lists and autofill; restore_item brings it back".into()],
                false,
            ));
        }
        let saved = ui(store.with_origin(vault_core::ItemOrigin::Agent, |store| store.archive_item(item_id, true)))?;
        record_agent_access(store, "archived by an agent", &saved);
        Ok(applied(summary, json!({ "item_id": saved.id })))
    })
}

fn restore_item(state: &AppState, request: &Value, access: &mut Access) -> Result<Value, String> {
    let item_id = required_uuid(request, "item_id")?;
    let confirmed = flag(request, "confirm");
    with_item_store_mut(state, item_id, |store| {
        let item = ui(store.get_item_any(item_id))?;
        if item.purged {
            return Err("cette fiche a été supprimée définitivement".into());
        }
        if !item.deleted && !item.archived {
            return Err("la fiche n'est ni archivée ni dans la corbeille".into());
        }
        require_writable(store, item.vault_id)?;
        access.require(Some(item.vault_id), &[Permission::Edit], !confirmed)?;
        let summary = format!(
            "Restore “{}” from {}",
            item.title,
            if item.deleted { "the trash" } else { "the archive" }
        );
        if !confirmed {
            return Ok(plan(summary, Vec::new(), false));
        }
        let saved = ui(store.with_origin(vault_core::ItemOrigin::Agent, |store| store.restore_item(item_id)))?;
        record_agent_access(store, "restored by an agent", &saved);
        Ok(applied(summary, json!({ "item_id": saved.id })))
    })
}

fn delete_item(state: &AppState, request: &Value, access: &mut Access) -> Result<Value, String> {
    let item_id = required_uuid(request, "item_id")?;
    let permanent = flag(request, "permanent");
    let confirmed = flag(request, "confirm");
    with_item_store_mut(state, item_id, |store| {
        let item = ui(store.get_item_any(item_id))?;
        if item.purged {
            return Err("cette fiche a déjà été supprimée définitivement".into());
        }
        require_writable(store, item.vault_id)?;
        access.require(Some(item.vault_id), &[Permission::Delete], !confirmed)?;
        if !permanent && item.deleted {
            return Err("la fiche est déjà dans la corbeille : permanent: true la supprime définitivement".into());
        }
        let summary = if permanent {
            format!("Delete “{}” permanently", item.title)
        } else {
            format!("Move “{}” to the trash", item.title)
        };
        if !confirmed {
            let changes = if permanent {
                vec![
                    "Cannot be undone: the item, its attachments and its passkeys are erased on every synced device".into(),
                ]
            } else {
                vec!["restore_item brings it back while it is in the trash".into()]
            };
            return Ok(plan(summary, changes, access.waits));
        }
        if permanent {
            ui(store.with_origin(vault_core::ItemOrigin::Agent, |store| store.purge_item(item_id)))?;
        } else {
            ui(store.with_origin(vault_core::ItemOrigin::Agent, |store| store.delete_item(item_id)))?;
        }
        record_agent_access(
            store,
            if permanent { "deleted permanently by an agent" } else { "moved to the trash by an agent" },
            &item,
        );
        Ok(applied(summary, json!({ "item_id": item_id })))
    })
}

fn add_attachment(state: &AppState, request: &Value, access: &mut Access) -> Result<Value, String> {
    use base64::Engine as _;

    let item_id = required_uuid(request, "item_id")?;
    let name = text(request, "name").ok_or("name manquant")?.to_string();
    let encoded = text(request, "data_b64").ok_or("data_b64 manquant")?;
    let bytes = Zeroizing::new(
        base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|_| "data_b64 n'est pas du base64 valide".to_string())?,
    );
    if bytes.len() > AGENT_MAX_ATTACHMENT_BYTES {
        return Err(format!(
            "fichier trop volumineux pour un agent (max {} Mo) : joignez-le depuis l'app",
            AGENT_MAX_ATTACHMENT_BYTES / (1024 * 1024)
        ));
    }
    let mime = text(request, "mime").map(str::to_string);
    let confirmed = flag(request, "confirm");
    with_item_store_mut(state, item_id, |store| {
        let item = ui(store.get_item(item_id))?;
        require_writable(store, item.vault_id)?;
        access.require(Some(item.vault_id), &[Permission::Edit], !confirmed)?;
        let summary = format!("Attach “{}” ({} bytes) to “{}”", name, bytes.len(), item.title);
        if !confirmed {
            let mut changes = Vec::new();
            if item.attachments.iter().any(|existing| existing.name == name) {
                changes.push(format!("The item already has a file named “{name}”: both are kept"));
            }
            return Ok(plan(summary, changes, false));
        }
        let attachment = ui(Attachment::from_bytes(name.clone(), mime, &bytes))?;
        let attachment_id = attachment.id;
        let saved = ui(store.with_origin(vault_core::ItemOrigin::Agent, |store| store.add_attachment(item_id, attachment)))?;
        record_agent_access(store, "file attached by an agent", &saved);
        Ok(applied(summary, json!({ "item_id": saved.id, "attachment_id": attachment_id })))
    })
}

fn get_attachment(state: &AppState, request: &Value, access: &mut Access) -> Result<Value, String> {
    let item_id = required_uuid(request, "item_id")?;
    let wanted_id = text(request, "attachment_id").map(parse_uuid).transpose()?;
    let wanted_name = text(request, "name");
    if wanted_id.is_none() && wanted_name.is_none() {
        return Err("attachment_id ou name manquant".into());
    }
    let limits = state.agent_limits();
    with_item_store(state, item_id, |account, store| {
        let item = ui(store.get_item(item_id))?;
        require_readable_secrets(store, item.vault_id)?;
        access.require(Some(item.vault_id), &[Permission::Attachment], false)?;
        let attachment = item
            .attachments
            .iter()
            .find(|candidate| {
                wanted_id.is_none_or(|id| candidate.id == id)
                    && wanted_name.is_none_or(|name| candidate.name == name)
            })
            .ok_or("pièce jointe introuvable dans cette fiche")?;
        if attachment.size as usize > AGENT_MAX_ATTACHMENT_BYTES {
            return Err(format!(
                "fichier trop volumineux pour un agent (max {} Mo) : exportez-le depuis l'app",
                AGENT_MAX_ATTACHMENT_BYTES / (1024 * 1024)
            ));
        }
        state.record_agent_read(account, store, "file read by an agent", &item, limits)?;
        Ok(json!({
            "attachment_id": attachment.id,
            "name": attachment.name,
            "mime": attachment.mime,
            "size": attachment.size,
            "data_b64": attachment.data_b64.as_str(),
        }))
    })
}

fn get_field(state: &AppState, request: &Value, access: &mut Access) -> Result<Value, String> {
    let item_id = required_uuid(request, "item_id")?;
    let field = text(request, "field").ok_or("field manquant")?;
    let limits = state.agent_limits();
    with_item_store(state, item_id, |account, store| {
        let item = ui(store.get_item(item_id))?;
        require_readable_secrets(store, item.vault_id)?;
        let permission = match field {
            "username" | "url" => Permission::Search,
            "totp" => Permission::Totp,
            _ => Permission::Password,
        };
        access.require(Some(item.vault_id), &[permission], false)?;
        let value = match field {
            "username" => item.username.clone(),
            "password" => item.password.to_string(),
            "notes" => item.notes.to_string(),
            "url" => item.urls.first().cloned().unwrap_or_default(),
            "totp" => {
                let uri = item.totp_uri.as_deref().ok_or("cette fiche n'a pas de code à deux facteurs")?;
                ui(totp_now(uri))?.code
            }
            custom => item
                .custom_fields
                .iter()
                .find(|candidate| candidate.name == custom && candidate.section != PASSWORD_HISTORY_SECTION)
                .map(|candidate| candidate.value.to_string())
                .ok_or_else(|| format!("champ « {custom} » introuvable dans cette fiche"))?,
        };
        let action = match field {
            "totp" => "two-factor code read by an agent",
            "password" => "password read by an agent",
            "username" => "field “username” read by an agent",
            _ => "field read by an agent",
        };
        state.record_agent_read(account, store, action, &item, limits)?;
        Ok(json!({ "item_id": item.id, "field": field, "value": value }))
    })
}

fn password_health(state: &AppState, access: &mut Access) -> Result<Value, String> {
    let account_ids = ordered_unlocked_account_ids(state);
    if account_ids.is_empty() {
        return Err("coffre verrouillé".into());
    }
    let mut items: Vec<Item> = Vec::new();
    for account_id in &account_ids {
        items.extend(with_account_store(state, account_id, |store| {
            let all = ui(store.list_all_items())?;
            Ok(all
                .into_iter()
                .filter(|item| {
                    agents_may_read(store, item.vault_id) && access.searchable(item.vault_id)
                        && store
                            .vault_role(item.vault_id)
                            .is_ok_and(|role| role.can_reveal_secret())
                })
                .collect::<Vec<_>>())
        })?);
    }
    let breached = state
        .breached_counts
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clone();
    let report = audit_items(&items, &breached, None, &HashSet::new());
    let mut issues: HashMap<String, Vec<&'static str>> = HashMap::new();
    for (ids, label) in [
        (&report.weak_ids, "weak"),
        (&report.reused_ids, "reused"),
        (&report.breached_ids, "breached"),
        (&report.insecure_http_ids, "insecure_http"),
    ] {
        for id in ids {
            issues.entry(id.clone()).or_default().push(label);
        }
    }
    let flagged: Vec<Value> = items
        .iter()
        .filter_map(|item| {
            issues.get(&item.id.to_string()).map(|labels| {
                json!({
                    "item_id": item.id,
                    "vault_id": item.vault_id,
                    "title": item.title,
                    "issues": labels,
                })
            })
        })
        .collect();
    Ok(json!({
        "logins_checked": report.total_logins,
        "score": report.score,
        "weak": report.weak_ids.len(),
        "reused": report.reused_ids.len(),
        "breached": report.breached_ids.len(),
        "insecure_http": report.insecure_http_ids.len(),
        "items": flagged,
        "breach_check": "Breaches come from the app's last check against known leaks (Settings > Privacy); autofill-only vaults are left out.",
    }))
}

fn audit_log(state: &AppState, request: &Value, access: &mut Access) -> Result<Value, String> {
    let limit = request
        .get("limit")
        .and_then(Value::as_u64)
        .and_then(|raw| usize::try_from(raw).ok())
        .unwrap_or(50)
        .clamp(1, 500);
    let mut events: Vec<Value> = Vec::new();
    for account_id in ordered_unlocked_account_ids(state) {
        let list = with_account_store(state, &account_id, |store| {
            let events = ui(store.list_activity(500))?;
            Ok(events
                .into_iter()
                .filter(|event| {
                    event.vault_id.as_deref().is_some_and(|raw| {
                        Uuid::parse_str(raw).is_ok_and(|vault_id| agents_may_read(store, vault_id) && access.searchable(vault_id))
                    })
                })
                .collect::<Vec<_>>())
        })?;
        events.extend(
            list.into_iter()
                .filter(|event| event.kind == AGENT_ACTIVITY_KIND)
                .map(|event| {
                    json!({
                        "at_unix_ms": event.created_at,
                        "action": event.detail,
                        "item": event.title,
                        "item_id": event.item_id,
                        "vault_id": event.vault_id,
                    })
                }),
        );
    }
    events.sort_by_key(|event| std::cmp::Reverse(event["at_unix_ms"].as_u64().unwrap_or(0)));
    events.truncate(limit);
    Ok(json!({ "events": events }))
}
