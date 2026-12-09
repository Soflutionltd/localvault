mod touch;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;
use vault_core::{
    Item, ItemDraft, ItemKind, KdfParams, PasswordOptions, Role, Store, VaultKind,
    encode_public_key, generate_password, totp_now,
};
use vault_native_host::{
    IpcServer, decode_key, load_trusted_hosts, localvault_dir, native_manifest, save_trusted_hosts,
    socket_path, trusted_hosts_path,
};
use vault_sync::{Node, NodeOptions};
use zeroize::Zeroizing;

const AUTOLOCK: Duration = Duration::from_secs(5 * 60);
const CLIPBOARD_CLEAR: Duration = Duration::from_secs(30);

struct Session {
    node: Node,
    path: PathBuf,
}

struct Copied {
    text: Zeroizing<String>,
    generation: u64,
}

struct AppState {
    session: Mutex<Option<Session>>,
    last_activity: Mutex<Instant>,
    server: IpcServer,
    copied: Mutex<Copied>,
    copy_generation: Mutex<u64>,
}

pub fn run() {
    let trusted = load_trusted_hosts(&trusted_hosts_path()).unwrap_or_default();
    let state = Arc::new(AppState {
        session: Mutex::new(None),
        last_activity: Mutex::new(Instant::now()),
        server: IpcServer::new(trusted),
        copied: Mutex::new(Copied {
            text: Zeroizing::new(String::new()),
            generation: 0,
        }),
        copy_generation: Mutex::new(0),
    });
    let ipc_state = state.clone();
    let lock_state = state.clone();
    tauri::Builder::default()
        .manage(state)
        .setup(move |_app| {
            let handler_state = ipc_state.clone();
            let server = ipc_state.server.clone();
            tauri::async_runtime::spawn(async move {
                let _ = server
                    .serve(&socket_path(), move |request| {
                        handle_ipc(&handler_state, request)
                    })
                    .await;
            });
            tauri::async_runtime::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(15)).await;
                    let idle = lock_state
                        .last_activity
                        .lock()
                        .unwrap_or_else(|err| err.into_inner())
                        .elapsed();
                    if autolock_due(idle)
                        && lock_state
                            .session
                            .lock()
                            .unwrap_or_else(|err| err.into_inner())
                            .is_some()
                    {
                        lock_session(&lock_state).await;
                    }
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![api])
        .run(tauri::generate_context!())
        .expect("fenêtre LocalVault");
}

#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
enum Command {
    Status,
    Unlock {
        path: String,
        password: String,
        create: bool,
        remember_touch_id: bool,
    },
    UnlockTouchId {
        path: String,
    },
    Lock,
    ListVaults,
    CreateVault {
        name: String,
        kind: String,
    },
    ListItems {
        vault_id: String,
    },
    GetItem {
        item_id: String,
    },
    PutItem {
        vault_id: String,
        item: ItemDraft,
    },
    DeleteItem {
        item_id: String,
    },
    Search {
        query: String,
    },
    Totp {
        item_id: String,
    },
    Generate {
        length: usize,
        digits: bool,
        symbols: bool,
    },
    ImportCsv {
        vault_id: String,
        csv: String,
    },
    IdentityCard,
    ShareInvite {
        vault_id: String,
        card: String,
        label: String,
        role: String,
    },
    AcceptShare {
        payload: String,
    },
    ListMembers {
        vault_id: String,
    },
    RevokeMember {
        vault_id: String,
        ed25519: String,
    },
    PairingQr,
    AcceptPairing {
        payload: String,
    },
    Peers,
    SyncNow,
    PendingHost,
    ApproveHost {
        accept: bool,
    },
    InstallHost {
        host_path: String,
        extension_id: String,
    },
    Copy {
        text: String,
    },
}

#[tauri::command]
async fn api(state: tauri::State<'_, Arc<AppState>>, command: Command) -> Result<Value, String> {
    match command {
        Command::Status | Command::PendingHost | Command::Totp { .. } => {}
        _ => touch(&state),
    }
    match command {
        Command::Status => Ok(status(&state)),
        Command::Unlock {
            path,
            password,
            create,
            remember_touch_id,
        } => {
            let password = Zeroizing::new(password);
            let value = open_vault(&state, Path::new(&path), &password, create).await?;
            if remember_touch_id {
                if let Err(err) = touch::store_password(&password) {
                    lock_session(&state).await;
                    return Err(err);
                }
            } else {
                touch::clear_password();
            }
            Ok(value)
        }
        Command::UnlockTouchId { path } => {
            let password = touch::load_password().await?;
            open_vault(&state, Path::new(&path), &password, false).await
        }
        Command::Lock => {
            lock_session(&state).await;
            Ok(status(&state))
        }
        Command::ListVaults => with_store(&state, |store| {
            let vaults = vaults_json(store)?;
            Ok(json!(vaults))
        }),
        Command::CreateVault { name, kind } => with_store_mut(&state, |store| {
            let kind = VaultKind::parse(&kind).ok_or("type de coffre inconnu")?;
            let id = ui(store.create_vault(&name, kind))?;
            Ok(json!({ "id": id }))
        }),
        Command::ListItems { vault_id } => with_store(&state, |store| {
            let id = parse_uuid(&vault_id)?;
            let items = ui(store.list_items(id))?;
            Ok(json!(items_public(&items)))
        }),
        Command::GetItem { item_id } => with_store(&state, |store| {
            let item = ui(store.get_item(parse_uuid(&item_id)?))?;
            item_secret(&item)
        }),
        Command::PutItem { vault_id, item } => with_store_mut(&state, |store| {
            let saved = ui(store.put_item(parse_uuid(&vault_id)?, item))?;
            item_secret(&saved)
        }),
        Command::DeleteItem { item_id } => with_store_mut(&state, |store| {
            ui(store.delete_item(parse_uuid(&item_id)?))?;
            Ok(json!({ "ok": true }))
        }),
        Command::Search { query } => with_store(&state, |store| {
            let items = search_items(store, &query)?;
            Ok(json!(items))
        }),
        Command::Totp { item_id } => with_store(&state, |store| {
            let item = ui(store.get_item(parse_uuid(&item_id)?))?;
            let uri = item
                .totp_uri
                .as_deref()
                .ok_or("cette entrée n'a pas de code 2FA")?;
            let code = ui(totp_now(uri))?;
            Ok(json!({
                "code": code.code,
                "seconds_remaining": code.seconds_remaining,
                "period": code.period
            }))
        }),
        Command::Generate {
            length,
            digits,
            symbols,
        } => {
            let options = PasswordOptions {
                length,
                digits,
                symbols,
                ..PasswordOptions::default()
            };
            let password = ui(generate_password(options))?;
            Ok(json!({ "password": password }))
        }
        Command::ImportCsv { vault_id, csv } => with_store_mut(&state, |store| {
            let count = ui(store.import_1password_csv(parse_uuid(&vault_id)?, &csv))?;
            Ok(json!({ "count": count }))
        }),
        Command::IdentityCard => {
            let card = current_node(&state)?
                .identity_card()
                .map_err(|err| err.to_string())?;
            Ok(json!({ "payload": card, "svg": qr_svg(&card)? }))
        }
        Command::ShareInvite {
            vault_id,
            card,
            label,
            role,
        } => {
            let role = Role::parse(&role).ok_or("rôle inconnu")?;
            let payload = current_node(&state)?
                .share_invite(parse_uuid(&vault_id)?, &card, &label, role)
                .map_err(|err| err.to_string())?;
            Ok(json!({ "payload": payload, "svg": qr_svg(&payload).unwrap_or_default() }))
        }
        Command::AcceptShare { payload } => {
            current_node(&state)?
                .accept_share(&payload)
                .map_err(|err| err.to_string())?;
            Ok(json!({ "ok": true }))
        }
        Command::ListMembers { vault_id } => with_store(&state, |store| {
            let members = ui(store.list_members(parse_uuid(&vault_id)?))?;
            Ok(json!(
                members
                    .into_iter()
                    .map(|member| json!({
                        "ed25519": encode_public_key(&member.ed25519),
                        "role": member.role.as_str(),
                        "label": member.label,
                        "removed": member.removed,
                    }))
                    .collect::<Vec<_>>()
            ))
        }),
        Command::RevokeMember { vault_id, ed25519 } => with_store_mut(&state, |store| {
            let key = vault_core::decode_public_key(&ed25519).map_err(|err| err.to_string())?;
            ui(store.revoke(parse_uuid(&vault_id)?, &key))?;
            Ok(json!({ "ok": true }))
        }),
        Command::PairingQr => {
            let payload = current_node(&state)?
                .pairing_payload()
                .map_err(|err| err.to_string())?;
            Ok(json!({ "payload": payload, "svg": qr_svg(&payload)? }))
        }
        Command::AcceptPairing { payload } => {
            current_node(&state)?
                .accept_pairing(&payload)
                .map_err(|err| err.to_string())?;
            Ok(json!({ "ok": true }))
        }
        Command::Peers => {
            let peers = current_node(&state)?
                .trusted_peers()
                .map_err(|err| err.to_string())?;
            Ok(json!(peers))
        }
        Command::SyncNow => {
            let node = current_node(&state)?;
            let reports = node.sync_now().await.map_err(|err| err.to_string())?;
            Ok(json!({ "peers": reports.len() }))
        }
        Command::PendingHost => Ok(json!({ "public_key": state.server.pending_key() })),
        Command::ApproveHost { accept } => {
            if accept && let Some(key) = state.server.pending_key() {
                let bytes = decode_key(&key).map_err(|err| err.to_string())?;
                state.server.trust(bytes);
                let mut trusted = load_trusted_hosts(&trusted_hosts_path()).unwrap_or_default();
                trusted.insert(bytes);
                save_trusted_hosts(&trusted_hosts_path(), &trusted)
                    .map_err(|err| err.to_string())?;
            }
            let _ = state.server.decide(accept);
            Ok(json!({ "ok": true }))
        }
        Command::InstallHost {
            host_path,
            extension_id,
        } => {
            install_host(Path::new(&host_path), &extension_id)?;
            Ok(json!({ "ok": true }))
        }
        Command::Copy { text } => {
            copy_secret(state.inner(), text)?;
            Ok(json!({ "ok": true }))
        }
    }
}

fn handle_ipc(state: &AppState, request: Value) -> std::result::Result<Value, String> {
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    let cmd = request.get("cmd").and_then(Value::as_str).unwrap_or("");
    if state
        .session
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .is_none()
    {
        return Ok(
            json!({ "id": id, "ok": false, "unlocked": false, "error": "coffre verrouillé" }),
        );
    }
    let result = match cmd {
        "status" => Ok(json!({ "unlocked": true })),
        "vaults" => with_store(state, |store| {
            let vaults = vaults_json(store)?;
            Ok(json!({ "vaults": vaults }))
        }),
        "matches" => {
            let url = request
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            with_store(state, |store| {
                let matches = search_items(store, &url)?;
                Ok(json!({ "matches": matches }))
            })
        }
        "reveal" | "totp" => {
            let item_id = request.get("item_id").and_then(Value::as_str).unwrap_or("");
            with_store(state, |store| {
                let item = ui(store.get_item(parse_uuid(item_id)?))?;
                if cmd == "totp" {
                    let uri = item.totp_uri.as_deref().ok_or("code 2FA absent")?;
                    let code = ui(totp_now(uri))?;
                    return Ok(
                        json!({ "code": code.code, "seconds_remaining": code.seconds_remaining }),
                    );
                }
                item_secret(&item)
            })
        }
        "save" => with_store_mut(state, |store| {
            let vault_id = match request.get("vault_id").and_then(Value::as_str) {
                Some(value) if !value.is_empty() => parse_uuid(value)?,
                _ => ui(store.list_vaults())?
                    .first()
                    .map(|vault| vault.id)
                    .ok_or("aucun coffre")?,
            };
            let draft = ItemDraft {
                id: None,
                kind: ItemKind::Login,
                title: request
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("Site")
                    .to_string(),
                urls: request
                    .get("url")
                    .and_then(Value::as_str)
                    .map(|url| vec![url.to_string()])
                    .unwrap_or_default(),
                username: request
                    .get("username")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                password: Zeroizing::new(
                    request
                        .get("password")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                ),
                totp_uri: None,
                notes: Zeroizing::new(String::new()),
                custom_fields: Vec::new(),
                favorite: false,
            };
            let saved = ui(store.put_item(vault_id, draft))?;
            Ok(json!({ "id": saved.id }))
        }),
        _ => Err("commande inconnue".to_string()),
    };
    match result {
        Ok(mut value) => {
            if let Some(object) = value.as_object_mut() {
                object.insert("id".into(), id);
                object.entry("ok").or_insert(json!(true));
            }
            Ok(value)
        }
        Err(err) => Ok(json!({ "id": id, "ok": false, "error": err })),
    }
}

async fn open_vault(
    state: &AppState,
    path: &Path,
    password: &str,
    create: bool,
) -> Result<Value, String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    let store = if create {
        Store::create(path, password, &KdfParams::default())
    } else {
        Store::open(path, password)
    }
    .map_err(|err| err.to_string())?;
    let mut options = NodeOptions::new(device_name(), localvault_dir().join("peers.db"));
    options.auto_sync = true;
    let node = Node::bind(store, options)
        .await
        .map_err(|err| err.to_string())?;
    *state.session.lock().unwrap_or_else(|err| err.into_inner()) = Some(Session {
        node,
        path: path.to_path_buf(),
    });
    touch(state);
    Ok(status(state))
}

async fn lock_session(state: &AppState) {
    let session = state
        .session
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .take();
    if let Some(session) = session {
        session.node.shutdown().await;
    }
}

fn with_store(
    state: &AppState,
    run: impl FnOnce(&Store) -> Result<Value, String>,
) -> Result<Value, String> {
    let session = state.session.lock().unwrap_or_else(|err| err.into_inner());
    let session = session.as_ref().ok_or("coffre verrouillé")?;
    let store = session
        .node
        .store()
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    run(&store)
}

fn with_store_mut(
    state: &AppState,
    run: impl FnOnce(&mut Store) -> Result<Value, String>,
) -> Result<Value, String> {
    let session = state.session.lock().unwrap_or_else(|err| err.into_inner());
    let session = session.as_ref().ok_or("coffre verrouillé")?;
    let mut store = session
        .node
        .store()
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    run(&mut store)
}

fn current_node(state: &AppState) -> Result<Node, String> {
    state
        .session
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .as_ref()
        .map(|session| session.node.clone())
        .ok_or("coffre verrouillé".to_string())
}

fn status(state: &AppState) -> Value {
    let session = state.session.lock().unwrap_or_else(|err| err.into_inner());
    let path = default_vault_path();
    json!({
        "unlocked": session.is_some(),
        "path": session.as_ref().map(|session| session.path.display().to_string()).unwrap_or_else(|| path.display().to_string()),
        "exists": session.as_ref().map(|session| session.path.exists()).unwrap_or_else(|| path.exists()),
        "touch_id": touch::is_enabled(),
        "pending_host": state.server.pending_key(),
        "host_path": suggested_host_path(),
    })
}

fn touch(state: &AppState) {
    *state
        .last_activity
        .lock()
        .unwrap_or_else(|err| err.into_inner()) = Instant::now();
}

fn copy_secret(state: &Arc<AppState>, text: String) -> Result<(), String> {
    let mut clipboard = arboard::Clipboard::new().map_err(|err| err.to_string())?;
    clipboard.set_text(&text).map_err(|err| err.to_string())?;
    let generation = {
        let mut counter = state
            .copy_generation
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        *counter = counter.saturating_add(1);
        *counter
    };
    *state.copied.lock().unwrap_or_else(|err| err.into_inner()) = Copied {
        text: Zeroizing::new(text),
        generation,
    };
    let state = Arc::clone(state);
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(CLIPBOARD_CLEAR).await;
        let current = state.copied.lock().unwrap_or_else(|err| err.into_inner());
        if current.generation != generation {
            return;
        }
        let expected = current.text.clone();
        drop(current);
        let Ok(mut clipboard) = arboard::Clipboard::new() else {
            return;
        };
        if clipboard.get_text().ok().as_deref() == Some(expected.as_str()) {
            let _ = clipboard.set_text("");
        }
    });
    Ok(())
}

fn vaults_json(store: &Store) -> Result<Vec<Value>, String> {
    Ok(store
        .list_vaults()
        .map_err(|err| err.to_string())?
        .into_iter()
        .map(|vault| {
            json!({
                "id": vault.id,
                "name": vault.name,
                "kind": vault.kind.as_str(),
                "role": vault.role.as_str()
            })
        })
        .collect())
}

fn items_public(items: &[Item]) -> Vec<Value> {
    items
        .iter()
        .map(|item| {
            json!({
                "id": item.id,
                "title": item.title,
                "username": item.username,
                "urls": item.urls,
                "has_password": !item.password.is_empty(),
                "has_totp": item.totp_uri.is_some()
            })
        })
        .collect()
}

fn item_secret(item: &Item) -> Result<Value, String> {
    let totp = item.totp_uri.as_ref().and_then(|uri| totp_now(uri).ok());
    Ok(json!({
        "id": item.id,
        "vault_id": item.vault_id,
        "kind": match item.kind {
            ItemKind::Login => "login",
            ItemKind::SecureNote => "securenote",
            ItemKind::Card => "card",
        },
        "title": item.title,
        "username": item.username,
        "password": item.password.as_str(),
        "urls": item.urls,
        "notes": item.notes.as_str(),
        "totp_uri": item.totp_uri.as_ref().map(|value| value.as_str()),
        "totp": totp.as_ref().map(|code| code.code.clone()),
        "totp_seconds": totp.as_ref().map(|code| code.seconds_remaining),
        "totp_period": totp.as_ref().map(|code| code.period),
    }))
}

fn search_items(store: &Store, query: &str) -> Result<Vec<Value>, String> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }
    if query.contains('.') || query.contains("://") {
        return Ok(items_public(
            &store
                .search_by_domain(query)
                .map_err(|err| err.to_string())?,
        ));
    }
    let needle = query.to_lowercase();
    let mut found = Vec::new();
    for vault in store.list_vaults().map_err(|err| err.to_string())? {
        for item in store.list_items(vault.id).map_err(|err| err.to_string())? {
            if item.title.to_lowercase().contains(&needle)
                || item.username.to_lowercase().contains(&needle)
            {
                found.push(item);
            }
        }
    }
    Ok(items_public(&found))
}

fn install_host(host_path: &Path, extension_id: &str) -> Result<(), String> {
    if !host_path.is_file() {
        return Err("binaire de l'hôte introuvable".into());
    }
    let manifest = native_manifest(host_path, extension_id)
        .map_err(|_| "identifiant d'extension invalide".to_string())?;
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or("dossier personnel introuvable")?;
    let targets = ["Google/Chrome", "Chromium", "Microsoft Edge"];
    let mut wrote = false;
    for browser in targets {
        let dir = home
            .join("Library/Application Support")
            .join(browser)
            .join("NativeMessagingHosts");
        if browser != "Google/Chrome" && !dir.parent().is_some_and(|parent| parent.exists()) {
            continue;
        }
        std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
        std::fs::write(dir.join("com.localvault.host.json"), &manifest)
            .map_err(|err| err.to_string())?;
        wrote = true;
    }
    if !wrote {
        return Err("aucun dossier de navigateur".into());
    }
    Ok(())
}

fn default_vault_path() -> PathBuf {
    localvault_dir().join("vault.db")
}

fn suggested_host_path() -> String {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let candidate = dir.join("vault-native-host");
        if candidate.is_file() {
            return candidate.display().to_string();
        }
    }
    String::new()
}

fn device_name() -> String {
    let output = std::process::Command::new("scutil")
        .args(["--get", "ComputerName"])
        .output();
    let Ok(output) = output else {
        return "Mac".into();
    };
    let name = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if name.is_empty() { "Mac".into() } else { name }
}

fn ui<T>(result: vault_core::Result<T>) -> Result<T, String> {
    result.map_err(|err| err.to_string())
}

fn qr_svg(payload: &str) -> Result<String, String> {
    let code = qrcode::QrCode::new(payload.as_bytes()).map_err(|err| err.to_string())?;
    Ok(code
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(220, 220)
        .build())
}

fn parse_uuid(value: &str) -> Result<Uuid, String> {
    Uuid::parse_str(value).map_err(|_| "identifiant invalide".to_string())
}

fn autolock_due(idle: Duration) -> bool {
    idle >= AUTOLOCK
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locks_after_five_minutes() {
        assert!(!autolock_due(Duration::from_secs(299)));
        assert!(autolock_due(Duration::from_secs(300)));
    }

    #[test]
    fn ipc_refuses_secrets_while_locked() {
        let state = AppState {
            session: Mutex::new(None),
            last_activity: Mutex::new(Instant::now()),
            server: IpcServer::new(Default::default()),
            copied: Mutex::new(Copied {
                text: Zeroizing::new(String::new()),
                generation: 0,
            }),
            copy_generation: Mutex::new(0),
        };
        let reply = handle_ipc(&state, json!({"id": 7, "cmd": "reveal", "item_id": "x"})).unwrap();
        assert_eq!(reply["ok"], false);
        assert_eq!(reply["unlocked"], false);
        assert!(reply.get("password").is_none());
    }
}
