use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use uuid::Uuid;
use vault_core::{
    CustomField, Item, ItemDraft, ItemKind, KdfParams, OnePuxImportMode, PasswordOptions, Store,
    VaultKind, generate_password as core_generate_password, preview_1password_1pux_file, totp_now,
};
use vault_sync::{Node, NodeOptions};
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

pub fn vault_exists(path: String) -> bool {
    Path::new(&path).is_file()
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

pub fn get_pairing_payload() -> Result<String, String> {
    let guard = session_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.as_ref().ok_or("coffre verrouillé")?;
    active.node.pairing_payload().map_err(|e| e.to_string())
}

pub fn accept_pairing(payload: String) -> Result<(), String> {
    let guard = session_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.as_ref().ok_or("coffre verrouillé")?;
    active.node.accept_pairing(&payload).map_err(|e| e.to_string())
}

pub fn list_peers() -> Result<Vec<MobilePeer>, String> {
    let guard = session_lock().lock().unwrap_or_else(|err| err.into_inner());
    let active = guard.as_ref().ok_or("coffre verrouillé")?;
    let peers = active.node.trusted_peers().map_err(|e| e.to_string())?;
    Ok(peers
        .into_iter()
        .map(|peer| MobilePeer {
            device_name: peer.clone(),
            endpoint_id: peer,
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
    run(&mut store)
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
    }
}
