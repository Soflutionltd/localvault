mod macos;
mod settings;
mod touch;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::{Value, json};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, WindowEvent};
use tauri_plugin_dialog::DialogExt;
use uuid::Uuid;
use vault_core::{
    CustomField, Item, ItemDraft, ItemKind, KdfParams, OnePuxImportMode, PasswordOptions, Role,
    Store, VaultKind, encode_public_key, generate_password, preview_1password_1pux_file, totp_now,
};
use vault_native_host::{
    IpcServer, decode_key, load_or_create_host_key, load_trusted_hosts, localvault_dir,
    mcp_key_path, mcp_pub_path, native_manifest, public_key_of, save_trusted_hosts, socket_path,
    trusted_hosts_path,
};
use vault_sync::{Node, NodeOptions};
use zeroize::Zeroizing;

use crate::settings::{Settings, apply_launch_at_login};

const TRAY_ID: &str = "main-tray";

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
    settings: Mutex<Settings>,
    master_unlocked_this_run: Mutex<bool>,
    keep_awake: Mutex<macos::KeepAwake>,
}

pub fn run() {
    let trusted = load_trusted_hosts(&trusted_hosts_path()).unwrap_or_default();
    let initial_settings = Settings::load();
    let initial_keep_in_menu_bar = initial_settings.keep_in_menu_bar;
    let initial_menu_bar_click_action = initial_settings.menu_bar_click_action.clone();
    let state = Arc::new(AppState {
        session: Mutex::new(None),
        last_activity: Mutex::new(Instant::now()),
        server: IpcServer::new(trusted),
        copied: Mutex::new(Copied {
            text: Zeroizing::new(String::new()),
            generation: 0,
        }),
        copy_generation: Mutex::new(0),
        settings: Mutex::new(initial_settings),
        master_unlocked_this_run: Mutex::new(false),
        keep_awake: Mutex::new(macos::KeepAwake::default()),
    });
    let ipc_state = state.clone();
    let lock_state = state.clone();
    let close_state = state.clone();
    let tray_state = state.clone();

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(state)
        .setup(move |app| {
            setup_tray(
                app,
                tray_state.clone(),
                initial_keep_in_menu_bar,
                &initial_menu_bar_click_action,
            )?;
            let handler_state = ipc_state.clone();
            let server = ipc_state.server.clone();
            tauri::async_runtime::spawn(async move {
                let _ = server
                    .serve(&socket_path(), move |request| {
                        handle_ipc(&handler_state, request)
                    })
                    .await;
            });
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let mut last_wall = SystemTime::now();
                loop {
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    let now_wall = SystemTime::now();
                    let woke_from_sleep = now_wall
                        .duration_since(last_wall)
                        .map(|delta| delta > Duration::from_secs(12))
                        .unwrap_or(false);
                    last_wall = now_wall;

                    let (minutes, lock_on_sleep) = {
                        let s = lock_state
                            .settings
                            .lock()
                            .unwrap_or_else(|err| err.into_inner());
                        (s.auto_lock_minutes, s.lock_on_sleep_or_screen_lock)
                    };
                    let unlocked = lock_state
                        .session
                        .lock()
                        .unwrap_or_else(|err| err.into_inner())
                        .is_some();
                    if !unlocked {
                        continue;
                    }
                    let screen_or_sleep =
                        lock_on_sleep && (woke_from_sleep || macos::is_screen_locked());
                    let idle = macos::system_idle_seconds()
                        .map(Duration::from_secs_f64)
                        .unwrap_or_else(|| {
                            lock_state
                                .last_activity
                                .lock()
                                .unwrap_or_else(|err| err.into_inner())
                                .elapsed()
                        });
                    if screen_or_sleep || autolock_due(idle, minutes) {
                        lock_session(&lock_state).await;
                        let _ = handle.emit("vault-locked", ());
                    }
                }
            });
            Ok(())
        })
        .on_window_event(move |window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let keep = close_state
                    .settings
                    .lock()
                    .unwrap_or_else(|err| err.into_inner())
                    .keep_in_menu_bar;
                if keep {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![api])
        .build(tauri::generate_context!())
        .expect("fenêtre LocalVault");

    app.run(|app_handle, event| {
        if let RunEvent::Reopen {
            has_visible_windows: false,
            ..
        } = event
        {
            show_main_window(app_handle);
        }
    });
}

fn setup_tray(
    app: &tauri::App,
    state: Arc<AppState>,
    visible: bool,
    click_action: &str,
) -> tauri::Result<()> {
    let open_item = MenuItem::with_id(app, "tray_open", "Ouvrir LocalVault", true, None::<&str>)?;
    let lock_item = MenuItem::with_id(
        app,
        "tray_lock",
        "Verrouiller LocalVault",
        true,
        None::<&str>,
    )?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(
        app,
        "tray_quit",
        "Quitter LocalVault",
        true,
        None::<&str>,
    )?;
    let menu = Menu::with_items(app, &[&open_item, &lock_item, &sep, &quit_item])?;

    let click_state = state.clone();
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip("LocalVault")
        .show_menu_on_left_click(click_action == "menu")
        .on_tray_icon_event(move |tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let action = click_state
                    .settings
                    .lock()
                    .unwrap_or_else(|err| err.into_inner())
                    .menu_bar_click_action
                    .clone();
                if action == "open" {
                    show_main_window(tray.app_handle());
                }
            }
        })
        .on_menu_event(move |app_handle, event| match event.id().as_ref() {
            "tray_open" => show_main_window(app_handle),
            "tray_lock" => {
                let state = state.clone();
                let handle = app_handle.clone();
                tauri::async_runtime::spawn(async move {
                    lock_session(&state).await;
                    let _ = handle.emit("vault-locked", ());
                });
            }
            "tray_quit" => {
                let state = state.clone();
                let handle = app_handle.clone();
                tauri::async_runtime::spawn(async move {
                    lock_session(&state).await;
                    handle.exit(0);
                });
            }
            _ => {}
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon).icon_as_template(false);
    }

    let tray = builder.build(app)?;
    let _ = tray.set_visible(visible);
    Ok(())
}

fn show_main_window(app_handle: &AppHandle) {
    if let Some(window) = app_handle.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
enum Command {
    Status,
    GetSettings,
    SaveSettings {
        settings: Settings,
    },
    EnableTouchId {
        password: String,
    },
    DisableTouchId,
    CreateRecoveryCode,
    RevokeRecoveryCode,
    RecoverWithCode {
        path: String,
        recovery_code: String,
        new_password: String,
        remember_touch_id: bool,
    },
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
    DeleteVault {
        vault_id: String,
    },
    ListItems {
        vault_id: String,
    },
    ListAllItems,
    ListArchivedItems,
    ListDeletedItems,
    GetItem {
        item_id: String,
    },
    PutItem {
        vault_id: String,
        item: ItemDraft,
    },
    ToggleFavorite {
        item_id: String,
        favorite: bool,
    },
    ArchiveItem {
        item_id: String,
        archived: bool,
    },
    DeleteItem {
        item_id: String,
    },
    RestoreItem {
        item_id: String,
    },
    PurgeItem {
        item_id: String,
    },
    EmptyTrash,
    WifiQr {
        ssid: String,
        password: String,
        security: String,
    },
    SetLargeTypeActive {
        active: bool,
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
    PickImportFile,
    #[serde(rename = "preview_1pux")]
    Preview1Pux {
        path: String,
    },
    #[serde(rename = "import_1pux")]
    Import1Pux {
        path: String,
        mode: String,
        vault_id: Option<String>,
        #[serde(default)]
        delete_source: bool,
    },
    ImportCsvFile {
        vault_id: String,
        path: String,
    },
    ExportBackup {
        passphrase: String,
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
    ClearMcpAuth,
    InstallHost {
        host_path: String,
        extension_id: String,
    },
    Copy {
        text: String,
    },
}

#[tauri::command]
async fn api(
    app_handle: AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    command: Command,
) -> Result<Value, String> {
    match command {
        Command::Status | Command::PendingHost | Command::Totp { .. } | Command::GetSettings => {}
        _ => touch(&state),
    }
    match command {
        Command::Status => Ok(status(&state)),
        Command::GetSettings => {
            let current = state
                .settings
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .clone();
            Ok(json!(current))
        }
        Command::SaveSettings { settings } => {
            let normalized = settings.normalized();
            let prev_launch = state
                .settings
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .launch_at_login;
            if normalized.launch_at_login != prev_launch {
                apply_launch_at_login(normalized.launch_at_login)?;
            }
            normalized.save()?;
            if let Some(tray) = app_handle.tray_by_id(TRAY_ID) {
                let _ = tray.set_visible(normalized.keep_in_menu_bar);
                let _ = tray.set_show_menu_on_left_click(normalized.menu_bar_click_action == "menu");
            }
            *state.settings.lock().unwrap_or_else(|err| err.into_inner()) = normalized.clone();
            Ok(json!(normalized))
        }
        Command::EnableTouchId { password } => {
            let password = Zeroizing::new(password);
            let verified = with_store(&state, |store| {
                let ok = ui(store.verify_master_password(&password))?;
                Ok(json!(ok))
            })?;
            if verified != json!(true) {
                return Err("mot de passe maître incorrect".into());
            }
            touch::store_password(&password)?;
            {
                let mut current = state.settings.lock().unwrap_or_else(|err| err.into_inner());
                current.unlock_with_touch_id = true;
                let _ = current.save();
            }
            Ok(status(&state))
        }
        Command::DisableTouchId => {
            touch::clear_password();
            {
                let mut current = state.settings.lock().unwrap_or_else(|err| err.into_inner());
                current.unlock_with_touch_id = false;
                let _ = current.save();
            }
            Ok(status(&state))
        }
        Command::CreateRecoveryCode => with_store_mut(&state, |store| {
            let code = ui(store.create_recovery_code())?;
            let created_at = ui(store.has_recovery_code())?;
            Ok(json!({
                "code": code.as_str(),
                "created_at": created_at,
            }))
        }),
        Command::RevokeRecoveryCode => with_store_mut(&state, |store| {
            ui(store.revoke_recovery_code())?;
            Ok(json!({ "ok": true }))
        }),
        Command::RecoverWithCode {
            path,
            recovery_code,
            new_password,
            remember_touch_id,
        } => {
            let recovery_code = Zeroizing::new(recovery_code);
            let new_password = Zeroizing::new(new_password);
            let store =
                ui(Store::recover_with_code(Path::new(&path), &recovery_code, &new_password))?;
            let value = bind_store(&state, store, Path::new(&path), true).await?;
            if remember_touch_id {
                let _ = touch::store_password(&new_password);
            } else {
                touch::clear_password();
            }
            Ok(value)
        }
        Command::Unlock {
            path,
            password,
            create,
            remember_touch_id,
        } => {
            let password = Zeroizing::new(password);
            let value = open_vault(&state, Path::new(&path), &password, create, true).await?;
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
            let policy = device_unlock_policy(&state);
            if !policy.allowed {
                return Err(policy.reason.unwrap_or_else(|| {
                    "saisissez votre mot de passe maître pour déverrouiller".into()
                }));
            }
            let password = touch::load_password(
                policy.allow_biometrics,
                policy.allow_mac_password,
            )
            .await?;
            open_vault(&state, Path::new(&path), &password, false, false).await
        }
        Command::Lock => {
            lock_session(&state).await;
            Ok(status(&state))
        }
        Command::ListVaults => with_store(&state, |store| {
            let vaults = vaults_json(store)?;
            Ok(json!(vaults))
        }),
        Command::CreateVault { name, kind } => {
            let mut created_id: Option<String> = None;
            let res = with_store_mut(&state, |store| {
                let kind = VaultKind::parse(&kind).ok_or("type de coffre inconnu")?;
                let id = ui(store.create_vault(&name, kind))?;
                created_id = Some(id.to_string());
                Ok(json!({ "id": id }))
            })?;
            if let Some(id_str) = created_id {
                let mut settings = state.settings.lock().unwrap_or_else(|err| err.into_inner());
                let mut changed = false;
                for col in &mut settings.collections {
                    if col.include_new_vaults && !col.vault_ids.contains(&id_str) {
                        col.vault_ids.push(id_str.clone());
                        changed = true;
                    }
                }
                if changed {
                    let _ = settings.save();
                }
            }
            Ok(res)
        }
        Command::DeleteVault { vault_id } => {
            let res = with_store_mut(&state, |store| {
                ui(store.delete_vault(parse_uuid(&vault_id)?))?;
                Ok(json!({ "ok": true }))
            })?;
            let mut settings = state.settings.lock().unwrap_or_else(|err| err.into_inner());
            let mut changed = false;
            for col in &mut settings.collections {
                let before = col.vault_ids.len();
                col.vault_ids.retain(|v| v != &vault_id);
                if col.vault_ids.len() != before {
                    changed = true;
                }
            }
            if settings.default_save_vault == vault_id {
                settings.default_save_vault = "suggest".into();
                changed = true;
            }
            if changed {
                let _ = settings.save();
            }
            Ok(res)
        }
        Command::ListItems { vault_id } => with_store(&state, |store| {
            let id = parse_uuid(&vault_id)?;
            let items = ui(store.list_items(id))?;
            Ok(json!(items_public(&items)))
        }),
        Command::ListAllItems => with_store(&state, |store| {
            let items = ui(store.list_all_items())?;
            Ok(json!(items_public(&items)))
        }),
        Command::ListArchivedItems => with_store(&state, |store| {
            let items = ui(store.list_archived_items())?;
            Ok(json!(items_public(&items)))
        }),
        Command::ListDeletedItems => with_store(&state, |store| {
            let items = ui(store.list_deleted_items())?;
            Ok(json!(items_public(&items)))
        }),
        Command::GetItem { item_id } => with_store(&state, |store| {
            let item = ui(store.get_item_any(parse_uuid(&item_id)?))?;
            item_secret(&item)
        }),
        Command::PutItem { vault_id, item } => with_store_mut(&state, |store| {
            let saved = ui(store.put_item(parse_uuid(&vault_id)?, item))?;
            item_secret(&saved)
        }),
        Command::ToggleFavorite { item_id, favorite } => with_store_mut(&state, |store| {
            let saved = ui(store.set_favorite(parse_uuid(&item_id)?, favorite))?;
            item_secret(&saved)
        }),
        Command::ArchiveItem { item_id, archived } => with_store_mut(&state, |store| {
            let saved = ui(store.archive_item(parse_uuid(&item_id)?, archived))?;
            item_secret(&saved)
        }),
        Command::DeleteItem { item_id } => with_store_mut(&state, |store| {
            ui(store.delete_item(parse_uuid(&item_id)?))?;
            Ok(json!({ "ok": true }))
        }),
        Command::RestoreItem { item_id } => with_store_mut(&state, |store| {
            let saved = ui(store.restore_item(parse_uuid(&item_id)?))?;
            item_secret(&saved)
        }),
        Command::PurgeItem { item_id } => with_store_mut(&state, |store| {
            ui(store.purge_item(parse_uuid(&item_id)?))?;
            Ok(json!({ "ok": true }))
        }),
        Command::EmptyTrash => with_store_mut(&state, |store| {
            let count = ui(store.empty_trash())?;
            Ok(json!({ "purged": count }))
        }),
        Command::WifiQr {
            ssid,
            password,
            security,
        } => {
            let payload = wifi_qr_payload(&ssid, &password, &security);
            Ok(json!({ "svg": qr_svg(&payload)? }))
        }
        Command::SetLargeTypeActive { active } => {
            let keep_awake_enabled = state
                .settings
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .keep_awake_large_type;
            state
                .keep_awake
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .set_active(active && keep_awake_enabled);
            Ok(json!({ "ok": true }))
        }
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
        Command::PickImportFile => {
            if state
                .session
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .is_none()
            {
                return Err("coffre verrouillé".into());
            }
            let (tx, rx) = tokio::sync::oneshot::channel();
            app_handle
                .dialog()
                .file()
                .set_title("Choisir un export 1Password")
                .add_filter("Export 1Password (.1pux, .csv)", &["1pux", "csv"])
                .pick_file(move |picked| {
                    let path = picked
                        .and_then(|file| file.into_path().ok())
                        .map(|path| path.display().to_string());
                    let _ = tx.send(path);
                });
            let selected = rx.await.ok().flatten();
            Ok(json!({ "path": selected }))
        }
        Command::Preview1Pux { path } => {
            if state
                .session
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .is_none()
            {
                return Err("coffre verrouillé".into());
            }
            let file_path = PathBuf::from(&path);
            let preview = tokio::task::spawn_blocking(move || preview_1password_1pux_file(&file_path))
                .await
                .map_err(|err| err.to_string())?;
            let preview = ui(preview)?;
            Ok(json!(preview))
        }
        Command::Import1Pux {
            path,
            mode,
            vault_id,
            delete_source,
        } => {
            let import_mode = match mode.as_str() {
                "preserve" => OnePuxImportMode::PreserveVaults,
                "single" => {
                    let target = vault_id
                        .as_deref()
                        .ok_or("coffre cible manquant pour l'import unique")?;
                    OnePuxImportMode::SingleVault(parse_uuid(target)?)
                }
                _ => return Err("mode d'import inconnu".into()),
            };
            let file_path = PathBuf::from(&path);
            let mut report = with_store_mut(&state, |store| {
                let rep = ui(store.import_1password_1pux_file(&file_path, import_mode))?;
                Ok(json!(rep))
            })?;
            let mut source_deleted = false;
            let mut delete_error: Option<String> = None;
            if delete_source
                && file_path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("1pux"))
            {
                match std::fs::remove_file(&file_path) {
                    Ok(()) => source_deleted = true,
                    Err(err) => delete_error = Some(err.to_string()),
                }
            }
            if let Some(obj) = report.as_object_mut() {
                obj.insert("source_deleted".into(), json!(source_deleted));
                obj.insert("delete_error".into(), json!(delete_error));
            }
            Ok(report)
        }
        Command::ImportCsvFile { vault_id, path } => {
            let file_path = PathBuf::from(&path);
            let metadata = std::fs::metadata(&file_path)
                .map_err(|err| format!("fichier CSV introuvable : {err}"))?;
            if metadata.len() > 64 * 1024 * 1024 {
                return Err("fichier CSV trop volumineux (> 64 Mo)".into());
            }
            let csv = std::fs::read_to_string(&file_path)
                .map_err(|err| format!("lecture du CSV impossible : {err}"))?;
            with_store_mut(&state, |store| {
                let count = ui(store.import_1password_csv(parse_uuid(&vault_id)?, &csv))?;
                Ok(json!({ "count": count }))
            })
        }
        Command::ExportBackup { passphrase } => with_store(&state, |store| {
            if passphrase.len() < 8 {
                return Err("la phrase secrète de sauvegarde doit faire au moins 8 caractères".into());
            }
            let bytes = ui(store.export_backup(&passphrase))?;
            let dir = localvault_dir().join("backups");
            std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let out = dir.join(format!("localvault-{stamp}.lvbk"));
            std::fs::write(&out, bytes).map_err(|err| err.to_string())?;
            Ok(json!({ "path": out.display().to_string() }))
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
            let node = current_node(&state)?;
            let report = node
                .connect_with_pairing(&payload)
                .await
                .map_err(|err| err.to_string())?;
            Ok(json!({ "ok": true, "applied_ops": report.applied_ops }))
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
        Command::ClearMcpAuth => {
            let key_path = mcp_key_path();
            let pub_path = mcp_pub_path();
            let mut mcp_pub: Option<[u8; 32]> = None;
            if key_path.exists()
                && let Ok(secret) = load_or_create_host_key(&key_path)
            {
                mcp_pub = Some(public_key_of(&secret));
            } else if let Ok(text) = std::fs::read_to_string(&pub_path)
                && let Ok(bytes) = decode_key(text.trim())
            {
                mcp_pub = Some(bytes);
            }
            if let Some(pub_key) = mcp_pub {
                state.server.untrust(&pub_key);
                let mut trusted = load_trusted_hosts(&trusted_hosts_path()).unwrap_or_default();
                trusted.remove(&pub_key);
                save_trusted_hosts(&trusted_hosts_path(), &trusted)
                    .map_err(|err| err.to_string())?;
            }
            let _ = std::fs::remove_file(&key_path);
            let _ = std::fs::remove_file(&pub_path);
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
    let is_mcp = request.get("client").and_then(Value::as_str) == Some("mcp");

    if is_mcp {
        let enabled = state
            .settings
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .mcp_enabled;
        if !enabled {
            return Ok(json!({
                "id": id,
                "ok": false,
                "error": "Intégration MCP désactivée dans les réglages de LocalVault."
            }));
        }
    }

    if cmd == "lock" {
        state
            .keep_awake
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .stop();
        let taken = state
            .session
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .take();
        if let Some(session) = taken
            && let Ok(handle) = tokio::runtime::Handle::try_current()
        {
            handle.spawn(async move {
                session.node.shutdown().await;
            });
        }
        return Ok(json!({ "id": id, "ok": true, "unlocked": false }));
    }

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

    let vault_ids = parse_vault_ids(&request);

    let result = match cmd {
        "status" => {
            let settings = state
                .settings
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .clone();
            Ok(json!({
                "unlocked": true,
                "autofill": {
                    "suggest_inline": settings.autofill_suggest_inline,
                    "prompt_save": settings.autofill_prompt_save,
                    "copy_totp": settings.autofill_copy_totp,
                    "auto_submit": settings.autofill_auto_submit,
                },
                "labs": {
                    "qr_2fa_detect": settings.labs_qr_2fa_detect,
                    "recovery_codes_detect": settings.labs_recovery_codes_detect,
                    "lan_auto_sync": settings.labs_lan_auto_sync,
                },
            }))
        }
        "vaults" => with_store(state, |store| {
            let vaults = vaults_json(store)?;
            Ok(json!({ "vaults": vaults }))
        }),
        "list_items" => {
            let vault_id = request
                .get("vault_id")
                .and_then(Value::as_str)
                .map(str::to_string);
            let favorites_only = request
                .get("favorites_only")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let kind_filter = request
                .get("kind")
                .and_then(Value::as_str)
                .map(str::to_string);
            with_store(state, |store| {
                let items = match vault_id.as_deref().filter(|value| !value.is_empty()) {
                    Some(raw) => ui(store.list_items(parse_uuid(raw)?))?,
                    None => ui(store.list_all_items())?,
                };
                let filtered: Vec<Item> = items
                    .into_iter()
                    .filter(|item| vault_allowed(item.vault_id, vault_ids.as_ref()))
                    .filter(|item| !favorites_only || item.favorite)
                    .filter(|item| match kind_filter.as_deref() {
                        Some(raw) if !raw.is_empty() => ItemKind::parse(raw)
                            .is_some_and(|expected| item.kind == expected),
                        _ => true,
                    })
                    .collect();
                Ok(json!({ "items": items_public(&filtered) }))
            })
        }
        "autofill_profiles" => with_store(state, |store| {
            let items = ui(store.list_all_items())?;
            Ok(autofill_profiles_json(&items, vault_ids.as_ref()))
        }),
        "search" => {
            let query = request
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            with_store(state, |store| {
                let items = search_items_filtered(store, &query, vault_ids.as_ref())?;
                Ok(json!({ "items": items }))
            })
        }
        "matches" => {
            let url = request
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            with_store(state, |store| {
                let matches = search_items_filtered(store, &url, vault_ids.as_ref())?;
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
            let existing = match request.get("item_id").and_then(Value::as_str) {
                Some(raw) if !raw.is_empty() => Some(ui(store.get_item(parse_uuid(raw)?))?),
                _ => None,
            };
            let vault_id = match request.get("vault_id").and_then(Value::as_str) {
                Some(value) if !value.is_empty() => parse_uuid(value)?,
                _ => match existing.as_ref() {
                    Some(item) => item.vault_id,
                    None => ui(store.ensure_personal_vault())?,
                },
            };
            let kind = request
                .get("kind")
                .and_then(Value::as_str)
                .and_then(ItemKind::parse)
                .or_else(|| existing.as_ref().map(|item| item.kind))
                .unwrap_or(ItemKind::Login);

            let title = request
                .get("title")
                .and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty())
                .map(str::to_string)
                .or_else(|| existing.as_ref().map(|item| item.title.clone()))
                .unwrap_or_else(|| "Site".to_string());

            let urls = if let Some(url) = request
                .get("url")
                .and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty())
            {
                let mut list = existing
                    .as_ref()
                    .map(|item| item.urls.clone())
                    .unwrap_or_default();
                if !list.iter().any(|u| u == url) {
                    list.push(url.to_string());
                }
                list
            } else {
                existing
                    .as_ref()
                    .map(|item| item.urls.clone())
                    .unwrap_or_default()
            };

            let username = request
                .get("username")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| existing.as_ref().map(|item| item.username.clone()))
                .unwrap_or_default();

            let password = request
                .get("password")
                .and_then(Value::as_str)
                .map(|value| Zeroizing::new(value.to_string()))
                .or_else(|| existing.as_ref().map(|item| item.password.clone()))
                .unwrap_or_else(|| Zeroizing::new(String::new()));

            let notes = request
                .get("notes")
                .and_then(Value::as_str)
                .map(|value| Zeroizing::new(value.to_string()))
                .or_else(|| existing.as_ref().map(|item| item.notes.clone()))
                .unwrap_or_else(|| Zeroizing::new(String::new()));

            let mut custom_fields = match request.get("custom_fields").and_then(Value::as_array) {
                Some(entries) => entries
                    .iter()
                    .filter_map(|entry| {
                        let name = entry.get("name").and_then(Value::as_str)?.trim();
                        if name.is_empty() {
                            return None;
                        }
                        let value = entry.get("value").and_then(Value::as_str).unwrap_or("");
                        let field_kind = entry
                            .get("kind")
                            .and_then(Value::as_str)
                            .unwrap_or("text")
                            .to_string();
                        let section = entry
                            .get("section")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        Some(CustomField {
                            name: name.to_string(),
                            value: Zeroizing::new(value.to_string()),
                            kind: field_kind,
                            section,
                        })
                    })
                    .collect(),
                None => existing
                    .as_ref()
                    .map(|item| item.custom_fields.clone())
                    .unwrap_or_default(),
            };

            if let Some(raw_codes) = request.get("recovery_codes").and_then(Value::as_array) {
                let mut normalized_codes: Vec<Value> = Vec::new();
                let mut seen: HashSet<String> = HashSet::new();
                for entry in raw_codes {
                    let (code_str, used) = if let Some(s) = entry.as_str() {
                        (s.trim().to_string(), false)
                    } else if let Some(obj) = entry.as_object() {
                        let c = obj
                            .get("code")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        let u = obj.get("used").and_then(Value::as_bool).unwrap_or(false);
                        (c, u)
                    } else {
                        continue;
                    };
                    if code_str.is_empty() || !seen.insert(code_str.clone()) {
                        continue;
                    }
                    normalized_codes.push(json!({ "code": code_str, "used": used }));
                }
                custom_fields.retain(|f| f.kind != "recovery_codes");
                if !normalized_codes.is_empty() {
                    let serialized = serde_json::to_string(&normalized_codes)
                        .map_err(|err| err.to_string())?;
                    custom_fields.push(CustomField {
                        name: "Codes de secours 2FA".to_string(),
                        value: Zeroizing::new(serialized),
                        kind: "recovery_codes".to_string(),
                        section: "Sécurité".to_string(),
                    });
                }
            }

            let totp_uri = if request.get("clear_totp").and_then(Value::as_bool) == Some(true) {
                None
            } else {
                match request
                    .get("totp_uri")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                {
                    Some(raw) => {
                        let normalized = normalize_totp_uri(raw, &title, &username)?;
                        Some(Zeroizing::new(normalized))
                    }
                    None => existing.as_ref().and_then(|item| item.totp_uri.clone()),
                }
            };

            let draft = ItemDraft {
                id: existing.as_ref().map(|item| item.id),
                kind,
                title,
                urls,
                username,
                password,
                totp_uri,
                notes,
                custom_fields,
                tags: existing
                    .as_ref()
                    .map(|item| item.tags.clone())
                    .unwrap_or_default(),
                favorite: existing.as_ref().is_some_and(|item| item.favorite),
            };
            let saved = ui(store.put_item(vault_id, draft))?;
            let totp = saved.totp_uri.as_deref().and_then(|uri| totp_now(uri).ok());
            Ok(json!({
                "item_id": saved.id,
                "updated": existing.is_some(),
                "totp": totp.as_ref().map(|c| c.code.clone()),
                "totp_seconds": totp.as_ref().map(|c| c.seconds_remaining),
            }))
        }),
        "set_favorite" => with_store_mut(state, |store| {
            let item_id = parse_uuid(
                request
                    .get("item_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
            )?;
            let favorite = request
                .get("favorite")
                .and_then(Value::as_bool)
                .ok_or_else(|| "paramètre favorite manquant".to_string())?;
            let item = ui(store.set_favorite(item_id, favorite))?;
            Ok(json!({ "item_id": item.id, "favorite": item.favorite }))
        }),
        "archive_item" => with_store_mut(state, |store| {
            let item_id = parse_uuid(
                request
                    .get("item_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
            )?;
            let archived = request
                .get("archived")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let item = ui(store.archive_item(item_id, archived))?;
            Ok(json!({ "item_id": item.id, "archived": item.archived }))
        }),
        "delete_item" => with_store_mut(state, |store| {
            let item_id = parse_uuid(
                request
                    .get("item_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
            )?;
            ui(store.delete_item(item_id))?;
            Ok(json!({ "item_id": item_id, "deleted": true }))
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
    via_master_password: bool,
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
    bind_store(state, store, path, via_master_password).await
}

async fn bind_store(
    state: &AppState,
    mut store: Store,
    path: &Path,
    via_master_password: bool,
) -> Result<Value, String> {
    store
        .ensure_personal_vault()
        .map_err(|err| err.to_string())?;
    let _ = store.purge_expired_trash(30 * 86_400);
    let mut options = NodeOptions::new(device_name(), localvault_dir().join("peers.db"));
    options.auto_sync = true;
    let node = Node::bind(store, options)
        .await
        .map_err(|err| err.to_string())?;
    *state.session.lock().unwrap_or_else(|err| err.into_inner()) = Some(Session {
        node,
        path: path.to_path_buf(),
    });
    if via_master_password {
        *state
            .master_unlocked_this_run
            .lock()
            .unwrap_or_else(|err| err.into_inner()) = true;
        let now = now_epoch_secs();
        let mut current = state.settings.lock().unwrap_or_else(|err| err.into_inner());
        current.last_master_unlock_epoch = now;
        let _ = current.save();
    }
    touch(state);
    Ok(status(state))
}

async fn lock_session(state: &AppState) {
    state
        .keep_awake
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .stop();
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

struct DeviceUnlockPolicy {
    allowed: bool,
    allow_biometrics: bool,
    allow_mac_password: bool,
    reason: Option<String>,
}

fn evaluate_device_unlock(
    settings: &Settings,
    has_keychain_secret: bool,
    master_unlocked_this_run: bool,
    now_epoch: u64,
) -> DeviceUnlockPolicy {
    if !has_keychain_secret {
        return DeviceUnlockPolicy {
            allowed: false,
            allow_biometrics: false,
            allow_mac_password: false,
            reason: None,
        };
    }
    if settings.unlock_with_device == "never" {
        return DeviceUnlockPolicy {
            allowed: false,
            allow_biometrics: false,
            allow_mac_password: false,
            reason: Some("Déverrouillage avec l'appareil désactivé dans les réglages.".into()),
        };
    }
    if !settings.unlock_with_touch_id && !settings.unlock_with_mac_password {
        return DeviceUnlockPolicy {
            allowed: false,
            allow_biometrics: false,
            allow_mac_password: false,
            reason: Some("Touch ID et mot de passe Mac sont désactivés dans Sécurité.".into()),
        };
    }
    if settings.unlock_with_device == "after_master" && !master_unlocked_this_run {
        return DeviceUnlockPolicy {
            allowed: false,
            allow_biometrics: false,
            allow_mac_password: false,
            reason: Some("Saisissez votre mot de passe maître une première fois pour activer Touch ID sur cette session.".into()),
        };
    }
    if settings.require_master_password_days > 0 {
        let max_age = u64::from(settings.require_master_password_days).saturating_mul(86_400);
        if settings.last_master_unlock_epoch == 0
            || now_epoch.saturating_sub(settings.last_master_unlock_epoch) >= max_age
        {
            return DeviceUnlockPolicy {
                allowed: false,
                allow_biometrics: false,
                allow_mac_password: false,
                reason: Some("Vérification périodique : saisissez votre mot de passe maître.".into()),
            };
        }
    }
    DeviceUnlockPolicy {
        allowed: true,
        allow_biometrics: settings.unlock_with_touch_id,
        allow_mac_password: settings.unlock_with_mac_password,
        reason: None,
    }
}

fn device_unlock_policy(state: &AppState) -> DeviceUnlockPolicy {
    let settings = state
        .settings
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clone();
    let master_done = *state
        .master_unlocked_this_run
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    evaluate_device_unlock(&settings, touch::is_enabled(), master_done, now_epoch_secs())
}

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn status(state: &AppState) -> Value {
    let session = state.session.lock().unwrap_or_else(|err| err.into_inner());
    let current_settings = state
        .settings
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clone();
    let default_path = default_vault_path();
    let resolved_path = session
        .as_ref()
        .map(|session| session.path.clone())
        .unwrap_or(default_path);
    let recovery_created_at = session.as_ref().and_then(|s| {
        s.node
            .store()
            .lock()
            .ok()
            .and_then(|store| store.has_recovery_code().ok().flatten())
    });
    let has_recovery = if session.is_some() {
        recovery_created_at.is_some()
    } else {
        Store::has_recovery_code_on_disk(&resolved_path)
    };
    let master_done = *state
        .master_unlocked_this_run
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let policy = evaluate_device_unlock(
        &current_settings,
        touch::is_enabled(),
        master_done,
        now_epoch_secs(),
    );
    json!({
        "unlocked": session.is_some(),
        "path": resolved_path.display().to_string(),
        "exists": resolved_path.exists(),
        "touch_id": touch::is_enabled(),
        "can_device_unlock": policy.allowed,
        "device_unlock_reason": policy.reason,
        "has_recovery_code": has_recovery,
        "recovery_code_created_at": recovery_created_at,
        "pending_host": state.server.pending_key(),
        "trusted_hosts_count": state.server.trusted_count(),
        "host_path": suggested_binary_path("vault-native-host"),
        "mcp_path": suggested_binary_path("vault-mcp"),
        "cli_path": suggested_binary_path("vault-cli"),
        "version": env!("CARGO_PKG_VERSION"),
        "settings": current_settings,
    })
}

fn touch(state: &AppState) {
    *state
        .last_activity
        .lock()
        .unwrap_or_else(|err| err.into_inner()) = Instant::now();
}

fn copy_secret(state: &Arc<AppState>, text: String) -> Result<(), String> {
    let (clear_enabled, clear_seconds, allow_universal) = {
        let s = state.settings.lock().unwrap_or_else(|err| err.into_inner());
        (
            s.clipboard_clear_enabled,
            s.clipboard_clear_seconds,
            s.use_universal_clipboard,
        )
    };
    macos::copy_to_clipboard(&text, allow_universal)?;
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
    if !clear_enabled || clear_seconds == 0 {
        return Ok(());
    }
    let state = Arc::clone(state);
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(clear_seconds)).await;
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
                "vault_id": item.vault_id,
                "kind": item.kind.as_str(),
                "title": item.title,
                "username": item.username,
                "urls": item.urls,
                "tags": item.tags,
                "favorite": item.favorite,
                "archived": item.archived,
                "deleted": item.deleted,
                "deleted_at": item.deleted_at,
                "has_password": !item.password.is_empty(),
                "has_totp": item.totp_uri.is_some()
            })
        })
        .collect()
}

fn item_secret(item: &Item) -> Result<Value, String> {
    let totp = item.totp_uri.as_ref().and_then(|uri| totp_now(uri).ok());
    let custom_fields: Vec<Value> = item
        .custom_fields
        .iter()
        .map(|field| {
            json!({
                "name": field.name,
                "value": field.value.as_str(),
                "kind": field.kind,
                "section": field.section,
            })
        })
        .collect();
    Ok(json!({
        "id": item.id,
        "item_id": item.id,
        "vault_id": item.vault_id,
        "kind": item.kind.as_str(),
        "title": item.title,
        "username": item.username,
        "password": item.password.as_str(),
        "urls": item.urls,
        "notes": item.notes.as_str(),
        "custom_fields": custom_fields,
        "tags": item.tags,
        "favorite": item.favorite,
        "archived": item.archived,
        "deleted": item.deleted,
        "deleted_at": item.deleted_at,
        "totp_uri": item.totp_uri.as_ref().map(|value| value.as_str()),
        "totp": totp.as_ref().map(|code| code.code.clone()),
        "totp_seconds": totp.as_ref().map(|code| code.seconds_remaining),
        "totp_period": totp.as_ref().map(|code| code.period),
    }))
}

fn normalize_totp_uri(raw: &str, title: &str, username: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("clé 2FA vide".to_string());
    }
    let uri = if trimmed.to_ascii_lowercase().starts_with("otpauth://") {
        trimmed.to_string()
    } else {
        let cleaned: String = trimmed
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '-')
            .map(|c| c.to_ascii_uppercase())
            .collect();
        let valid_b32 = cleaned.len() >= 16
            && cleaned
                .chars()
                .all(|c| matches!(c, 'A'..='Z' | '2'..='7' | '='));
        if !valid_b32 {
            return Err("clé 2FA invalide (format Base32 ou otpauth:// attendu)".to_string());
        }
        let issuer = if title.trim().is_empty() {
            "LocalVault"
        } else {
            title.trim()
        };
        let account = if username.trim().is_empty() {
            "Compte"
        } else {
            username.trim()
        };
        let enc_issuer = encode_uri_component(issuer);
        let enc_account = encode_uri_component(account);
        format!("otpauth://totp/{enc_issuer}:{enc_account}?secret={cleaned}&issuer={enc_issuer}")
    };
    totp_now(&uri).map_err(|_| "clé 2FA invalide".to_string())?;
    Ok(uri)
}

fn encode_uri_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b'_' | b'.' | b'~') {
            out.push(*byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn parse_vault_ids(request: &Value) -> Option<HashSet<Uuid>> {
    let list = request.get("vault_ids").and_then(Value::as_array)?;
    let parsed: HashSet<Uuid> = list
        .iter()
        .filter_map(Value::as_str)
        .filter_map(|raw| Uuid::parse_str(raw).ok())
        .collect();
    if parsed.is_empty() {
        None
    } else {
        Some(parsed)
    }
}

fn vault_allowed(vault_id: Uuid, allowed: Option<&HashSet<Uuid>>) -> bool {
    match allowed {
        Some(set) => set.contains(&vault_id),
        None => true,
    }
}

fn card_brand_from_digits(digits: &str) -> &'static str {
    if digits.starts_with('4') {
        "Visa"
    } else if digits.starts_with("34") || digits.starts_with("37") {
        "Amex"
    } else if digits.starts_with("51")
        || digits.starts_with("52")
        || digits.starts_with("53")
        || digits.starts_with("54")
        || digits.starts_with("55")
        || digits
            .get(0..4)
            .and_then(|s| s.parse::<u16>().ok())
            .is_some_and(|n| (2221..=2720).contains(&n))
    {
        "Mastercard"
    } else if digits.starts_with("6011") || digits.starts_with("65") {
        "Discover"
    } else {
        "Carte"
    }
}

fn find_field_value<'a>(item: &'a Item, patterns: &[&str], exclude: &[&str]) -> Option<&'a str> {
    let matches_field = |name: &str, exact_only: bool| -> bool {
        if exclude.iter().any(|ex| name.contains(ex)) {
            return false;
        }
        if exact_only {
            patterns.contains(&name)
        } else {
            patterns.iter().any(|p| name.contains(p))
        }
    };
    item.custom_fields
        .iter()
        .find(|field| matches_field(&field.name.trim().to_lowercase(), true))
        .or_else(|| {
            item.custom_fields
                .iter()
                .find(|field| matches_field(&field.name.trim().to_lowercase(), false))
        })
        .map(|field| field.value.as_str().trim())
        .filter(|value| !value.is_empty())
}

fn autofill_profiles_json(items: &[Item], allowed_vaults: Option<&HashSet<Uuid>>) -> Value {
    let mut identities = Vec::new();
    let mut cards = Vec::new();
    for item in items {
        if item.archived || item.deleted || !vault_allowed(item.vault_id, allowed_vaults) {
            continue;
        }
        match item.kind {
            ItemKind::Identity => {
                let first =
                    find_field_value(item, &["prénom", "prenom", "first name", "given"], &[]);
                let last = find_field_value(
                    item,
                    &["nom", "nom de famille", "last name", "family", "surname"],
                    &["prénom", "prenom", "first", "utilisateur", "user", "titulaire"],
                );
                let email = find_field_value(item, &["e-mail", "email", "courriel", "mail"], &[])
                    .or_else(|| {
                        let u = item.username.trim();
                        (!u.is_empty()).then_some(u)
                    });
                let full_name = match (first, last) {
                    (Some(f), Some(l)) if f != l => format!("{f} {l}"),
                    (Some(f), _) => f.to_string(),
                    (_, Some(l)) => l.to_string(),
                    (None, None) => String::new(),
                };
                let subtitle = if let Some(mail) = email {
                    if !full_name.is_empty() && full_name != item.title {
                        format!("{full_name} · {mail}")
                    } else {
                        mail.to_string()
                    }
                } else {
                    full_name
                };
                identities.push(json!({
                    "id": item.id,
                    "vault_id": item.vault_id,
                    "kind": "identity",
                    "title": item.title,
                    "subtitle": subtitle,
                    "favorite": item.favorite,
                }));
            }
            ItemKind::Card => {
                let number = find_field_value(
                    item,
                    &["numéro", "numero", "number", "ccnum", "card number"],
                    &["vérification", "verification", "cvv", "cvc", "téléphone", "phone", "pin"],
                )
                .unwrap_or("");
                let digits: String = number.chars().filter(char::is_ascii_digit).collect();
                let last4 = if digits.len() >= 4 {
                    digits[digits.len() - 4..].to_string()
                } else {
                    String::new()
                };
                let explicit_brand =
                    find_field_value(item, &["type", "réseau", "brand", "network"], &[]);
                let brand = explicit_brand
                    .unwrap_or_else(|| card_brand_from_digits(&digits))
                    .to_string();
                let expiry = find_field_value(
                    item,
                    &["expiration", "expiry", "expire", "exp"],
                    &[],
                )
                .unwrap_or("");
                let subtitle = if !last4.is_empty() && !expiry.is_empty() {
                    format!("{brand} •••• {last4} · {expiry}")
                } else if !last4.is_empty() {
                    format!("{brand} •••• {last4}")
                } else {
                    brand.clone()
                };
                cards.push(json!({
                    "id": item.id,
                    "vault_id": item.vault_id,
                    "kind": "card",
                    "title": item.title,
                    "brand": brand,
                    "last4": last4,
                    "subtitle": subtitle,
                    "favorite": item.favorite,
                }));
            }
            _ => {}
        }
    }
    json!({
        "identities": identities,
        "cards": cards,
    })
}

fn search_items(store: &Store, query: &str) -> Result<Vec<Value>, String> {
    search_items_filtered(store, query, None)
}

fn search_items_filtered(
    store: &Store,
    query: &str,
    allowed_vaults: Option<&HashSet<Uuid>>,
) -> Result<Vec<Value>, String> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }
    if query.contains('.') || query.contains("://") {
        let domain_matches: Vec<Item> = store
            .search_by_domain(query)
            .map_err(|err| err.to_string())?
            .into_iter()
            .filter(|item| vault_allowed(item.vault_id, allowed_vaults))
            .collect();
        if !domain_matches.is_empty() {
            return Ok(items_public(&domain_matches));
        }
    }
    let needle = query.to_lowercase();
    let mut found = Vec::new();
    for item in store.list_all_items().map_err(|err| err.to_string())? {
        if !vault_allowed(item.vault_id, allowed_vaults) {
            continue;
        }
        if item.title.to_lowercase().contains(&needle)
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
        {
            found.push(item);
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
    let targets = [
        "Google/Chrome",
        "BraveSoftware/Brave-Browser",
        "Chromium",
        "Microsoft Edge",
    ];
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

fn suggested_binary_path(name: &str) -> String {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let candidate = dir.join(name);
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

fn wifi_escape(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace(';', "\\;")
        .replace(',', "\\,")
        .replace(':', "\\:")
        .replace('"', "\\\"")
}

fn wifi_qr_payload(ssid: &str, password: &str, security: &str) -> String {
    let sec_upper = security.trim().to_ascii_uppercase();
    let kind = if password.is_empty() || sec_upper == "NONE" || sec_upper == "OPEN" || sec_upper == "OUVERT" {
        "nopass"
    } else if sec_upper.contains("WEP") {
        "WEP"
    } else {
        "WPA"
    };
    format!(
        "WIFI:T:{kind};S:{};P:{};;",
        wifi_escape(ssid.trim()),
        wifi_escape(password),
    )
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

fn autolock_due(idle: Duration, auto_lock_minutes: u64) -> bool {
    if auto_lock_minutes == 0 {
        return false;
    }
    idle >= Duration::from_secs(auto_lock_minutes.saturating_mul(60))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_state(settings: Settings) -> AppState {
        AppState {
            session: Mutex::new(None),
            last_activity: Mutex::new(Instant::now()),
            server: IpcServer::new(Default::default()),
            copied: Mutex::new(Copied {
                text: Zeroizing::new(String::new()),
                generation: 0,
            }),
            copy_generation: Mutex::new(0),
            settings: Mutex::new(settings),
            master_unlocked_this_run: Mutex::new(false),
            keep_awake: Mutex::new(macos::KeepAwake::default()),
        }
    }

    #[test]
    fn autolock_respects_minutes_and_never() {
        assert!(!autolock_due(Duration::from_secs(99_999), 0));
        assert!(!autolock_due(Duration::from_secs(299), 5));
        assert!(autolock_due(Duration::from_secs(300), 5));
    }

    #[test]
    fn device_unlock_policy_enforces_mode_and_periodic_master() {
        let mut settings = Settings::default();
        assert!(evaluate_device_unlock(&settings, true, false, 10_000).allowed);

        settings.unlock_with_device = "never".into();
        assert!(!evaluate_device_unlock(&settings, true, true, 10_000).allowed);

        settings.unlock_with_device = "after_master".into();
        assert!(!evaluate_device_unlock(&settings, true, false, 10_000).allowed);
        assert!(evaluate_device_unlock(&settings, true, true, 10_000).allowed);

        settings.unlock_with_device = "always".into();
        settings.require_master_password_days = 7;
        settings.last_master_unlock_epoch = 1_000;
        assert!(evaluate_device_unlock(&settings, true, false, 1_000 + 6 * 86_400).allowed);
        assert!(!evaluate_device_unlock(&settings, true, false, 1_000 + 7 * 86_400).allowed);
    }

    #[test]
    fn wifi_qr_escapes_special_chars() {
        assert_eq!(
            wifi_qr_payload("Maison;5G", "a:b\\c", "WPA3"),
            "WIFI:T:WPA;S:Maison\\;5G;P:a\\:b\\\\c;;"
        );
        assert_eq!(
            wifi_qr_payload("Invite", "", "WPA2"),
            "WIFI:T:nopass;S:Invite;P:;;"
        );
    }

    #[test]
    fn ipc_refuses_secrets_while_locked() {
        let state = test_state(Settings::default());
        let reply = handle_ipc(&state, json!({"id": 7, "cmd": "reveal", "item_id": "x"})).unwrap();
        assert_eq!(reply["ok"], false);
        assert_eq!(reply["unlocked"], false);
        assert!(reply.get("password").is_none());
    }

    #[test]
    fn ipc_refuses_mcp_when_disabled_in_settings() {
        let state = test_state(Settings {
            mcp_enabled: false,
            ..Settings::default()
        });
        let reply = handle_ipc(
            &state,
            json!({"id": 8, "client": "mcp", "cmd": "vaults"}),
        )
        .unwrap();
        assert_eq!(reply["ok"], false);
        assert!(
            reply["error"]
                .as_str()
                .unwrap_or("")
                .contains("désactivée")
        );
    }

    #[test]
    fn import_commands_deserialize_with_exact_ui_tags() {
        let payloads = [
            json!({ "cmd": "pick_import_file" }),
            json!({ "cmd": "preview_1pux", "path": "/tmp/export.1pux" }),
            json!({
                "cmd": "import_1pux",
                "path": "/tmp/export.1pux",
                "mode": "preserve",
                "vault_id": null,
                "delete_source": false
            }),
            json!({
                "cmd": "import_csv",
                "vault_id": "00000000-0000-0000-0000-000000000000",
                "csv": "title,password\nA,B"
            }),
            json!({
                "cmd": "import_csv_file",
                "vault_id": "00000000-0000-0000-0000-000000000000",
                "path": "/tmp/export.csv"
            }),
        ];
        for payload in payloads {
            serde_json::from_value::<Command>(payload.clone())
                .unwrap_or_else(|err| panic!("échec désérialisation {payload}: {err}"));
        }
    }

    #[test]
    fn autofill_profiles_redacts_secrets_and_filters_vaults() {
        let db_path =
            std::env::temp_dir().join(format!("localvault-profiles-{}.db", Uuid::new_v4()));
        let mut store = Store::create(
            &db_path,
            "mot-de-passe-test",
            &KdfParams {
                memory_kib: 8 * 1024,
                iterations: 1,
                parallelism: 1,
            },
        )
        .unwrap();
        let personal = store.ensure_personal_vault().unwrap();
        let other = store.create_vault("Équipe", VaultKind::Shared).unwrap();
        store
            .put_item(
                personal,
                ItemDraft {
                    id: None,
                    kind: ItemKind::Card,
                    title: "Carte Principale".into(),
                    urls: Vec::new(),
                    username: String::new(),
                    password: Zeroizing::new(String::new()),
                    totp_uri: None,
                    notes: Zeroizing::new(String::new()),
                    custom_fields: vec![
                        CustomField {
                            name: "Numéro".into(),
                            value: Zeroizing::new("4111 2222 3333 4242".into()),
                            kind: "text".into(),
                            section: String::new(),
                        },
                        CustomField {
                            name: "N° de vérification".into(),
                            value: Zeroizing::new("987".into()),
                            kind: "password".into(),
                            section: String::new(),
                        },
                        CustomField {
                            name: "Date d'expiration".into(),
                            value: Zeroizing::new("08 / 2029".into()),
                            kind: "text".into(),
                            section: String::new(),
                        },
                    ],
                    tags: Vec::new(),
                    favorite: true,
                },
            )
            .unwrap();
        store
            .put_item(
                other,
                ItemDraft {
                    id: None,
                    kind: ItemKind::Identity,
                    title: "Profil Demo".into(),
                    urls: Vec::new(),
                    username: String::new(),
                    password: Zeroizing::new(String::new()),
                    totp_uri: None,
                    notes: Zeroizing::new(String::new()),
                    custom_fields: vec![
                        CustomField {
                            name: "Prénom".into(),
                            value: Zeroizing::new("Alex".into()),
                            kind: "text".into(),
                            section: String::new(),
                        },
                        CustomField {
                            name: "Nom".into(),
                            value: Zeroizing::new("Martin".into()),
                            kind: "text".into(),
                            section: String::new(),
                        },
                        CustomField {
                            name: "E-mail".into(),
                            value: Zeroizing::new("alex@example.com".into()),
                            kind: "email".into(),
                            section: String::new(),
                        },
                    ],
                    tags: Vec::new(),
                    favorite: false,
                },
            )
            .unwrap();

        let all = store.list_all_items().unwrap();
        let profiles = autofill_profiles_json(&all, None);
        let serialized = profiles.to_string();
        assert!(!serialized.contains("4111 2222"));
        assert!(!serialized.contains("987"));
        assert_eq!(profiles["cards"][0]["brand"], "Visa");
        assert_eq!(profiles["cards"][0]["last4"], "4242");
        assert_eq!(profiles["identities"][0]["subtitle"], "Alex Martin · alex@example.com");

        let only_personal: HashSet<Uuid> = [personal].into_iter().collect();
        let filtered = autofill_profiles_json(&all, Some(&only_personal));
        assert_eq!(filtered["cards"].as_array().unwrap().len(), 1);
        assert!(filtered["identities"].as_array().unwrap().is_empty());
        let _ = std::fs::remove_file(&db_path);
    }

    #[test]
    fn normalize_totp_uri_accepts_base32_and_otpauth() {
        let from_b32 = normalize_totp_uri("jbsw y3dp ehpk 3pxp", "MonApp", "alice@example.com")
            .expect("Base32 valid");
        assert!(from_b32.starts_with("otpauth://totp/MonApp:alice%40example.com?secret=JBSWY3DPEHPK3PXP"));
        assert_eq!(totp_now(&from_b32).unwrap().code.len(), 6);

        let from_uri = normalize_totp_uri(
            "otpauth://totp/MonApp:alice@example.com?secret=JBSWY3DPEHPK3PXP&issuer=MonApp",
            "MonApp",
            "alice@example.com",
        )
        .expect("otpauth valid");
        assert!(from_uri.starts_with("otpauth://totp/"));
        assert!(normalize_totp_uri("pas-valide", "MonApp", "").is_err());
    }

    #[tokio::test]
    async fn ipc_save_and_reveal_preserve_item_id_without_request_id_collision() {
        let db_path = std::env::temp_dir().join(format!("lv-ipc-id-{}.db", Uuid::new_v4()));
        let peers_path = std::env::temp_dir().join(format!("lv-ipc-peers-{}.db", Uuid::new_v4()));
        let mut store =
            Store::create(&db_path, "master-pass-1234", &KdfParams::default()).unwrap();
        let vault_id = store.ensure_personal_vault().unwrap();
        let mut options = NodeOptions::new("test-mac", peers_path.clone());
        options.auto_sync = false;
        let node = Node::bind(store, options).await.unwrap();
        let state = test_state(Settings::default());
        *state.session.lock().unwrap() = Some(Session {
            node,
            path: db_path.clone(),
        });

        let saved = handle_ipc(
            &state,
            json!({
                "id": 999999,
                "cmd": "save",
                "vault_id": vault_id.to_string(),
                "kind": "login",
                "title": "MonSite",
                "username": "alice@example.com",
                "password": "secret-password",
                "totp_uri": "JBSWY3DPEHPK3PXP",
            }),
        )
        .unwrap();
        assert_eq!(saved["id"], 999999);
        let item_id = saved["item_id"].as_str().expect("item_id UUID");
        assert!(Uuid::parse_str(item_id).is_ok());
        assert_eq!(saved["totp"].as_str().unwrap().len(), 6);

        let revealed = handle_ipc(
            &state,
            json!({
                "id": 888888,
                "cmd": "reveal",
                "item_id": item_id,
            }),
        )
        .unwrap();
        assert_eq!(revealed["id"], 888888);
        assert_eq!(revealed["item_id"].as_str().unwrap(), item_id);
        assert_eq!(revealed["totp"].as_str().unwrap().len(), 6);

        // Save recovery codes without clobbering existing fields
        let with_codes = handle_ipc(
            &state,
            json!({
                "id": 777777,
                "cmd": "save",
                "item_id": item_id,
                "recovery_codes": [
                    { "code": "AAAA1-BBBB2", "used": false },
                    { "code": "CCCC3-DDDD4", "used": true },
                ],
            }),
        )
        .unwrap();
        assert_eq!(with_codes["ok"], true);
        let revealed2 = handle_ipc(
            &state,
            json!({ "id": 777778, "cmd": "reveal", "item_id": item_id }),
        )
        .unwrap();
        assert_eq!(revealed2["username"], "alice@example.com");
        let rec_field = revealed2["custom_fields"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["kind"] == "recovery_codes")
            .expect("recovery_codes field present");
        assert!(rec_field["value"].as_str().unwrap().contains("AAAA1-BBBB2"));

        // Favorite, archive, delete IPC actions
        let fav = handle_ipc(
            &state,
            json!({ "id": 777779, "cmd": "set_favorite", "item_id": item_id, "favorite": true }),
        )
        .unwrap();
        assert_eq!(fav["favorite"], true);

        let arch = handle_ipc(
            &state,
            json!({ "id": 777780, "cmd": "archive_item", "item_id": item_id, "archived": true }),
        )
        .unwrap();
        assert_eq!(arch["archived"], true);

        let del = handle_ipc(
            &state,
            json!({ "id": 777781, "cmd": "delete_item", "item_id": item_id }),
        )
        .unwrap();
        assert_eq!(del["deleted"], true);

        let _ = std::fs::remove_file(&db_path);
        let _ = std::fs::remove_file(&peers_path);
    }
}
