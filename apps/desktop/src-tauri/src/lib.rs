/// The backend, shared with the other shells: see `crates/vault-desktop-engine`.
pub use vault_desktop_engine as engine;

mod otpauth_link;
mod tauri_host;
mod updater;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use serde_json::Value;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WindowEvent};
use vault_native_host::{
    host_key_path, load_or_create_host_key, load_trusted_hosts, localvault_dir, public_key_of,
    save_trusted_hosts, socket_path, trusted_hosts_path,
};

use crate::engine::host::Host;
use crate::engine::settings::{self, Settings};
use crate::engine::{
    AppState, Command, account_link, autolock_due, dispatch, handle_ipc_async, install_host,
    invitation_file, lock_account, macos, open_path_in_os, open_url_in_os,
    suggested_binary_path, touch_embedded,
};
use crate::tauri_host::TauriHost;

const TRAY_ID: &str = "main-tray";
static EXPLICIT_QUIT: AtomicBool = AtomicBool::new(false);

pub(crate) fn allow_explicit_exit() {
    EXPLICIT_QUIT.store(true, Ordering::SeqCst);
}

pub fn run() {
    let mut trusted = load_trusted_hosts(&trusted_hosts_path()).unwrap_or_default();
    if let Ok(local_host_key) = load_or_create_host_key(&host_key_path()) {
        let local_pub = public_key_of(&local_host_key);
        if trusted.insert(local_pub) {
            let _ = save_trusted_hosts(&trusted_hosts_path(), &trusted);
        }
    }
    let mut initial_settings = Settings::load().normalized();
    if !initial_settings.launch_at_login_default_applied {
        initial_settings.launch_at_login = true;
        initial_settings.launch_at_login_default_applied = true;
        let _ = initial_settings.save();
    }
    let initial_launch_at_login = initial_settings.launch_at_login;
    let start_hidden = take_relaunch_window_hidden()
        .unwrap_or_else(|| std::env::args().any(|arg| arg == HIDDEN_START_ARG));
    let initial_keep_in_menu_bar = initial_settings.keep_in_menu_bar;
    let initial_menu_bar_click_action = initial_settings.menu_bar_click_action.clone();
    let state = Arc::new(AppState::new(
        trusted,
        initial_settings,
        env!("CARGO_PKG_VERSION"),
    ));
    let ipc_state = state.clone();
    let lock_state = state.clone();
    let close_state = state.clone();
    let tray_state = state.clone();
    let menu_state = state.clone();
    let menu_event_state = state.clone();
    let run_state = state.clone();

    let builder = otpauth_link::builder()
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_dialog::init());
    // The Mac App Store edition updates through the store and opens at login through
    // ServiceManagement: neither plugin is loaded there.
    #[cfg(not(feature = "app-store"))]
    let builder = builder
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .app_name("LocalVault")
                .args([HIDDEN_START_ARG])
                .build(),
        );
    let app = builder
        .manage(state)
        .manage(otpauth_link::PendingOtpauthLink::default())
        .on_menu_event(move |app_handle, event| {
            let id = event.id().as_ref();
            match id {
                "menu_lock" => {
                    let state = menu_event_state.clone();
                    let handle = app_handle.clone();
                    tauri::async_runtime::spawn(async move {
                        lock_account(&state, None).await;
                        let _ = handle.emit("vault-locked", ());
                    });
                }
                "menu_quit" => {
                    let keep = menu_event_state
                        .settings
                        .lock()
                        .unwrap_or_else(|err| err.into_inner())
                        .keep_in_menu_bar;
                    if keep {
                        hide_to_menu_bar(app_handle);
                    } else {
                        EXPLICIT_QUIT.store(true, Ordering::SeqCst);
                        let state = menu_event_state.clone();
                        let handle = app_handle.clone();
                        tauri::async_runtime::spawn(async move {
                            lock_account(&state, None).await;
                            handle.exit(0);
                        });
                    }
                }
                "menu_show_window" => show_main_window(app_handle),
                "menu_open_data_folder" => {
                    let _ = open_path_in_os(&localvault_dir(), false);
                }
                "menu_report_issue" => {
                    let _ = open_url_in_os("https://github.com/Soflutionltd/localvault/issues/new");
                }
                other if other.starts_with("menu_") => {
                    show_main_window(app_handle);
                    let _ = app_handle.emit("menu-action", other);
                }
                _ => {}
            }
        })
        .setup(move |app| {
            #[cfg(feature = "app-store")]
            macos_autofill_bridge::system::restore_folder_access();
            updater::start_background_checks(app.handle().clone());
            updater::start_idle_install(app.handle().clone());
            otpauth_link::listen(app.handle());
            invitation_file::receive_args(
                &TauriHost::new(app.handle().clone()),
                &std::env::args().collect::<Vec<_>>(),
            );
            // The extension installed from the Chrome Web Store connects without any setup: the
            // installed app keeps the browsers' manifest pointing at its own host.
            if !cfg!(debug_assertions) && !cfg!(feature = "app-store") {
                let host = suggested_binary_path("vault-native-host");
                if Path::new(&host).is_file() {
                    let _ = install_host(Path::new(&host), vault_native_host::CHROME_STORE_EXTENSION_ID);
                }
            }
            let _ = build_and_set_app_menu(app.handle(), &menu_state);
            // Started with the session: only the menu bar icon, the window stays closed.
            setup_tray(
                app,
                tray_state.clone(),
                initial_keep_in_menu_bar || start_hidden,
                &initial_menu_bar_click_action,
            )?;
            macos::disable_relaunch_on_login();
            settings::remove_legacy_login_entry();
            if let Err(err) = sync_launch_at_login(app.handle(), initial_launch_at_login) {
                eprintln!("LocalVault: {err}");
            }
            if start_hidden {
                STARTED_IN_MENU_BAR.store(true, Ordering::SeqCst);
                #[cfg(target_os = "macos")]
                app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            }
            let handler_state = ipc_state.clone();
            let ipc_handle = app.handle().clone();
            let ipc_host: Arc<dyn Host> = Arc::new(TauriHost::new(ipc_handle.clone()));
            *ipc_state
                .host
                .lock()
                .unwrap_or_else(|err| err.into_inner()) = Some(Arc::clone(&ipc_host));
            // Right after an update restart: the accounts open before it open again, and the
            // browser extension waits for them instead of finding LocalVault locked.
            {
                let resume_state = ipc_state.clone();
                let resume_handle = ipc_handle.clone();
                account_link::will_open_others();
                tauri::async_runtime::spawn(async move {
                    if account_link::resume_after_update(&resume_state).await {
                        let _ = resume_handle.emit("vault-changed", ());
                    }
                    account_link::done_opening_others();
                });
            }
            let server = ipc_state.server.clone();
            tauri::async_runtime::spawn(async move {
                let _ = server
                    .serve_async(&socket_path(), move |request| {
                        let state = handler_state.clone();
                        let host = Arc::clone(&ipc_host);
                        async move { handle_ipc_async(state, Some(host), request).await }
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
                    let unlocked = !lock_state
                        .sessions
                        .lock()
                        .unwrap_or_else(|err| err.into_inner())
                        .is_empty();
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
                        lock_account(&lock_state, None).await;
                        let _ = handle.emit("vault-locked", ());
                    }
                }
            });
            Ok(())
        })
        .on_page_load(move |webview, payload| {
            // The window is created hidden and shown once its page has loaded, so it never
            // appears empty. A start with the session keeps it hidden.
            if start_hidden
                || payload.event() != tauri::webview::PageLoadEvent::Finished
                || webview.label() != "main"
                || MAIN_WINDOW_REVEALED.swap(true, Ordering::SeqCst)
            {
                return;
            }
            show_main_window(webview.app_handle());
        })
        .on_window_event(move |window, event| {
            match event {
                WindowEvent::CloseRequested { api, .. } => {
                    cancel_embedded_touch(window.app_handle());
                    let keep = close_state
                        .settings
                        .lock()
                        .unwrap_or_else(|err| err.into_inner())
                        .keep_in_menu_bar
                        || STARTED_IN_MENU_BAR.load(Ordering::SeqCst);
                    if keep {
                        api.prevent_close();
                        hide_to_menu_bar(window.app_handle());
                    }
                }
                WindowEvent::Destroyed => {
                    cancel_embedded_touch(window.app_handle());
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            api,
            updater::check_for_update,
            updater::install_update,
            otpauth_link::take_otpauth_link
        ])
        .build(tauri::generate_context!())
        .expect("fenêtre LocalVault");

    app.run(move |app_handle, event| {
        match event {
            tauri::RunEvent::ExitRequested { api, .. } => {
                if !EXPLICIT_QUIT.load(Ordering::SeqCst) {
                    let keep = run_state
                        .settings
                        .lock()
                        .unwrap_or_else(|err| err.into_inner())
                        .keep_in_menu_bar
                        || STARTED_IN_MENU_BAR.load(Ordering::SeqCst);
                    let main_visible = app_handle
                        .get_webview_window("main")
                        .and_then(|w| w.is_visible().ok())
                        .unwrap_or(false);
                    // Intercept Dock > Quitter / Cmd+Q while the window is open so LocalVault
                    // leaves the Dock completely while staying active in the menu bar.
                    // When no window is visible (already in Accessory mode), allow macOS shutdown/logout.
                    if keep && main_visible {
                        api.prevent_exit();
                        hide_to_menu_bar(app_handle);
                    }
                }
            }
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Opened { urls } => {
                invitation_file::receive_paths(
                    &TauriHost::new(app_handle.clone()),
                    urls.iter().filter_map(|url| url.to_file_path().ok()),
                );
            }
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen {
                has_visible_windows: false,
                ..
            } => {
                show_main_window(app_handle);
            }
            _ => {}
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
        "Quitter complètement LocalVault",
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
                    lock_account(&state, None).await;
                    let _ = handle.emit("vault-locked", ());
                });
            }
            "tray_quit" => {
                EXPLICIT_QUIT.store(true, Ordering::SeqCst);
                let state = state.clone();
                let handle = app_handle.clone();
                tauri::async_runtime::spawn(async move {
                    lock_account(&state, None).await;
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

/// Passed by the login item so the app starts in the menu bar only.
const HIDDEN_START_ARG: &str = "--hidden";

static MAIN_WINDOW_REVEALED: AtomicBool = AtomicBool::new(false);

/// Started with the session: the menu bar icon stays for this run whatever the settings say,
/// since it is the only way back to the app.
static STARTED_IN_MENU_BAR: AtomicBool = AtomicBool::new(false);

fn relaunch_window_state_path() -> PathBuf {
    localvault_dir().join("relaunch-window-state")
}

/// An update restarts the app with its launch arguments; this keeps the window as it is now
/// (open, or only in the menu bar) across that restart instead.
pub(crate) fn remember_window_for_relaunch(app_handle: &AppHandle) {
    let visible = app_handle
        .get_webview_window("main")
        .and_then(|window| window.is_visible().ok())
        .unwrap_or(false);
    let _ = std::fs::write(
        relaunch_window_state_path(),
        if visible { "visible" } else { "hidden" },
    );
}

/// Drops the saved state when the update did not restart the app after all.
pub(crate) fn forget_window_for_relaunch() {
    let _ = std::fs::remove_file(relaunch_window_state_path());
}

/// The window state saved before an update restart, read once.
fn take_relaunch_window_hidden() -> Option<bool> {
    let path = relaunch_window_state_path();
    let state = std::fs::read_to_string(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    parse_relaunch_window_hidden(&state)
}

fn parse_relaunch_window_hidden(state: &str) -> Option<bool> {
    match state.trim() {
        "hidden" => Some(true),
        "visible" => Some(false),
        _ => None,
    }
}

/// At launch: registers the login item where the app now lives, without overriding a login
/// item the person switched off in the system (Windows keeps that apart from the entry).
fn sync_launch_at_login(app_handle: &AppHandle, enabled: bool) -> Result<(), String> {
    if enabled && !login_item_location_is_stable() {
        return Ok(());
    }
    #[cfg(not(feature = "app-store"))]
    {
        use tauri_plugin_autostart::ManagerExt;
        if enabled && cfg!(windows) && app_handle.autolaunch().is_enabled().unwrap_or(false) {
            return Ok(());
        }
    }
    set_launch_at_login(app_handle, enabled)
}

/// A copy run from the disk image or from a translocated folder would register a path that
/// is gone at the next login.
fn login_item_location_is_stable() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let path = exe.to_string_lossy();
    !(cfg!(target_os = "macos")
        && (path.starts_with("/Volumes/") || path.contains("/AppTranslocation/")))
}

/// Registers or removes the login item. Development builds never register themselves.
fn set_launch_at_login(app_handle: &AppHandle, enabled: bool) -> Result<(), String> {
    if cfg!(debug_assertions) {
        return Ok(());
    }
    #[cfg(feature = "app-store")]
    {
        let _ = app_handle;
        macos_autofill_bridge::system::set_login_item(enabled)
            .map_err(|err| format!("ouverture avec la session : {err}"))
    }
    #[cfg(not(feature = "app-store"))]
    {
        use tauri_plugin_autostart::ManagerExt;
        let autolaunch = app_handle.autolaunch();
        let outcome = if enabled {
            autolaunch.enable()
        } else {
            autolaunch.disable()
        };
        outcome.map_err(|err| format!("ouverture avec la session : {err}"))
    }
}

fn cancel_embedded_touch(app_handle: &AppHandle) {
    let host: Arc<dyn Host> = Arc::new(TauriHost::new(app_handle.clone()));
    touch_embedded::cancel(&host);
}

fn hide_to_menu_bar(app_handle: &AppHandle) {
    cancel_embedded_touch(app_handle);
    if let Some(window) = app_handle.get_webview_window("main") {
        let _ = window.hide();
    }
    #[cfg(target_os = "macos")]
    let _ = app_handle.set_activation_policy(tauri::ActivationPolicy::Accessory);
}

fn show_main_window(app_handle: &AppHandle) {
    #[cfg(target_os = "macos")]
    let _ = app_handle.set_activation_policy(tauri::ActivationPolicy::Regular);
    if let Some(window) = app_handle.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

fn build_and_set_app_menu(app: &AppHandle, state: &AppState) -> tauri::Result<()> {
    // 1. LocalVault menu
    let about_item = MenuItem::with_id(app, "menu_about", "À propos de LocalVault", true, None::<&str>)?;
    let updates_item = MenuItem::with_id(
        app,
        "menu_check_updates",
        "Rechercher des mises à jour…",
        true,
        None::<&str>,
    )?;
    let settings_item = MenuItem::with_id(
        app,
        "menu_settings",
        "Paramètres…",
        true,
        Some("CmdOrCtrl+,"),
    )?;
    let lock_item = MenuItem::with_id(
        app,
        "menu_lock",
        "Verrouiller LocalVault",
        true,
        Some("CmdOrCtrl+Shift+L"),
    )?;
    let hide_item = PredefinedMenuItem::hide(app, Some("Masquer LocalVault"))?;
    let hide_others = PredefinedMenuItem::hide_others(app, Some("Masquer les autres"))?;
    let show_all = PredefinedMenuItem::show_all(app, Some("Tout afficher"))?;
    let quit_item = MenuItem::with_id(
        app,
        "menu_quit",
        "Quitter LocalVault",
        true,
        Some("CmdOrCtrl+Q"),
    )?;
    let app_submenu = Submenu::with_items(
        app,
        "LocalVault",
        true,
        &[
            &about_item,
            &updates_item,
            &PredefinedMenuItem::separator(app)?,
            &settings_item,
            &PredefinedMenuItem::separator(app)?,
            &lock_item,
            &PredefinedMenuItem::separator(app)?,
            &hide_item,
            &hide_others,
            &show_all,
            &PredefinedMenuItem::separator(app)?,
            &quit_item,
        ],
    )?;

    // 2. Fichier menu
    let new_item = MenuItem::with_id(app, "menu_new_item", "Nouvel élément…", true, Some("CmdOrCtrl+N"))?;
    let new_login = MenuItem::with_id(app, "menu_new_kind:login", "Identifiant", true, None::<&str>)?;
    let new_note = MenuItem::with_id(app, "menu_new_kind:note", "Note sécurisée", true, None::<&str>)?;
    let new_card = MenuItem::with_id(app, "menu_new_kind:card", "Carte bancaire", true, None::<&str>)?;
    let new_identity = MenuItem::with_id(app, "menu_new_kind:identity", "Identité", true, None::<&str>)?;
    let new_password = MenuItem::with_id(app, "menu_new_kind:password", "Mot de passe", true, None::<&str>)?;
    let new_ssh = MenuItem::with_id(app, "menu_new_kind:ssh_key", "Clé SSH", true, None::<&str>)?;
    let new_api = MenuItem::with_id(app, "menu_new_kind:api_credential", "Identifiant API", true, None::<&str>)?;
    let new_wifi = MenuItem::with_id(app, "menu_new_kind:wifi", "Routeur Wi-Fi", true, None::<&str>)?;
    let new_by_kind = Submenu::with_items(
        app,
        "Nouvel élément par catégorie",
        true,
        &[
            &new_login,
            &new_note,
            &new_card,
            &new_identity,
            &new_password,
            &new_ssh,
            &new_api,
            &new_wifi,
        ],
    )?;
    let new_vault = MenuItem::with_id(
        app,
        "menu_new_vault",
        "Nouveau coffre…",
        true,
        Some("CmdOrCtrl+Shift+N"),
    )?;
    let import_item = MenuItem::with_id(
        app,
        "menu_import",
        "Importer des mots de passe…",
        true,
        Some("CmdOrCtrl+Shift+I"),
    )?;
    let export_item = MenuItem::with_id(
        app,
        "menu_export",
        "Exporter les données…",
        true,
        Some("CmdOrCtrl+Shift+E"),
    )?;
    let open_data = MenuItem::with_id(
        app,
        "menu_open_data_folder",
        "Ouvrir le dossier de données",
        true,
        None::<&str>,
    )?;
    let close_win = PredefinedMenuItem::close_window(app, Some("Fermer la fenêtre"))?;
    let file_submenu = Submenu::with_items(
        app,
        "Fichier",
        true,
        &[
            &new_item,
            &new_by_kind,
            &new_vault,
            &PredefinedMenuItem::separator(app)?,
            &import_item,
            &export_item,
            &PredefinedMenuItem::separator(app)?,
            &open_data,
            &close_win,
        ],
    )?;

    // 3. Modifier menu
    let copy_password = MenuItem::with_id(
        app,
        "menu_copy_password",
        "Copier le mot de passe",
        true,
        Some("CmdOrCtrl+Shift+C"),
    )?;
    let copy_totp = MenuItem::with_id(
        app,
        "menu_copy_totp",
        "Copier le code 2FA",
        true,
        Some("CmdOrCtrl+Shift+O"),
    )?;
    let copy_username = MenuItem::with_id(
        app,
        "menu_copy_username",
        "Copier l'identifiant",
        true,
        Some("CmdOrCtrl+Shift+U"),
    )?;
    let focus_search = MenuItem::with_id(app, "menu_focus_search", "Rechercher", true, Some("CmdOrCtrl+F"))?;
    let generator_item = MenuItem::with_id(
        app,
        "menu_generator",
        "Générateur de mot de passe",
        true,
        Some("CmdOrCtrl+G"),
    )?;
    let edit_submenu = Submenu::with_items(
        app,
        "Modifier",
        true,
        &[
            &PredefinedMenuItem::undo(app, Some("Annuler"))?,
            &PredefinedMenuItem::redo(app, Some("Rétablir"))?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::cut(app, Some("Couper"))?,
            &PredefinedMenuItem::copy(app, Some("Copier"))?,
            &PredefinedMenuItem::paste(app, Some("Coller"))?,
            &PredefinedMenuItem::select_all(app, Some("Tout sélectionner"))?,
            &PredefinedMenuItem::separator(app)?,
            &copy_password,
            &copy_totp,
            &copy_username,
            &PredefinedMenuItem::separator(app)?,
            &focus_search,
            &generator_item,
        ],
    )?;

    // 4. Élément menu
    let edit_item = MenuItem::with_id(app, "menu_edit_item", "Modifier l'élément", true, Some("CmdOrCtrl+E"))?;
    let fav_item = MenuItem::with_id(
        app,
        "menu_toggle_favorite",
        "Ajouter / retirer des favoris",
        true,
        Some("CmdOrCtrl+D"),
    )?;
    let dup_item = MenuItem::with_id(app, "menu_duplicate_item", "Dupliquer l'élément", true, None::<&str>)?;
    let arch_item = MenuItem::with_id(app, "menu_toggle_archive", "Archiver / désarchiver", true, None::<&str>)?;
    let del_item = MenuItem::with_id(app, "menu_delete_item", "Placer dans la corbeille", true, None::<&str>)?;
    let item_submenu = Submenu::with_items(
        app,
        "Élément",
        true,
        &[
            &edit_item,
            &fav_item,
            &dup_item,
            &PredefinedMenuItem::separator(app)?,
            &arch_item,
            &del_item,
        ],
    )?;

    // 5. Afficher menu
    let toggle_sidebar = MenuItem::with_id(
        app,
        "menu_toggle_sidebar",
        "Afficher / masquer la barre latérale",
        true,
        Some("CmdOrCtrl+Alt+S"),
    )?;
    let toggle_secrets = MenuItem::with_id(
        app,
        "menu_toggle_reveal_secrets",
        "Afficher / masquer tous les secrets",
        true,
        Some("CmdOrCtrl+Alt+R"),
    )?;
    let zoom_in = MenuItem::with_id(app, "menu_zoom_in", "Agrandir l'interface", true, Some("CmdOrCtrl+="))?;
    let zoom_out = MenuItem::with_id(app, "menu_zoom_out", "Réduire l'interface", true, Some("CmdOrCtrl+-"))?;
    let zoom_reset = MenuItem::with_id(app, "menu_zoom_reset", "Taille réelle", true, Some("CmdOrCtrl+0"))?;
    let view_submenu = Submenu::with_items(
        app,
        "Afficher",
        true,
        &[
            &toggle_sidebar,
            &toggle_secrets,
            &PredefinedMenuItem::separator(app)?,
            &zoom_in,
            &zoom_out,
            &zoom_reset,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::fullscreen(app, Some("Mode plein écran"))?,
        ],
    )?;

    // 6. Comptes menu (dynamic from settings.accounts + sessions)
    let accounts_snapshot: Vec<(String, String, bool)> = {
        let settings = state.settings.lock().unwrap_or_else(|err| err.into_inner());
        let sessions = state.sessions.lock().unwrap_or_else(|err| err.into_inner());
        settings
            .accounts
            .iter()
            .map(|acc| (acc.id.clone(), acc.name.clone(), sessions.contains_key(&acc.id)))
            .collect()
    };
    let accounts_submenu = Submenu::new(app, "Comptes", true)?;
    for (acc_id, acc_name, unlocked) in accounts_snapshot {
        let label = if unlocked {
            acc_name
        } else {
            format!("{acc_name} (verrouillé)")
        };
        let entry = MenuItem::with_id(app, format!("menu_account:{acc_id}"), label, true, None::<&str>)?;
        accounts_submenu.append(&entry)?;
    }
    accounts_submenu.append(&PredefinedMenuItem::separator(app)?)?;
    let add_account_item = MenuItem::with_id(app, "menu_add_account", "Ajouter un compte…", true, None::<&str>)?;
    let manage_accounts_item =
        MenuItem::with_id(app, "menu_manage_accounts", "Gérer les comptes…", true, None::<&str>)?;
    accounts_submenu.append(&add_account_item)?;
    accounts_submenu.append(&manage_accounts_item)?;

    // 7. Fenêtre menu
    let show_win = MenuItem::with_id(app, "menu_show_window", "Afficher LocalVault", true, None::<&str>)?;
    let window_submenu = Submenu::with_items(
        app,
        "Fenêtre",
        true,
        &[
            &PredefinedMenuItem::minimize(app, Some("Réduire"))?,
            &PredefinedMenuItem::maximize(app, Some("Zoom"))?,
            &PredefinedMenuItem::separator(app)?,
            &show_win,
        ],
    )?;

    // 8. Aide menu
    let shortcuts_item = MenuItem::with_id(
        app,
        "menu_shortcuts",
        "Raccourcis clavier",
        true,
        Some("CmdOrCtrl+/"),
    )?;
    let issue_item = MenuItem::with_id(
        app,
        "menu_report_issue",
        "Signaler un problème sur GitHub",
        true,
        None::<&str>,
    )?;
    let data_folder_help = MenuItem::with_id(
        app,
        "menu_open_data_folder",
        "Ouvrir le dossier ~/.localvault",
        true,
        None::<&str>,
    )?;
    let help_submenu = Submenu::with_items(
        app,
        "Aide",
        true,
        &[&shortcuts_item, &issue_item, &data_folder_help],
    )?;

    let menu = Menu::with_items(
        app,
        &[
            &app_submenu,
            &file_submenu,
            &edit_submenu,
            &item_submenu,
            &view_submenu,
            &accounts_submenu,
            &window_submenu,
            &help_submenu,
        ],
    )?;
    app.set_menu(menu)?;
    Ok(())
}

#[tauri::command]
async fn api(
    app_handle: AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    command: Command,
) -> Result<Value, String> {
    let host: Arc<dyn Host> = Arc::new(TauriHost::new(app_handle));
    dispatch(state.inner(), &host, command).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relaunch_window_state_reads_only_known_values() {
        assert_eq!(parse_relaunch_window_hidden("hidden\n"), Some(true));
        assert_eq!(parse_relaunch_window_hidden("visible"), Some(false));
        assert_eq!(parse_relaunch_window_hidden(""), None);
        assert_eq!(parse_relaunch_window_hidden("open"), None);
    }
}
