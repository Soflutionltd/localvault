use serde::Serialize;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Url};
use tauri_plugin_updater::{Update, Updater, UpdaterExt};

use crate::settings;

/// First native background check slightly after boot to avoid competing with UI startup.
const BACKGROUND_CHECK_INITIAL_DELAY: Duration = Duration::from_secs(6);
/// Native background poll interval: survives WebView timer throttling while unfocused.
const BACKGROUND_CHECK_INTERVAL: Duration = Duration::from_secs(120);

/// Must stay in sync with `plugins.updater.endpoints` in `tauri.conf.json`.
const UPDATE_MANIFEST_URL: &str =
    "https://github.com/Soflutionltd/localvault/releases/latest/download/latest.json";

#[derive(Serialize, Clone)]
pub struct UpdateInfo {
    pub version: String,
    pub current_version: String,
    pub notes: Option<String>,
    pub ready: bool,
}

#[derive(Serialize, Clone)]
struct UpdateProgress {
    downloaded: u64,
    total: Option<u64>,
}

struct StagedUpdate {
    info: UpdateInfo,
    update: Update,
    bytes: Vec<u8>,
}

static STAGED_UPDATE: OnceLock<tokio::sync::Mutex<Option<StagedUpdate>>> = OnceLock::new();
static PROBE_LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();

fn staged_store() -> &'static tokio::sync::Mutex<Option<StagedUpdate>> {
    STAGED_UPDATE.get_or_init(|| tokio::sync::Mutex::new(None))
}

fn probe_lock() -> &'static tokio::sync::Mutex<()> {
    PROBE_LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

/// Builds an updater configured to bypass GitHub Releases CDN caching.
fn fresh_updater(app: &AppHandle) -> Result<Updater, String> {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let url = Url::parse(&format!("{UPDATE_MANIFEST_URL}?ts={ts}")).map_err(|e| e.to_string())?;
    app.updater_builder()
        .endpoints(vec![url])
        .map_err(|e| e.to_string())?
        .header("Cache-Control", "no-cache")
        .map_err(|e| e.to_string())?
        .header("Pragma", "no-cache")
        .map_err(|e| e.to_string())?
        .build()
        .map_err(|e| e.to_string())
}

async fn probe_update(app: &AppHandle, allow_prefetch: bool) -> Option<UpdateInfo> {
    let _probe_guard = probe_lock().lock().await;
    let updater = fresh_updater(app).ok()?;
    let update = match updater.check().await {
        Ok(Some(update)) => update,
        Ok(None) => {
            *staged_store().lock().await = None;
            return None;
        }
        Err(_) => return None,
    };

    let version = update.version.clone();
    let current_version = update.current_version.clone();
    let notes = update.body.clone();

    {
        let guard = staged_store().lock().await;
        if let Some(staged) = guard.as_ref()
            && staged.info.version == version
        {
            return Some(staged.info.clone());
        }
    }

    let pending_info = UpdateInfo {
        version: version.clone(),
        current_version: current_version.clone(),
        notes: notes.clone(),
        ready: false,
    };

    if !allow_prefetch {
        return Some(pending_info);
    }

    // Notify UI immediately so the subtle cloud indicator lights up while downloading silently.
    let _ = app.emit("localvault-update-available", &pending_info);

    let progress_app = app.clone();
    let mut downloaded: u64 = 0;
    match update
        .download(
            move |chunk_len, content_len| {
                downloaded += chunk_len as u64;
                let _ = progress_app.emit(
                    "localvault-update-progress",
                    UpdateProgress {
                        downloaded,
                        total: content_len,
                    },
                );
            },
            || {},
        )
        .await
    {
        Ok(bytes) => {
            let ready_info = UpdateInfo {
                version,
                current_version,
                notes,
                ready: true,
            };
            *staged_store().lock().await = Some(StagedUpdate {
                info: ready_info.clone(),
                update,
                bytes,
            });
            Some(ready_info)
        }
        Err(_) => Some(pending_info),
    }
}

/// Checks GitHub Releases for a newer signed version.
/// Never fails boot when offline: network errors return `Ok(None)`.
#[tauri::command]
pub async fn check_for_update(app: AppHandle) -> Result<Option<UpdateInfo>, String> {
    if cfg!(feature = "app-store") {
        return Ok(None);
    }
    let auto_prefetch = settings::Settings::load().auto_update;
    let info = probe_update(&app, auto_prefetch).await;
    if let Some(ref info) = info {
        let _ = app.emit("localvault-update-available", info);
    }
    Ok(info)
}

/// Native background poll that survives WebView timer throttling.
/// Silently downloads verified updates when `auto_update` is enabled and emits
/// `localvault-update-available` with `ready: true` once ready to install.
pub fn start_background_checks(app: AppHandle) {
    if cfg!(feature = "app-store") {
        return;
    }
    std::thread::Builder::new()
        .name("localvault-updater".into())
        .spawn(move || {
            std::thread::sleep(BACKGROUND_CHECK_INITIAL_DELAY);
            loop {
                let handle = app.clone();
                let auto_prefetch = settings::Settings::load().auto_update;
                if let Some(info) =
                    tauri::async_runtime::block_on(probe_update(&handle, auto_prefetch))
                {
                    let _ = handle.emit("localvault-update-available", &info);
                }
                std::thread::sleep(BACKGROUND_CHECK_INTERVAL);
            }
        })
        .ok();
}

/// The accounts open now open again in the new version, so the browser extension keeps working.
fn hand_over_open_accounts(app: &AppHandle) {
    use tauri::Manager;
    if let Some(state) = app.try_state::<std::sync::Arc<crate::AppState>>() {
        crate::account_link::hand_over_for_update(&state);
    }
}

/// When LocalVault was last used, by its window or the browser extension (seconds since epoch).
static LAST_USE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Someone used LocalVault just now: an update waits before restarting it.
pub(crate) fn note_use() {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    LAST_USE.store(now, std::sync::atomic::Ordering::Relaxed);
}

/// How long LocalVault must go unused before a downloaded update installs on its own.
const IDLE_INSTALL_AFTER: Duration = Duration::from_secs(5 * 60);
const IDLE_INSTALL_CHECK_EVERY: Duration = Duration::from_secs(30);

/// With automatic updates on, installs a downloaded update once LocalVault has gone unused for
/// a few minutes, by its window and by the browser extension, while its window is closed: the
/// app restarts with its accounts still open. An open window installs it itself after a pause
/// (it knows when something is being typed or edited).
pub fn start_idle_install(app: AppHandle) {
    if cfg!(feature = "app-store") {
        return;
    }
    std::thread::Builder::new()
        .name("localvault-idle-update".into())
        .spawn(move || {
            loop {
                std::thread::sleep(IDLE_INSTALL_CHECK_EVERY);
                if !settings::Settings::load().auto_update || !idle_enough(&app) {
                    continue;
                }
                let ready = tauri::async_runtime::block_on(async {
                    staged_store().lock().await.as_ref().is_some_and(|staged| staged.info.ready)
                });
                if !ready {
                    continue;
                }
                let handle = app.clone();
                // Restarts the app when it succeeds; a failure is retried at the next check.
                let _ = tauri::async_runtime::block_on(install_update(handle));
            }
        })
        .ok();
}

fn idle_enough(app: &AppHandle) -> bool {
    use tauri::Manager;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let last = LAST_USE.load(std::sync::atomic::Ordering::Relaxed);
    let unused = now.saturating_sub(last) >= IDLE_INSTALL_AFTER.as_secs();
    let window_open = app.get_webview_window("main").is_some_and(|window| {
        window.is_visible().unwrap_or(true) && !window.is_minimized().unwrap_or(false)
    });
    unused && !window_open
}

/// Creates a local encrypted backup snapshot of all vault databases and settings,
/// installs the pre-downloaded signed bundle (or downloads it on demand), and restarts the app.
#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    if cfg!(feature = "app-store") {
        return Err("Les mises à jour passent par le Mac App Store.".into());
    }
    // Always snapshot encrypted vault data + settings before replacing the app bundle.
    settings::snapshot_vault_data(env!("CARGO_PKG_VERSION"))
        .map_err(|err| format!("Échec de la sauvegarde locale avant mise à jour : {err}"))?;

    let staged = staged_store().lock().await.take();
    if let Some(staged) = staged {
        let total = staged.bytes.len() as u64;
        let _ = app.emit(
            "localvault-update-progress",
            UpdateProgress {
                downloaded: total,
                total: Some(total),
            },
        );
        // Saved first: on Windows the installer takes over and exits inside install().
        crate::remember_window_for_relaunch(&app);
        hand_over_open_accounts(&app);
        if let Err(err) = staged.update.install(&staged.bytes) {
            crate::forget_window_for_relaunch();
            crate::account_link::drop_hand_over();
            return Err(err.to_string());
        }
        crate::allow_explicit_exit();
        app.restart();
    }

    let updater = fresh_updater(&app)?;
    let Some(update) = updater.check().await.map_err(|e| e.to_string())? else {
        return Err("Aucune mise à jour disponible".to_string());
    };

    let progress_app = app.clone();
    let mut downloaded: u64 = 0;

    crate::remember_window_for_relaunch(&app);
    hand_over_open_accounts(&app);
    let installed = update
        .download_and_install(
            move |chunk_len, content_len| {
                downloaded += chunk_len as u64;
                let _ = progress_app.emit(
                    "localvault-update-progress",
                    UpdateProgress {
                        downloaded,
                        total: content_len,
                    },
                );
            },
            || {},
        )
        .await;
    if let Err(err) = installed {
        crate::forget_window_for_relaunch();
        crate::account_link::drop_hand_over();
        return Err(err.to_string());
    }

    crate::allow_explicit_exit();
    app.restart();
}
