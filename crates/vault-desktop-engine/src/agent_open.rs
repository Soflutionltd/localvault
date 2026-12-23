//! Vaults AI agents may read while LocalVault is locked.
//!
//! The person picks such a vault in its Integrations tab. The app then keeps that vault's keys,
//! and only them, in the system keychain: the macOS Keychain, readable by this app alone, or the
//! Windows Credential Manager, readable by any program of the Windows session. While every account
//! is locked, the MCP bridge's read commands (`vaults`,
//! `list_items`, `search`, `reveal`, `totp`) are answered from those vaults through
//! [`AgentVaultReader`], which reads the vault file without the master password and never writes.
//! Changes still need an unlocked app. Each read is written to the account's activity log at the
//! next unlock, with the time it happened.

use super::*;
use vault_core::{AgentVaultKeys, AgentVaultReader};

use crate::settings::AgentOpenVault;

#[cfg(target_os = "macos")]
pub(crate) mod keychain {
    use security_framework::passwords::{
        PasswordOptions, delete_generic_password, generic_password, set_generic_password,
    };
    use zeroize::Zeroizing;

    const SERVICE: &str = "com.localvault.desktop";

    pub(crate) const AVAILABLE: bool = true;

    pub(crate) fn set(account: &str, secret: &str) -> Result<(), String> {
        let _ = delete_generic_password(SERVICE, account);
        set_generic_password(SERVICE, account, secret.as_bytes()).map_err(|err| err.to_string())
    }

    pub(crate) fn get(account: &str) -> Result<Zeroizing<String>, String> {
        let bytes = Zeroizing::new(
            generic_password(PasswordOptions::new_generic_password(SERVICE, account))
                .map_err(|err| err.to_string())?,
        );
        String::from_utf8(bytes.to_vec())
            .map(Zeroizing::new)
            .map_err(|_| "clé illisible dans le Trousseau".to_string())
    }

    pub(crate) fn delete(account: &str) {
        let _ = delete_generic_password(SERVICE, account);
    }
}

#[cfg(target_os = "windows")]
pub(crate) mod keychain {
    use keyring::Entry;
    use zeroize::Zeroizing;

    const SERVICE: &str = "com.localvault.desktop";

    pub(crate) const AVAILABLE: bool = true;

    pub(crate) fn set(account: &str, secret: &str) -> Result<(), String> {
        Entry::new(SERVICE, account)
            .and_then(|entry| entry.set_password(secret))
            .map_err(|err| err.to_string())
    }

    pub(crate) fn get(account: &str) -> Result<Zeroizing<String>, String> {
        Entry::new(SERVICE, account)
            .and_then(|entry| entry.get_password())
            .map(Zeroizing::new)
            .map_err(|err| err.to_string())
    }

    pub(crate) fn delete(account: &str) {
        if let Ok(entry) = Entry::new(SERVICE, account) {
            let _ = entry.delete_credential();
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub(crate) mod keychain {
    use zeroize::Zeroizing;

    pub(crate) const AVAILABLE: bool = false;

    pub(crate) fn set(_account: &str, _secret: &str) -> Result<(), String> {
        Err("pas encore disponible sur ce système".into())
    }

    pub(crate) fn get(_account: &str) -> Result<Zeroizing<String>, String> {
        Err("pas encore disponible sur ce système".into())
    }

    pub(crate) fn delete(_account: &str) {}
}

/// An agent read served while the app was locked, waiting for the next unlock to be logged.
pub(crate) struct LockedAgentRead {
    account_id: String,
    at_millis: u64,
    action: &'static str,
    alert: Option<&'static str>,
    title: String,
    item_id: Uuid,
    vault_id: Uuid,
}

pub(crate) fn available() -> bool {
    keychain::AVAILABLE
}

fn key_name(account_id: &str, vault_id: &str) -> String {
    format!("agent-vault-{account_id}-{vault_id}")
}

/// Keeps the secret in the keychain, or in memory for an app that saves nothing (tests).
fn put_secret(state: &AppState, name: &str, secret: &str) -> Result<(), String> {
    if state.persist_settings {
        keychain::set(name, secret)
    } else {
        state
            .agent_keys_memory
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .insert(name.to_string(), Zeroizing::new(secret.to_string()));
        Ok(())
    }
}

fn read_secret(state: &AppState, name: &str) -> Result<Zeroizing<String>, String> {
    if state.persist_settings {
        keychain::get(name)
    } else {
        state
            .agent_keys_memory
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .get(name)
            .cloned()
            .ok_or_else(|| "clé absente".to_string())
    }
}

fn drop_secret(state: &AppState, name: &str) {
    if state.persist_settings {
        keychain::delete(name);
    } else {
        state
            .agent_keys_memory
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .remove(name);
    }
}

fn entries(state: &AppState) -> Vec<AgentOpenVault> {
    state
        .settings
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .agent_open_vaults
        .clone()
}

fn save_entries(state: &AppState, next: Vec<AgentOpenVault>) -> Result<(), String> {
    let mut current = state.settings.lock().unwrap_or_else(|err| err.into_inner());
    current.agent_open_vaults = next;
    if state.persist_settings {
        current.save()?;
    }
    Ok(())
}

/// Why the keys of a vault could not be kept.
enum KeepError {
    /// The vault is gone, closed to agents, or no longer readable here: close it to agents.
    Refused(String),
    /// Something passing (keychain, account locked): leave things as they are.
    Passing(String),
}

impl KeepError {
    fn message(self) -> String {
        match self {
            Self::Refused(message) | Self::Passing(message) => message,
        }
    }
}

/// Writes the vault's current keys to the keychain; returns the vault's name.
fn store_keys(state: &AppState, account_id: &str, vault_id: Uuid) -> Result<String, KeepError> {
    let kept = with_account_store(state, account_id, |store| {
        let Some(vault) = ui(store.list_vaults())?.into_iter().find(|vault| vault.id == vault_id)
        else {
            return Ok(Err("ce coffre n'existe plus sur cet ordinateur".to_string()));
        };
        match store.agent_vault_keys(vault_id) {
            Ok(keys) => Ok(Ok((vault.name, keys.to_secret_string()))),
            Err(vault_core::Error::Locked) => Err("coffre verrouillé".to_string()),
            Err(err) => Ok(Err(err.to_string())),
        }
    })
    .map_err(KeepError::Passing)?;
    let (name, secret) = kept.map_err(KeepError::Refused)?;
    put_secret(state, &key_name(account_id, &vault_id.to_string()), &secret)
        .map_err(KeepError::Passing)?;
    Ok(name)
}

/// Closes to agents every vault of an account removed from this app.
pub(crate) fn forget_account(state: &AppState, account_id: &str) -> Result<(), String> {
    let mut next = entries(state);
    for entry in next.iter().filter(|entry| entry.account_id == account_id) {
        drop_secret(state, &key_name(&entry.account_id, &entry.vault_id));
    }
    next.retain(|entry| entry.account_id != account_id);
    save_entries(state, next)
}

/// True when the request came over a connection that proved the MCP bridge's key. An app that
/// saves nothing (tests) has no such key on disk and takes the request's word for it.
pub(crate) fn from_mcp_bridge(state: &AppState, request: &Value) -> bool {
    if !state.persist_settings {
        return true;
    }
    let Some(peer) = request
        .get(vault_native_host::PEER_KEY_FIELD)
        .and_then(Value::as_str)
    else {
        return false;
    };
    std::fs::read_to_string(vault_native_host::mcp_pub_path())
        .is_ok_and(|bridge| !bridge.trim().is_empty() && bridge.trim().eq_ignore_ascii_case(peer))
}

/// Opens `vault_id` to agents while the app is locked, or closes it again.
pub(crate) fn set_open(state: &AppState, vault_id: Uuid, open: bool) -> Result<Value, String> {
    let vault_key = vault_id.to_string();
    let mut next: Vec<AgentOpenVault> = entries(state);
    let scope = super::SCREEN_ACCOUNT.try_with(Clone::clone).ok();
    let matches_target = |entry: &AgentOpenVault| {
        entry.vault_id == vault_key && scope.as_ref().is_none_or(|id| id == &entry.account_id)
    };
    if !open {
        for entry in next.iter().filter(|entry| matches_target(entry)) {
            drop_secret(state, &key_name(&entry.account_id, &entry.vault_id));
        }
        next.retain(|entry| !matches_target(entry));
        save_entries(state, next)?;
        return Ok(json!({ "ok": true, "open": false }));
    }
    if !available() {
        return Err("Cette option n'est pas encore disponible sur ce système.".into());
    }
    let account_id = find_account_for_vault(state, vault_id)?;
    let is_personal = with_account_store(state, &account_id, |store| {
        Ok(ui(store.list_vaults())?
            .iter()
            .any(|vault| vault.id == vault_id && vault.kind == VaultKind::Personal))
    })?;
    if is_personal {
        return Err("Le coffre Personnel ne peut pas rester ouvert aux agents : choisissez un coffre dédié.".into());
    }
    let vault_name = store_keys(state, &account_id, vault_id).map_err(KeepError::message)?;
    next.retain(|entry| !matches_target(entry));
    next.push(AgentOpenVault {
        account_id,
        vault_id: vault_key,
        vault_name,
    });
    save_entries(state, next)?;
    Ok(json!({ "ok": true, "open": true }))
}

/// Renews the kept keys of an unlocked account's agent vaults (a vault's key changes when someone
/// leaves it), and closes those its managers closed to agents meanwhile.
pub(crate) fn refresh_account(state: &AppState, account_id: &str) {
    let current = entries(state);
    let mut next = Vec::with_capacity(current.len());
    let mut changed = false;
    for mut entry in current {
        if entry.account_id != account_id {
            next.push(entry);
            continue;
        }
        let Ok(vault_id) = Uuid::parse_str(&entry.vault_id) else {
            changed = true;
            continue;
        };
        match store_keys(state, account_id, vault_id) {
            Ok(name) => {
                if name != entry.vault_name && !name.is_empty() {
                    entry.vault_name = name;
                    changed = true;
                }
                next.push(entry);
            }
            Err(KeepError::Refused(_)) => {
                drop_secret(state, &key_name(&entry.account_id, &entry.vault_id));
                changed = true;
            }
            Err(KeepError::Passing(_)) => next.push(entry),
        }
    }
    if changed {
        let _ = save_entries(state, next);
    }
}

/// Renews the keys of every unlocked account, just before the app locks.
pub(crate) fn refresh_unlocked(state: &AppState) {
    for account_id in ordered_unlocked_account_ids(state) {
        refresh_account(state, &account_id);
    }
}

/// Writes the reads served while locked into the account's activity log.
pub(crate) fn flush_reads(state: &AppState, account_id: &str) {
    let waiting: Vec<LockedAgentRead> = {
        let mut queue = state
            .locked_agent_reads
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        let (mine, rest): (Vec<_>, Vec<_>) = queue
            .drain(..)
            .partition(|read| read.account_id == account_id);
        *queue = rest;
        mine
    };
    if waiting.is_empty() {
        return;
    }
    let _ = with_account_store(state, account_id, |store| {
        for read in &waiting {
            let _ = store.record_activity_at(
                read.at_millis,
                mcp_tools::AGENT_ACTIVITY_KIND,
                &read.title,
                read.action,
                Some(read.item_id),
                Some(read.vault_id),
            );
            if let Some(reason) = read.alert {
                let _ = store.record_activity_at(read.at_millis, "agent_alert", "Unusual agent activity", reason, None, None);
            }
        }
        Ok(())
    });
}

/// After an unlock: the reads to log, then fresh keys.
pub(crate) fn after_unlock(state: &AppState, account_id: &str) {
    flush_reads(state, account_id);
    refresh_account(state, account_id);
}

/// True for the MCP read commands this module answers while the app is locked.
pub(crate) fn serves(state: &AppState, cmd: &str) -> bool {
    if !matches!(cmd, "vaults" | "list_items" | "search" | "reveal" | "totp") {
        return false;
    }
    let settings = state.settings.lock().unwrap_or_else(|err| err.into_inner());
    !settings.mcp_block_when_locked && !settings.agent_open_vaults.is_empty()
}

pub(super) fn project_keys(state: &AppState, account: &str, vault: Uuid) -> Result<AgentVaultKeys, String> {
    let id = vault.to_string();
    if !serves(state, "reveal") || !entries(state).iter().any(|entry| entry.account_id == account && entry.vault_id == id) {
        return Err("Vault locked".into());
    }
    let raw = read_secret(state, &key_name(account, &id))?;
    let keys = ui(AgentVaultKeys::from_secret_string(vault, &raw))?;
    let path = resolve_account_path(state, account, None);
    ui(AgentVaultReader::open(&path, ui(AgentVaultKeys::from_secret_string(vault, &raw))?))?;
    Ok(keys)
}

struct OpenVault {
    entry: AgentOpenVault,
    reader: AgentVaultReader,
}

fn open_readers(state: &AppState) -> Vec<OpenVault> {
    entries(state)
        .into_iter()
        .filter_map(|entry| {
            let vault_id = Uuid::parse_str(&entry.vault_id).ok()?;
            let secret = read_secret(state, &key_name(&entry.account_id, &entry.vault_id)).ok()?;
            let keys = AgentVaultKeys::from_secret_string(vault_id, &secret).ok()?;
            let path = resolve_account_path(state, &entry.account_id, None);
            let reader = AgentVaultReader::open(&path, keys).ok()?;
            Some(OpenVault { entry, reader })
        })
        .collect()
}

fn log_read(state: &AppState, account_id: &str, action: &'static str, item: &Item) -> Result<(),String> {
    let alert = state.observe_agent_read(account_id,item.id,state.agent_limits())?;
    let at_millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or_default();
    state
        .locked_agent_reads
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .push(LockedAgentRead {
            account_id: account_id.to_string(),
            at_millis,
            action,
            alert,
            title: item.title.clone(),
            item_id: item.id,
            vault_id: item.vault_id,
        });
    Ok(())
}

/// Answers an MCP read while every account is locked, from the vaults open to agents only.
pub(crate) fn handle_locked(state: &AppState, cmd: &str, request: &Value, access: &mut super::mcp_policy::Access) -> Result<Value, String> {
    let mut readers = open_readers(state);
    if matches!(cmd, "vaults" | "list_items" | "search") {
        let target = request.get("vault_id").and_then(Value::as_str).and_then(|v| Uuid::parse_str(v).ok());
        readers.retain(|open| {
            let id = open.reader.vault_id();
            target.is_none_or(|v| v == id) && access.searchable(id)
        });
        if readers.is_empty() { return Ok(if cmd == "vaults" { json!({"vaults": [], "accounts": [], "locked": true}) } else { json!({"items": []}) }); }
    }
    if readers.is_empty() {
        return Err("coffre verrouillé".into());
    }
    let none_af: HashSet<Uuid> = HashSet::new();
    match cmd {
        "vaults" => {
            let vaults: Vec<Value> = readers
                .iter()
                .map(|open| {
                    let (acc_name, acc_color) = account_meta(state, &open.entry.account_id);
                    json!({
                        "id": open.reader.vault_id(),
                        "name": open.entry.vault_name,
                        "kind": "shared",
                        "role": "read_only",
                        "autofill_only": false,
                        "account_id": open.entry.account_id,
                        "account_name": acc_name,
                        "account_color": acc_color,
                        "open_while_locked": true,
                    })
                })
                .collect();
            Ok(json!({ "vaults": vaults, "accounts": [], "locked": true }))
        }
        "list_items" | "search" => {
            let wanted_vault = request
                .get("vault_id")
                .and_then(Value::as_str)
                .filter(|raw| !raw.is_empty())
                .map(parse_uuid)
                .transpose()?;
            let favorites_only = request
                .get("favorites_only")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let kind_filter = request
                .get("kind")
                .and_then(Value::as_str)
                .filter(|raw| !raw.is_empty())
                .and_then(ItemKind::parse);
            let query = request
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            if cmd == "search" && query.is_empty() {
                return Ok(json!({ "items": [] }));
            }
            let mut out = Vec::new();
            for open in &readers {
                if wanted_vault.is_some_and(|vid| vid != open.reader.vault_id()) {
                    continue;
                }
                let items: Vec<Item> = ui(open.reader.list_items())?
                    .into_iter()
                    .filter(|item| !favorites_only || item.favorite)
                    .filter(|item| kind_filter.is_none_or(|kind| item.kind == kind))
                    .collect();
                let items = if cmd == "search" {
                    rank_search_items(items, &query)
                } else {
                    items
                };
                let (acc_name, acc_color) = account_meta(state, &open.entry.account_id);
                out.extend(items_public_with_policy(
                    &items,
                    &open.entry.account_id,
                    &acc_name,
                    &acc_color,
                    false,
                    &none_af,
                ));
            }
            Ok(json!({ "items": out }))
        }
        "reveal" | "totp" => {
            let item_id = parse_uuid(request.get("item_id").and_then(Value::as_str).unwrap_or(""))?;
            let (open, item) = readers
                .iter()
                .find_map(|open| open.reader.get_item(item_id).ok().map(|item| (open, item)))
                .ok_or("élément introuvable dans les coffres ouverts aux agents")?;
            let disclosure = access.reveal(&item, cmd == "totp")?;
            if cmd == "totp" {
                let uri = item.totp_uri.as_deref().ok_or("code 2FA absent")?;
                let code = ui(totp_now(uri))?;
                log_read(state, &open.entry.account_id, "two-factor code read by an agent while locked", &item)?;
                return Ok(json!({ "code": code.code, "seconds_remaining": code.seconds_remaining }));
            }
            let (acc_name, acc_color) = account_meta(state, &open.entry.account_id);
            let response = disclosure.filter(item_for_agent(&item, &open.entry.account_id, &acc_name, &acc_color)?);
            log_read(state, &open.entry.account_id, "item read by an agent while locked", &item)?;
            Ok(response)
        }
        other => Err(format!("commande indisponible tant que LocalVault est verrouillé : {other}")),
    }
}
