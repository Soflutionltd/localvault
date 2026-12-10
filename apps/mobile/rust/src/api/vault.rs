use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use uuid::Uuid;
use vault_core::{
    CustomField, Item, ItemDraft, ItemKind, KdfParams, OnePuxImportMode, PasswordOptions, Store,
    VaultKind, generate_password as core_generate_password, preview_1password_1pux_file, totp_now,
};
use vault_sync::{Node, NodeOptions, SyncMode};
use zeroize::Zeroizing;

struct ActiveSession {
    runtime: tokio::runtime::Runtime,
    node: Node,
    path: PathBuf,
}

static SESSION: OnceLock<Mutex<Option<ActiveSession>>> = OnceLock::new();

fn session_lock() -> &'static Mutex<Option<ActiveSession>> {
    SESSION.get_or_init(|| Mutex::new(None))
}

#[flutter_rust_bridge::frb(init)]
pub fn init_app() {
    flutter_rust_bridge::setup_default_user_utils();
}

#[derive(Debug, Clone)]
pub struct MobileStatus {
    pub unlocked: bool,
    pub path: String,
    pub vault_count: u32,
    pub item_count: u32,
    pub has_recovery_code: bool,
}

#[derive(Debug, Clone)]
pub struct MobileVault {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub role: String,
    pub item_count: u32,
}

#[derive(Debug, Clone)]
pub struct MobileCustomField {
    pub name: String,
    pub value: String,
    pub kind: String,
    pub section: String,
}

#[derive(Debug, Clone)]
pub struct MobilePasskey {
    pub credential_id: String,
    pub rp_id: String,
    pub rp_name: String,
    pub user_name: String,
    pub user_display_name: String,
    pub created_at_unix: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct MobileCxfReport {
    pub exporter: String,
    pub items_created: u64,
    pub items_updated: u64,
    pub passkeys_imported: u64,
    pub passkeys_skipped: u64,
    pub total_items: u64,
}

#[derive(Debug, Clone)]
pub struct MobileItemSummary {
    pub id: String,
    pub vault_id: String,
    pub kind: String,
    pub title: String,
    pub username: String,
    pub urls: Vec<String>,
    pub tags: Vec<String>,
    pub favorite: bool,
    pub archived: bool,
    pub deleted: bool,
    pub has_password: bool,
    pub has_totp: bool,
    pub has_passkey: bool,
    pub updated_ms: u64,
}

#[derive(Debug, Clone)]
pub struct MobileSecurityAudit {
    pub total_logins: u32,
    pub score: u32,
    pub weak_ids: Vec<String>,
    pub reused_ids: Vec<String>,
    pub no_totp_ids: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct MobileAutofillEntry {
    pub id: String,
    pub title: String,
    pub domain: String,
    pub username: String,
    pub password: String,
    pub totp_uri: Option<String>,
}

#[derive(Debug, Clone)]
pub struct MobileAutofillPasskey {
    pub item_id: String,
    pub title: String,
    pub credential_id: String,
    pub rp_id: String,
    pub rp_name: String,
    pub user_name: String,
    pub user_display_name: String,
    pub user_handle_b64: String,
    pub private_key_pkcs8_b64: String,
    pub sign_count: u32,
}

#[derive(Debug, Clone)]
pub struct MobileItemDetail {
    pub id: String,
    pub vault_id: String,
    pub kind: String,
    pub title: String,
    pub username: String,
    pub password: String,
    pub urls: Vec<String>,
    pub notes: String,
    pub custom_fields: Vec<MobileCustomField>,
    pub passkeys: Vec<MobilePasskey>,
    pub tags: Vec<String>,
    pub favorite: bool,
    pub archived: bool,
    pub deleted: bool,
    pub totp_uri: Option<String>,
    pub totp_code: Option<String>,
    pub totp_seconds: u64,
    pub totp_period: u64,
}

#[derive(Debug, Clone)]
pub struct MobileItemDraft {
    pub id: Option<String>,
    pub kind: String,
    pub title: String,
    pub urls: Vec<String>,
    pub username: String,
    pub password: String,
    pub totp_uri: Option<String>,
    pub notes: String,
    pub custom_fields: Vec<MobileCustomField>,
    pub tags: Vec<String>,
    pub favorite: bool,
}

#[derive(Debug, Clone)]
pub struct MobileTotp {
    pub code: String,
    pub seconds_remaining: u64,
    pub period: u64,
}

#[derive(Debug, Clone)]
pub struct Mobile1PuxVaultPreview {
    pub name: String,
    pub vault_type: String,
    pub active_count: u64,
    pub archived_count: u64,
}

#[derive(Debug, Clone)]
pub struct Mobile1PuxPreview {
    pub account_name: String,
    pub vaults: Vec<Mobile1PuxVaultPreview>,
    pub total_items: u64,
    pub total_archived: u64,
    pub skipped_trashed: u64,
    pub attachments_skipped: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Mobile1PuxReport {
    pub imported: u64,
    pub archived: u64,
    pub vaults_created: Vec<String>,
    pub skipped_trashed: u64,
    pub attachments_skipped: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct MobilePeer {
    pub device_name: String,
    pub endpoint_id: String,
}

#[derive(Debug, Clone)]
pub struct MobilePairingPreview {
    pub device_name: String,
    pub endpoint_id: String,
    pub expires_unix: u64,
    pub has_direct_addrs: bool,
}

pub fn vault_exists(path: String) -> bool {
    Path::new(&path).is_file()
}

pub fn preview_pairing_qr(payload: String) -> Result<MobilePairingPreview, String> {
    let parsed = vault_sync::parse_pairing_payload(&payload)
        .map_err(|_| "Code QR invalide ou expiré. Générez un nouveau QR code dans les réglages de votre autre appareil.".to_string())?;
    Ok(MobilePairingPreview {
        device_name: parsed.device_name,
        endpoint_id: parsed.endpoint_id,
        expires_unix: parsed.expires_unix,
        has_direct_addrs: !parsed.addrs.is_empty(),
    })
}

pub fn has_recovery_code_on_disk(path: String) -> bool {
    Store::has_recovery_code_on_disk(Path::new(&path))
}

pub fn is_unlocked() -> bool {
    session_lock()
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .is_some()
}

pub fn unlock_or_create(
    path: String,
    password: String,
    device_name: String,
    create: bool,
) -> Result<MobileStatus, String> {
    let db_path = PathBuf::from(&path);
    if let Some(parent) = db_path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    let store = if create {
        Store::create(&db_path, &password, &KdfParams::default())
    } else {
        Store::open(&db_path, &password)
    }
    .map_err(|err| err.to_string())?;
    activate_session(store, db_path, device_name)
}

pub fn recover_with_code(
    path: String,
    recovery_code: String,
    new_password: String,
    device_name: String,
) -> Result<MobileStatus, String> {
    let db_path = PathBuf::from(&path);
    let store = Store::recover_with_code(&db_path, &recovery_code, &new_password)
        .map_err(|err| err.to_string())?;
    activate_session(store, db_path, device_name)
}

pub fn link_device_from_qr(
    path: String,
    password: String,
    device_name: String,
    qr_payload: String,
) -> Result<MobileStatus, String> {
    let _ = vault_sync::parse_pairing_payload(&qr_payload).map_err(|_| {
        "Code QR invalide ou expiré. Générez un nouveau QR code sur votre autre appareil."
            .to_string()
    })?;
    let db_path = PathBuf::from(&path);
    if db_path.exists() {
        return Err("Un coffre existe déjà sur cet appareil.".into());
    }
    let parent = db_path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;

    let peers_path = parent.join("peers.db");
    let endpoint_key_path = parent.join("endpoint.key");
    let had_peers = peers_path.exists();
    let had_endpoint_key = endpoint_key_path.exists();

    let cleanup = |db: &Path, peers: &Path, ep: &Path| {
        let _ = std::fs::remove_file(db);
        let _ = std::fs::remove_file(format!("{}-wal", db.display()));
        let _ = std::fs::remove_file(format!("{}-shm", db.display()));
        if !had_peers {
            let _ = std::fs::remove_file(peers);
            let _ = std::fs::remove_file(format!("{}-wal", peers.display()));
            let _ = std::fs::remove_file(format!("{}-shm", peers.display()));
        }
        if !had_endpoint_key {
            let _ = std::fs::remove_file(ep);
        }
    };

    let store = Store::create(&db_path, &password, &KdfParams::default())
        .map_err(|err| err.to_string())?;
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(err) => {
            drop(store);
            cleanup(&db_path, &peers_path, &endpoint_key_path);
            return Err(err.to_string());
        }
    };

    let mut options = NodeOptions::new(device_name, peers_path.clone());
    // Wait until initial pairing sync succeeds before launching background auto-sync
    // so it cannot contend with the initial full-vault transfer.
    options.auto_sync = false;
    options.mode = SyncMode::Relay;
    let node = match runtime.block_on(Node::bind(store, options)) {
        Ok(node) => node,
        Err(err) => {
            cleanup(&db_path, &peers_path, &endpoint_key_path);
            return Err(err.to_string());
        }
    };

    if let Err(err) = runtime.block_on(node.connect_with_pairing(&qr_payload)) {
        runtime.block_on(node.shutdown());
        drop(node);
        drop(runtime);
        cleanup(&db_path, &peers_path, &endpoint_key_path);
        return Err(format!(
            "Connexion impossible à votre autre appareil ({err}). Vérifiez que LocalVault est ouvert et déverrouillé sur votre autre appareil, avec une connexion Internet ou Wi-Fi active."
        ));
    }
    node.start_auto_sync();

    let (vault_count, item_count, has_recovery_code) = {
        let mut store = node.store().lock().unwrap_or_else(|err| err.into_inner());
        if store.list_vaults().map(|v| v.is_empty()).unwrap_or(true) {
            let _ = store.ensure_personal_vault();
        }
        let vaults = store.list_vaults().map(|v| v.len() as u32).unwrap_or(0);
        let items = store.list_all_items().map(|i| i.len() as u32).unwrap_or(0);
        let recovery = store.has_recovery_code().ok().flatten().is_some();
        (vaults, items, recovery)
    };

    let previous = {
        let mut guard = session_lock().lock().unwrap_or_else(|err| err.into_inner());
        guard.replace(ActiveSession {
            runtime,
            node,
            path: db_path.clone(),
        })
    };
    if let Some(prev) = previous {
        prev.runtime.block_on(prev.node.shutdown());
    }

    Ok(MobileStatus {
        unlocked: true,
        path: db_path.display().to_string(),
        vault_count,
        item_count,
        has_recovery_code,
    })
}

fn activate_session(
    mut store: Store,
    db_path: PathBuf,
    device_name: String,
) -> Result<MobileStatus, String> {
    store
        .ensure_personal_vault()
        .map_err(|err| err.to_string())?;
    let _ = store.purge_expired_trash(30 * 86_400);

    let vault_count = store.list_vaults().map(|v| v.len() as u32).unwrap_or(0);
    let item_count = store.list_all_items().map(|i| i.len() as u32).unwrap_or(0);
    let has_recovery_code = store.has_recovery_code().ok().flatten().is_some();

    let peers_path = db_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("peers.db");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|err| err.to_string())?;

    let mut options = NodeOptions::new(device_name, peers_path);
    options.auto_sync = true;
    options.mode = SyncMode::Relay;
    let node = runtime
        .block_on(Node::bind(store, options))
        .map_err(|err| err.to_string())?;

    let previous = {
        let mut guard = session_lock().lock().unwrap_or_else(|err| err.into_inner());
        guard.replace(ActiveSession {
            runtime,
            node,
            path: db_path.clone(),
        })
    };
    if let Some(prev) = previous {
        prev.runtime.block_on(prev.node.shutdown());
    }

    Ok(MobileStatus {
        unlocked: true,
        path: db_path.display().to_string(),
        vault_count,
        item_count,
        has_recovery_code,
    })
}

pub fn lock_vault() -> Result<(), String> {
    let existing = {
        let mut guard = session_lock().lock().unwrap_or_else(|err| err.into_inner());
        guard.take()
    };
    if let Some(active) = existing {
        active.runtime.block_on(active.node.shutdown());
    }
    Ok(())
}

pub fn current_status() -> Result<MobileStatus, String> {
    with_store(|store, path| {
        let vault_count = store.list_vaults().map_err(|e| e.to_string())?.len() as u32;
        let item_count = store.list_all_items().map_err(|e| e.to_string())?.len() as u32;
        let has_recovery_code = store
            .has_recovery_code()
            .map_err(|e| e.to_string())?
            .is_some();
        Ok(MobileStatus {
            unlocked: true,
            path: path.display().to_string(),
            vault_count,
            item_count,
            has_recovery_code,
        })
    })
}

pub fn create_recovery_code() -> Result<String, String> {
    with_store_mut(|store| {
        store
            .create_recovery_code()
            .map(|code| code.to_string())
            .map_err(|e| e.to_string())
    })
}

pub fn list_vaults() -> Result<Vec<MobileVault>, String> {
    with_store(|store, _| {
        let vaults = store.list_vaults().map_err(|e| e.to_string())?;
        let mut out = Vec::with_capacity(vaults.len());
        for vault in vaults {
            let count = store
                .list_items(vault.id)
                .map(|items| items.len() as u32)
                .unwrap_or(0);
            out.push(MobileVault {
                id: vault.id.to_string(),
                name: vault.name,
                kind: vault.kind.as_str().to_string(),
                role: vault.role.as_str().to_string(),
                item_count: count,
            });
        }
        Ok(out)
    })
}

pub fn create_vault(name: String) -> Result<String, String> {
    with_store_mut(|store| {
        let id = store
            .create_vault(&name, VaultKind::Shared)
            .map_err(|e| e.to_string())?;
        Ok(id.to_string())
    })
}

pub fn delete_vault(vault_id: String) -> Result<(), String> {
    let id = parse_uuid(&vault_id)?;
    with_store_mut(|store| store.delete_vault(id).map_err(|e| e.to_string()))
}

pub fn list_items(vault_id: Option<String>, section: String) -> Result<Vec<MobileItemSummary>, String> {
    with_store(|store, _| {
        let items = match section.as_str() {
            "archived" => store.list_archived_items().map_err(|e| e.to_string())?,
            "trash" => store.list_deleted_items().map_err(|e| e.to_string())?,
            "favorites" => store
                .list_all_items()
                .map_err(|e| e.to_string())?
                .into_iter()
                .filter(|item| item.favorite)
                .collect(),
            "vault" => {
                let raw = vault_id.as_deref().ok_or("coffre manquant")?;
                store
                    .list_items(parse_uuid(raw)?)
                    .map_err(|e| e.to_string())?
            }
            _ => store.list_all_items().map_err(|e| e.to_string())?,
        };
        Ok(items.iter().map(to_summary).collect())
    })
}

pub fn search_items(query: String) -> Result<Vec<MobileItemSummary>, String> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return list_items(None, "all".into());
    }
    with_store(|store, _| {
        let all = store.list_all_items().map_err(|e| e.to_string())?;
        let found = all
            .into_iter()
            .filter(|item| {
                item.title.to_lowercase().contains(&needle)
                    || item.username.to_lowercase().contains(&needle)
                    || item
                        .urls
                        .iter()
                        .any(|url| url.to_lowercase().contains(&needle))
                    || item
                        .tags
                        .iter()
                        .any(|tag| tag.to_lowercase().contains(&needle))
                    || item
                        .custom_fields
                        .iter()
                        .any(|field| field.name.to_lowercase().contains(&needle))
            })
            .map(|item| to_summary(&item))
            .collect();
        Ok(found)
    })
}

pub fn get_item(item_id: String) -> Result<MobileItemDetail, String> {
    let id = parse_uuid(&item_id)?;
    with_store(|store, _| {
        let item = store.get_item_any(id).map_err(|e| e.to_string())?;
        let totp = item.totp_uri.as_deref().and_then(|uri| totp_now(uri).ok());
        Ok(MobileItemDetail {
            id: item.id.to_string(),
            vault_id: item.vault_id.to_string(),
            kind: item.kind.as_str().to_string(),
            title: item.title,
            username: item.username,
            password: item.password.to_string(),
            urls: item.urls,
            notes: item.notes.to_string(),
            custom_fields: item
                .custom_fields
                .into_iter()
                .map(|f| MobileCustomField {
                    name: f.name,
                    value: f.value.to_string(),
                    kind: f.kind,
                    section: f.section,
                })
                .collect(),
            passkeys: item
                .passkeys
                .into_iter()
                .map(|pk| MobilePasskey {
                    credential_id: pk.credential_id,
                    rp_id: pk.rp_id,
                    rp_name: pk.rp_name,
                    user_name: pk.user_name,
                    user_display_name: pk.user_display_name,
                    created_at_unix: pk.created_at_unix,
                })
                .collect(),
            tags: item.tags,
            favorite: item.favorite,
            archived: item.archived,
            deleted: item.deleted,
            totp_uri: item.totp_uri.map(|u| u.to_string()),
            totp_code: totp.as_ref().map(|c| c.code.clone()),
            totp_seconds: totp.as_ref().map(|c| c.seconds_remaining).unwrap_or(0),
            totp_period: totp.as_ref().map(|c| c.period).unwrap_or(30),
        })
    })
}

pub fn save_item(vault_id: String, draft: MobileItemDraft) -> Result<String, String> {
    let v_id = parse_uuid(&vault_id)?;
    let existing_id = match draft.id.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(raw) => Some(parse_uuid(raw)?),
        None => None,
    };
    let kind = ItemKind::parse(&draft.kind).unwrap_or(ItemKind::Login);
    let item_draft = ItemDraft {
        id: existing_id,
        kind,
        title: if draft.title.trim().is_empty() {
            "Sans titre".into()
        } else {
            draft.title.trim().to_string()
        },
        urls: draft
            .urls
            .into_iter()
            .map(|u| u.trim().to_string())
            .filter(|u| !u.is_empty())
            .collect(),
        username: draft.username,
        password: Zeroizing::new(draft.password),
        totp_uri: draft
            .totp_uri
            .map(|u| u.trim().to_string())
            .filter(|u| !u.is_empty())
            .map(Zeroizing::new),
        notes: Zeroizing::new(draft.notes),
        custom_fields: draft
            .custom_fields
            .into_iter()
            .filter(|f| !f.name.trim().is_empty() || !f.value.trim().is_empty())
            .map(|f| CustomField {
                name: f.name,
                value: Zeroizing::new(f.value),
                kind: if f.kind.is_empty() {
                    "text".into()
                } else {
                    f.kind
                },
                section: f.section,
            })
            .collect(),
        tags: draft
            .tags
            .into_iter()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect(),
        favorite: draft.favorite,
        attachments: Vec::new(),
        passkeys: Vec::new(),
    };

    with_store_mut(|store| {
        let saved = store.put_item(v_id, item_draft).map_err(|e| e.to_string())?;
        Ok(saved.id.to_string())
    })
}

pub fn toggle_favorite(item_id: String, favorite: bool) -> Result<(), String> {
    let id = parse_uuid(&item_id)?;
    with_store_mut(|store| {
        store
            .set_favorite(id, favorite)
            .map(|_| ())
            .map_err(|e| e.to_string())
    })
}

pub fn archive_item(item_id: String, archived: bool) -> Result<(), String> {
    let id = parse_uuid(&item_id)?;
    with_store_mut(|store| {
        store
            .archive_item(id, archived)
            .map(|_| ())
            .map_err(|e| e.to_string())
    })
}

pub fn delete_item(item_id: String) -> Result<(), String> {
    let id = parse_uuid(&item_id)?;
    with_store_mut(|store| store.delete_item(id).map_err(|e| e.to_string()))
}

pub fn restore_item(item_id: String) -> Result<(), String> {
    let id = parse_uuid(&item_id)?;
    with_store_mut(|store| {
        store
            .restore_item(id)
            .map(|_| ())
            .map_err(|e| e.to_string())
    })
}

pub fn purge_item(item_id: String) -> Result<(), String> {
    let id = parse_uuid(&item_id)?;
    with_store_mut(|store| store.purge_item(id).map_err(|e| e.to_string()))
}

pub fn empty_trash() -> Result<u64, String> {
    with_store_mut(|store| store.empty_trash().map_err(|e| e.to_string()))
}

pub fn get_totp(item_id: String) -> Result<MobileTotp, String> {
    let id = parse_uuid(&item_id)?;
    with_store(|store, _| {
        let item = store.get_item_any(id).map_err(|e| e.to_string())?;
        let uri = item
            .totp_uri
            .as_deref()
            .ok_or("cette entrée n'a pas de code 2FA")?;
        let code = totp_now(uri).map_err(|e| e.to_string())?;
        Ok(MobileTotp {
            code: code.code,
            seconds_remaining: code.seconds_remaining,
            period: code.period,
        })
    })
}

pub fn generate_password(length: usize, digits: bool, symbols: bool) -> Result<String, String> {
    let options = PasswordOptions {
        length,
        digits,
        symbols,
        ..PasswordOptions::default()
    };
    core_generate_password(options).map_err(|e| e.to_string())
}

pub fn preview_1pux(path: String) -> Result<Mobile1PuxPreview, String> {
    if !is_unlocked() {
        return Err("coffre verrouillé".into());
    }
    let preview = preview_1password_1pux_file(Path::new(&path)).map_err(|e| e.to_string())?;
    Ok(Mobile1PuxPreview {
        account_name: preview.account_name,
        vaults: preview
            .vaults
            .into_iter()
            .map(|v| Mobile1PuxVaultPreview {
                name: v.name,
                vault_type: v.vault_type,
                active_count: v.active_count,
                archived_count: v.archived_count,
            })
            .collect(),
        total_items: preview.total_items,
        total_archived: preview.total_archived,
        skipped_trashed: preview.skipped_trashed,
        attachments_skipped: preview.attachments_skipped,
    })
}

pub fn import_1pux(
    path: String,
    preserve_vaults: bool,
    target_vault_id: Option<String>,
) -> Result<Mobile1PuxReport, String> {
    let mode = if preserve_vaults {
        OnePuxImportMode::PreserveVaults
    } else {
        let raw = target_vault_id.as_deref().ok_or("coffre cible manquant")?;
        OnePuxImportMode::SingleVault(parse_uuid(raw)?)
    };
    with_store_mut(|store| {
        let report = store
            .import_1password_1pux_file(Path::new(&path), mode)
            .map_err(|e| e.to_string())?;
        Ok(Mobile1PuxReport {
            imported: report.imported,
            archived: report.archived,
            vaults_created: report.vaults_created,
            skipped_trashed: report.skipped_trashed,
            attachments_skipped: report.attachments_skipped,
        })
    })
}

pub fn import_cxf_json(
    json_payload: String,
    target_vault_id: Option<String>,
) -> Result<MobileCxfReport, String> {
    let target_vid = match target_vault_id.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(raw) => Some(parse_uuid(raw)?),
        None => None,
    };
    with_store_mut(|store| {
        let report = store
            .import_cxf_json(&json_payload, target_vid)
            .map_err(|e| e.to_string())?;
        Ok(MobileCxfReport {
            exporter: report.exporter,
            items_created: report.items_created,
            items_updated: report.items_updated,
            passkeys_imported: report.passkeys_imported,
            passkeys_skipped: report.passkeys_skipped,
            total_items: report.total_items,
        })
    })
}

pub fn import_cxf_file(
    path: String,
    target_vault_id: Option<String>,
) -> Result<MobileCxfReport, String> {
    let target_vid = match target_vault_id.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(raw) => Some(parse_uuid(raw)?),
        None => None,
    };
    with_store_mut(|store| {
        let report = store
            .import_cxf_file(Path::new(&path), target_vid)
            .map_err(|e| e.to_string())?;
        Ok(MobileCxfReport {
            exporter: report.exporter,
            items_created: report.items_created,
            items_updated: report.items_updated,
            passkeys_imported: report.passkeys_imported,
            passkeys_skipped: report.passkeys_skipped,
            total_items: report.total_items,
        })
    })
}

pub fn remove_passkey(item_id: String, credential_id: String) -> Result<(), String> {
    let id = parse_uuid(&item_id)?;
    with_store_mut(|store| {
        store
            .remove_passkey(id, &credential_id)
            .map(|_| ())
            .map_err(|e| e.to_string())
    })
}

pub fn get_pairing_payload() -> Result<String, String> {
    let guard = session_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.as_ref().ok_or("coffre verrouillé")?;
    active.node.pairing_payload().map_err(|e| e.to_string())
}

pub fn accept_pairing(payload: String) -> Result<(), String> {
    let guard = session_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.as_ref().ok_or("coffre verrouillé")?;
    active
        .runtime
        .block_on(active.node.connect_with_pairing(&payload))
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn list_peers() -> Result<Vec<MobilePeer>, String> {
    let guard = session_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.as_ref().ok_or("coffre verrouillé")?;
    let peers = active
        .node
        .trusted_peer_summaries()
        .map_err(|e| e.to_string())?;
    Ok(peers
        .into_iter()
        .map(|peer| MobilePeer {
            device_name: peer.device_name,
            endpoint_id: peer.endpoint_id,
        })
        .collect())
}

pub fn sync_now() -> Result<u32, String> {
    let guard = session_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.as_ref().ok_or("coffre verrouillé")?;
    let reports = active
        .runtime
        .block_on(active.node.sync_now())
        .map_err(|e| e.to_string())?;
    Ok(reports.len() as u32)
}

pub fn sync_revision() -> u64 {
    let guard = session_lock().lock().unwrap_or_else(|err| err.into_inner());
    guard
        .as_ref()
        .map(|active| active.node.change_revision())
        .unwrap_or(0)
}

pub fn set_sync_folder(path: String) -> Result<u32, String> {
    let guard = session_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.as_ref().ok_or("coffre verrouillé")?;
    let trimmed = path.trim().to_string();
    let folder = if trimmed.is_empty() {
        None
    } else {
        let dir = PathBuf::from(&trimmed);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        Some(dir)
    };
    active.node.set_sync_folder(folder.clone());
    if folder.is_some() {
        let reports = active
            .runtime
            .block_on(active.node.sync_now())
            .map_err(|e| e.to_string())?;
        let applied: u64 = reports.iter().map(|r| r.applied_ops).sum();
        return Ok(applied as u32);
    }
    Ok(0)
}

pub fn get_sync_folder() -> String {
    let guard = session_lock().lock().unwrap_or_else(|err| err.into_inner());
    guard
        .as_ref()
        .and_then(|active| active.node.sync_folder())
        .map(|p| p.display().to_string())
        .unwrap_or_default()
}

pub struct MobileBackupInfo {
    pub version: u8,
    pub has_recovery_slot: bool,
    pub size_bytes: u64,
}

pub struct MobileFolderBackupEntry {
    pub file_name: String,
    pub path: String,
    pub size_bytes: u64,
    pub modified_unix: u64,
}

pub fn set_auto_backup_enabled(enabled: bool) -> Result<(), String> {
    let guard = session_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.as_ref().ok_or("coffre verrouillé")?;
    active.node.set_auto_backup_enabled(enabled);
    Ok(())
}

pub fn get_auto_backup_enabled() -> bool {
    let guard = session_lock().lock().unwrap_or_else(|err| err.into_inner());
    guard
        .as_ref()
        .map(|active| active.node.auto_backup_enabled())
        .unwrap_or(false)
}

pub fn backup_folder_now() -> Result<Option<MobileFolderBackupEntry>, String> {
    let guard = session_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.as_ref().ok_or("coffre verrouillé")?;
    let entry = active.node.backup_folder_now().map_err(|e| e.to_string())?;
    Ok(entry.map(|e| MobileFolderBackupEntry {
        file_name: e.filename,
        path: e.path,
        size_bytes: e.size_bytes,
        modified_unix: e.modified_unix,
    }))
}

pub fn list_folder_backups() -> Result<Vec<MobileFolderBackupEntry>, String> {
    let guard = session_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.as_ref().ok_or("coffre verrouillé")?;
    Ok(active
        .node
        .list_folder_backups()
        .into_iter()
        .map(|e| MobileFolderBackupEntry {
            file_name: e.filename,
            path: e.path,
            size_bytes: e.size_bytes,
            modified_unix: e.modified_unix,
        })
        .collect())
}

pub struct MobileGuardianSummary {
    pub endpoint_id: String,
    pub label: String,
    pub device_name: String,
    pub last_pushed_unix: Option<u64>,
    pub last_blob_bytes: Option<u64>,
    pub last_error: Option<String>,
}

pub struct MobileGuardedVaultSummary {
    pub owner_ed25519_hex: String,
    pub owner_label: String,
    pub size_bytes: u64,
    pub updated_unix: u64,
}

pub fn revoke_peer(endpoint_id: String) -> Result<u32, String> {
    let guard = session_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.as_ref().ok_or("coffre verrouillé")?;
    let rotated = active
        .node
        .revoke_peer(endpoint_id.trim())
        .map_err(|e| e.to_string())?;
    Ok(rotated as u32)
}

pub fn get_identity_card() -> Result<String, String> {
    let guard = session_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.as_ref().ok_or("coffre verrouillé")?;
    active.node.identity_card().map_err(|e| e.to_string())
}

pub fn export_auto_backup_bytes() -> Result<Vec<u8>, String> {
    with_store(|store, _| store.export_auto_backup().map_err(|e| e.to_string()))
}

pub fn inspect_backup_bytes(bytes: Vec<u8>) -> Result<MobileBackupInfo, String> {
    let info = Store::inspect_backup(&bytes).map_err(|e| e.to_string())?;
    Ok(MobileBackupInfo {
        version: info.version,
        has_recovery_slot: info.has_recovery_slot,
        size_bytes: info.size_bytes as u64,
    })
}

pub fn restore_vault_from_backup_bytes(
    path: String,
    bytes: Vec<u8>,
    passphrase: String,
    recovery_code: String,
    new_master_password: String,
    device_name: String,
) -> Result<MobileStatus, String> {
    restore_mobile_backup_bytes(
        &path,
        &bytes,
        &passphrase,
        &recovery_code,
        &new_master_password,
        device_name,
    )
}

pub fn restore_vault_from_guardian_qr(
    path: String,
    restore_qr: String,
    passphrase: String,
    recovery_code: String,
    new_master_password: String,
    device_name: String,
) -> Result<MobileStatus, String> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let bytes = rt
        .block_on(vault_sync::fetch_backup_from_guardian(
            &restore_qr,
            SyncMode::Relay,
        ))
        .map_err(|e| e.to_string())?;
    restore_mobile_backup_bytes(
        &path,
        &bytes,
        &passphrase,
        &recovery_code,
        &new_master_password,
        device_name,
    )
}

fn restore_mobile_backup_bytes(
    path: &str,
    bytes: &[u8],
    passphrase: &str,
    recovery_code: &str,
    new_master_password: &str,
    device_name: String,
) -> Result<MobileStatus, String> {
    let _ = lock_vault();
    let db_path = PathBuf::from(path);
    if let Some(parent) = db_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let staging = db_path.with_extension(format!("restore-{stamp}.db"));
    let unlock_pw: String = if !recovery_code.trim().is_empty() {
        if let Err(err) = Store::restore_backup_with_recovery_code(
            &staging,
            recovery_code.trim(),
            new_master_password,
            bytes,
        ) {
            let _ = std::fs::remove_file(&staging);
            return Err(err.to_string());
        }
        new_master_password.to_string()
    } else {
        if passphrase.is_empty() {
            return Err("mot de passe maître ou code de récupération requis".into());
        }
        if let Err(err) = Store::restore_backup(&staging, passphrase, bytes) {
            let _ = std::fs::remove_file(&staging);
            return Err(err.to_string());
        }
        passphrase.to_string()
    };
    if db_path.exists() {
        let bak = db_path.with_extension(format!("pre-restore-{stamp}.db"));
        let _ = std::fs::rename(&db_path, &bak);
    }
    std::fs::rename(&staging, &db_path).map_err(|e| {
        let _ = std::fs::remove_file(&staging);
        e.to_string()
    })?;
    let store = Store::open(&db_path, &unlock_pw).map_err(|e| e.to_string())?;
    activate_session(store, db_path, device_name)
}

pub fn enroll_guardian(card_json: String, label: String) -> Result<MobileGuardianSummary, String> {
    let guard = session_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.as_ref().ok_or("coffre verrouillé")?;
    let summary = active
        .node
        .enroll_guardian(&card_json, &label)
        .map_err(|e| e.to_string())?;
    let _ = active.runtime.block_on(active.node.push_to_guardians());
    let updated = active
        .node
        .list_guardians()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|g| g.endpoint_id == summary.endpoint_id)
        .unwrap_or(summary);
    Ok(MobileGuardianSummary {
        endpoint_id: updated.endpoint_id,
        label: updated.label,
        device_name: updated.device_name,
        last_pushed_unix: updated.last_pushed_unix,
        last_blob_bytes: updated.last_blob_bytes,
        last_error: updated.last_error,
    })
}

pub fn list_guardians() -> Result<Vec<MobileGuardianSummary>, String> {
    let guard = session_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.as_ref().ok_or("coffre verrouillé")?;
    Ok(active
        .node
        .list_guardians()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|g| MobileGuardianSummary {
            endpoint_id: g.endpoint_id,
            label: g.label,
            device_name: g.device_name,
            last_pushed_unix: g.last_pushed_unix,
            last_blob_bytes: g.last_blob_bytes,
            last_error: g.last_error,
        })
        .collect())
}

pub fn push_to_guardians() -> Result<u32, String> {
    let guard = session_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.as_ref().ok_or("coffre verrouillé")?;
    let results = active
        .runtime
        .block_on(active.node.push_to_guardians())
        .map_err(|e| e.to_string())?;
    Ok(results.into_iter().filter(|r| r.ok).count() as u32)
}

pub fn revoke_guardian(endpoint_id: String) -> Result<(), String> {
    let guard = session_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.as_ref().ok_or("coffre verrouillé")?;
    active
        .runtime
        .block_on(active.node.revoke_guardian(endpoint_id.trim()))
        .map_err(|e| e.to_string())
}

pub fn list_guarded_vaults() -> Result<Vec<MobileGuardedVaultSummary>, String> {
    let guard = session_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.as_ref().ok_or("coffre verrouillé")?;
    Ok(active
        .node
        .list_guarded_vaults()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|v| MobileGuardedVaultSummary {
            owner_ed25519_hex: v.owner_ed25519_hex,
            owner_label: v.owner_label,
            size_bytes: v.size_bytes,
            updated_unix: v.updated_unix,
        })
        .collect())
}

pub fn create_guardian_restore_qr(owner_ed25519_hex: String) -> Result<String, String> {
    let guard = session_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.as_ref().ok_or("coffre verrouillé")?;
    active
        .node
        .create_guardian_restore_qr(owner_ed25519_hex.trim())
        .map_err(|e| e.to_string())
}

pub fn delete_guarded_vault(owner_ed25519_hex: String) -> Result<(), String> {
    let guard = session_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.as_ref().ok_or("coffre verrouillé")?;
    active
        .node
        .delete_guarded_vault(owner_ed25519_hex.trim())
        .map_err(|e| e.to_string())
}

pub fn security_audit() -> Result<MobileSecurityAudit, String> {
    with_store(|store, _| {
        let items = store.list_all_items().map_err(|e| e.to_string())?;
        let mut pw_counts: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        let mut total_logins = 0u32;
        let mut weak_ids = Vec::new();
        let mut no_totp_ids = Vec::new();

        for item in items {
            if item.archived || item.deleted {
                continue;
            }
            if item.kind != ItemKind::Login && item.password.is_empty() {
                continue;
            }
            total_logins += 1;
            let id = item.id.to_string();
            let pw = item.password.as_str();
            if !pw.is_empty() {
                if is_weak_password(pw) {
                    weak_ids.push(id.clone());
                }
                pw_counts.entry(pw.to_string()).or_default().push(id.clone());
            } else {
                weak_ids.push(id.clone());
            }
            if item.kind == ItemKind::Login && item.totp_uri.is_none() {
                no_totp_ids.push(id);
            }
        }

        let mut reused_ids = Vec::new();
        for ids in pw_counts.values() {
            if ids.len() > 1 {
                reused_ids.extend(ids.iter().cloned());
            }
        }
        reused_ids.sort();
        reused_ids.dedup();

        let weak_pen = (weak_ids.len() as u32 * 45)
            .checked_div(total_logins)
            .unwrap_or(0);
        let reuse_pen = (reused_ids.len() as u32 * 40)
            .checked_div(total_logins)
            .unwrap_or(0);
        let totp_pen = (no_totp_ids.len() as u32 * 15)
            .checked_div(total_logins)
            .unwrap_or(0);
        let score = 100u32.saturating_sub(weak_pen + reuse_pen + totp_pen);

        Ok(MobileSecurityAudit {
            total_logins,
            score,
            weak_ids,
            reused_ids,
            no_totp_ids,
        })
    })
}

pub fn list_autofill_entries() -> Result<Vec<MobileAutofillEntry>, String> {
    with_store(|store, _| {
        let items = store.list_all_items().map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for item in items {
            if item.archived || item.deleted {
                continue;
            }
            if item.password.is_empty() && item.totp_uri.is_none() {
                continue;
            }
            let domains: Vec<String> = item
                .urls
                .iter()
                .filter_map(|u| normalize_domain(u))
                .collect();
            if domains.is_empty() {
                out.push(MobileAutofillEntry {
                    id: item.id.to_string(),
                    title: item.title.clone(),
                    domain: String::new(),
                    username: item.username.clone(),
                    password: item.password.as_str().to_string(),
                    totp_uri: item.totp_uri.as_ref().map(|t| t.as_str().to_string()),
                });
            } else {
                for domain in domains {
                    out.push(MobileAutofillEntry {
                        id: item.id.to_string(),
                        title: item.title.clone(),
                        domain,
                        username: item.username.clone(),
                        password: item.password.as_str().to_string(),
                        totp_uri: item.totp_uri.as_ref().map(|t| t.as_str().to_string()),
                    });
                }
            }
        }
        Ok(out)
    })
}

pub fn list_autofill_passkeys() -> Result<Vec<MobileAutofillPasskey>, String> {
    with_store(|store, _| {
        let items = store.list_all_items().map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for item in items {
            if item.archived || item.deleted || item.passkeys.is_empty() {
                continue;
            }
            for pk in &item.passkeys {
                if pk.credential_id.is_empty()
                    || pk.rp_id.is_empty()
                    || pk.private_key_pkcs8_b64.trim().is_empty()
                {
                    continue;
                }
                out.push(MobileAutofillPasskey {
                    item_id: item.id.to_string(),
                    title: item.title.clone(),
                    credential_id: pk.credential_id.clone(),
                    rp_id: pk.rp_id.clone(),
                    rp_name: pk.rp_name.clone(),
                    user_name: pk.user_name.clone(),
                    user_display_name: pk.user_display_name.clone(),
                    user_handle_b64: pk.user_handle_b64.clone(),
                    private_key_pkcs8_b64: pk.private_key_pkcs8_b64.as_str().to_string(),
                    sign_count: pk.sign_count,
                });
            }
        }
        Ok(out)
    })
}

#[derive(Debug, Clone)]
pub struct MobileAutofillProfile {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub subtitle: String,
    pub brand: String,
    pub last4: String,
    pub custom_fields: Vec<MobileCustomField>,
}

pub fn list_autofill_profiles() -> Result<Vec<MobileAutofillProfile>, String> {
    with_store(|store, _| {
        let items = store.list_all_items().map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for item in items {
            if item.archived || item.deleted {
                continue;
            }
            if !matches!(item.kind, ItemKind::Identity | ItemKind::Card) {
                continue;
            }
            let fields: Vec<MobileCustomField> = item
                .custom_fields
                .iter()
                .map(|f| MobileCustomField {
                    name: f.name.clone(),
                    value: f.value.as_str().to_string(),
                    kind: f.kind.clone(),
                    section: f.section.clone(),
                })
                .collect();
            let (subtitle, brand, last4) = if item.kind == ItemKind::Card {
                let raw_num = find_mobile_field(
                    &item,
                    &["numéro", "numero", "number", "ccnum", "card number"],
                    &["vérification", "verification", "cvv", "cvc", "téléphone", "phone", "pin"],
                )
                .unwrap_or("");
                let digits: String = raw_num.chars().filter(char::is_ascii_digit).collect();
                let l4 = if digits.len() >= 4 {
                    digits[digits.len() - 4..].to_string()
                } else {
                    String::new()
                };
                let b = find_mobile_field(&item, &["type", "brand", "réseau", "network"], &[])
                    .map(str::to_string)
                    .unwrap_or_else(|| {
                        if digits.starts_with('4') {
                            "Visa".into()
                        } else if digits.starts_with("34") || digits.starts_with("37") {
                            "Amex".into()
                        } else if digits.starts_with('5') {
                            "Mastercard".into()
                        } else {
                            "Carte".into()
                        }
                    });
                let sub = if l4.is_empty() {
                    b.clone()
                } else {
                    format!("{b} •••• {l4}")
                };
                (sub, b, l4)
            } else {
                let first =
                    find_mobile_field(&item, &["prénom", "prenom", "first name", "given"], &[]);
                let last = find_mobile_field(
                    &item,
                    &["nom", "nom de famille", "last name", "family", "surname"],
                    &["prénom", "prenom", "first", "utilisateur", "user"],
                );
                let email = find_mobile_field(&item, &["e-mail", "email", "courriel", "mail"], &[]);
                let name = match (first, last) {
                    (Some(f), Some(l)) if f != l => format!("{f} {l}"),
                    (Some(f), _) => f.to_string(),
                    (_, Some(l)) => l.to_string(),
                    (None, None) => String::new(),
                };
                let sub = match (name.is_empty(), email) {
                    (false, Some(m)) => format!("{name} · {m}"),
                    (true, Some(m)) => m.to_string(),
                    (false, None) => name,
                    (true, None) => "Identité".to_string(),
                };
                (sub, String::new(), String::new())
            };

            out.push(MobileAutofillProfile {
                id: item.id.to_string(),
                kind: item.kind.as_str().to_string(),
                title: item.title,
                subtitle,
                brand,
                last4,
                custom_fields: fields,
            });
        }
        Ok(out)
    })
}

fn find_mobile_field<'a>(item: &'a Item, patterns: &[&str], exclude: &[&str]) -> Option<&'a str> {
    let matches_name = |name: &str, exact: bool| -> bool {
        if exclude.iter().any(|ex| name.contains(ex)) {
            return false;
        }
        if exact {
            patterns.contains(&name)
        } else {
            patterns.iter().any(|p| name.contains(p))
        }
    };
    item.custom_fields
        .iter()
        .find(|f| matches_name(&f.name.trim().to_lowercase(), true))
        .or_else(|| {
            item.custom_fields
                .iter()
                .find(|f| matches_name(&f.name.trim().to_lowercase(), false))
        })
        .map(|f| f.value.as_str().trim())
        .filter(|v| !v.is_empty())
}

fn is_weak_password(pw: &str) -> bool {
    if pw.chars().count() < 12 {
        return true;
    }
    let has_lower = pw.chars().any(|c| c.is_ascii_lowercase());
    let has_upper = pw.chars().any(|c| c.is_ascii_uppercase());
    let has_digit = pw.chars().any(|c| c.is_ascii_digit());
    let has_symbol = pw.chars().any(|c| !c.is_ascii_alphanumeric());
    let classes = [has_lower, has_upper, has_digit, has_symbol]
        .into_iter()
        .filter(|b| *b)
        .count();
    classes < 3
}

fn normalize_domain(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let no_scheme = trimmed
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(trimmed);
    let host_port = no_scheme.split('/').next().unwrap_or("");
    let host = host_port
        .split('@')
        .next_back()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host).to_string();
    if host.is_empty() || !host.contains('.') {
        return None;
    }
    Some(host)
}

fn with_store<T>(run: impl FnOnce(&Store, &Path) -> Result<T, String>) -> Result<T, String> {
    let guard = session_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.as_ref().ok_or("coffre verrouillé")?;
    let store = active
        .node
        .store()
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    run(&store, &active.path)
}

fn with_store_mut<T>(run: impl FnOnce(&mut Store) -> Result<T, String>) -> Result<T, String> {
    let guard = session_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.as_ref().ok_or("coffre verrouillé")?;
    let mut store = active
        .node
        .store()
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let outcome = run(&mut store);
    drop(store);
    if outcome.is_ok() {
        active.node.notify_local_change();
    }
    outcome
}

fn parse_uuid(raw: &str) -> Result<Uuid, String> {
    Uuid::parse_str(raw.trim()).map_err(|_| "identifiant invalide".to_string())
}

fn to_summary(item: &Item) -> MobileItemSummary {
    MobileItemSummary {
        id: item.id.to_string(),
        vault_id: item.vault_id.to_string(),
        kind: item.kind.as_str().to_string(),
        title: item.title.clone(),
        username: item.username.clone(),
        urls: item.urls.clone(),
        tags: item.tags.clone(),
        favorite: item.favorite,
        archived: item.archived,
        deleted: item.deleted,
        has_password: !item.password.is_empty(),
        has_totp: item.totp_uri.is_some(),
        has_passkey: !item.passkeys.is_empty(),
        updated_ms: item.updated.ts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mobile_ffi_generates_password_and_unlocks_vault() {
        let pw = generate_password(24, true, true).unwrap();
        assert_eq!(pw.len(), 24);

        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("mobile.db");
        let path_str = db.display().to_string();
        assert!(!vault_exists(path_str.clone()));

        let status = unlock_or_create(
            path_str.clone(),
            "mot-de-passe-mobile-fort".into(),
            "Test iPhone".into(),
            true,
        )
        .unwrap();
        assert!(status.unlocked);
        assert!(vault_exists(path_str));
        assert_eq!(list_vaults().unwrap().len(), 1);

        let vaults = list_vaults().unwrap();
        let item_id = save_item(
            vaults[0].id.clone(),
            MobileItemDraft {
                id: None,
                kind: "login".into(),
                title: "MonApp".into(),
                urls: vec!["https://monapp.test".into()],
                username: "alice@example.com".into(),
                password: "secret-mobile-password".into(),
                totp_uri: None,
                notes: "Note test".into(),
                custom_fields: vec![],
                tags: vec!["Mobile".into()],
                favorite: true,
            },
        )
        .unwrap();

        let detail = get_item(item_id).unwrap();
        assert_eq!(detail.title, "MonApp");
        assert_eq!(detail.password, "secret-mobile-password");
        assert!(detail.favorite);

        lock_vault().unwrap();
        assert!(!is_unlocked());

        // Link a blank mobile vault to an existing Mac node via QR payload.
        let mac_dir = tempfile::tempdir().unwrap();
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let mut mac_store =
            Store::create(&mac_dir.path().join("mac.db"), "mac-pass-strong", &KdfParams::default())
                .unwrap();
        let personal = mac_store.ensure_personal_vault().unwrap();
        mac_store
            .put_item(
                personal,
                ItemDraft {
                    id: None,
                    kind: ItemKind::Login,
                    title: "Compte Mac".into(),
                    urls: vec!["https://mac.test".into()],
                    username: "user@mac.test".into(),
                    password: Zeroizing::new("secret-from-mac".into()),
                    totp_uri: None,
                    notes: Zeroizing::new(String::new()),
                    custom_fields: vec![],
                    tags: vec![],
                    favorite: true,
                    attachments: Vec::new(),
                    passkeys: Vec::new(),
                },
            )
            .unwrap();
        let mut mac_opts = NodeOptions::new("MacBook Test", mac_dir.path().join("peers.db"));
        mac_opts.auto_sync = false;
        let mac_node = rt.block_on(Node::bind(mac_store, mac_opts)).unwrap();
        let qr = mac_node.pairing_payload().unwrap();

        let preview = preview_pairing_qr(qr.clone()).unwrap();
        assert_eq!(preview.device_name, "MacBook Test");

        let linked_dir = tempfile::tempdir().unwrap();
        let linked_db = linked_dir.path().join("linked.db");
        let linked_status = link_device_from_qr(
            linked_db.display().to_string(),
            "mot-de-passe-iphone".into(),
            "iPhone Test".into(),
            qr,
        )
        .unwrap();
        assert!(linked_status.unlocked);
        assert_eq!(linked_status.vault_count, 1);
        assert_eq!(linked_status.item_count, 1);

        let items = list_items(None, "all".into()).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Compte Mac");

        let audit = security_audit().unwrap();
        assert_eq!(audit.total_logins, 1);
        assert_eq!(audit.no_totp_ids.len(), 1);

        let autofill = list_autofill_entries().unwrap();
        assert_eq!(autofill.len(), 1);
        assert_eq!(autofill[0].domain, "mac.test");

        lock_vault().unwrap();
        rt.block_on(mac_node.shutdown());
    }
}
