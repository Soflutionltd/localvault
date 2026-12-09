use serde::Serialize;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Url};
use tauri_plugin_updater::{Updater, UpdaterExt};

use crate::settings;

/// First native background check slightly after JS boot check (3.5s) to avoid duplicate fetch.
const BACKGROUND_CHECK_INITIAL_DELAY: Duration = Duration::from_secs(6);
/// Native background poll interval: survives WKWebView timer throttling while unfocused.
const BACKGROUND_CHECK_INTERVAL: Duration = Duration::from_secs(60);

/// Must stay in sync with `plugins.updater.endpoints` in `tauri.conf.json`.
const UPDATE_MANIFEST_URL: &str =
    "https://github.com/Soflutionltd/localvault/releases/latest/download/latest.json";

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

#[derive(Serialize, Clone)]
pub struct UpdateInfo {
    pub version: String,
    pub current_version: String,
    pub notes: Option<String>,
}

#[derive(Serialize, Clone)]
struct UpdateProgress {
    downloaded: u64,
    total: Option<u64>,
}

async fn probe_update(app: &AppHandle) -> Option<UpdateInfo> {
    let updater = fresh_updater(app).ok()?;
    match updater.check().await {
        Ok(Some(update)) => Some(UpdateInfo {
            version: update.version.clone(),
            current_version: update.current_version.clone(),
            notes: update.body.clone(),
        }),
        Ok(None) | Err(_) => None,
    }
}

/// Checks GitHub Releases for a newer signed version.
/// Never fails boot when offline: network errors return `Ok(None)`.
#[tauri::command]
pub async fn check_for_update(app: AppHandle) -> Result<Option<UpdateInfo>, String> {
    Ok(probe_update(&app).await)
}

/// Native background poll that survives WKWebView timer throttling.
/// Emits `localvault-update-available` whenever a newer signed release exists.
pub fn start_background_checks(app: AppHandle) {
    std::thread::Builder::new()
        .name("localvault-updater".into())
        .spawn(move || {
            std::thread::sleep(BACKGROUND_CHECK_INITIAL_DELAY);
            loop {
                let handle = app.clone();
                if let Some(info) = tauri::async_runtime::block_on(probe_update(&handle)) {
                    let _ = handle.emit("localvault-update-available", &info);
                }
                std::thread::sleep(BACKGROUND_CHECK_INTERVAL);
            }
        })
        .ok();
}

/// Creates a local encrypted backup snapshot of all vault databases and settings,
/// downloads and verifies the signed update bundle, installs it, and restarts the app.
#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    let updater = fresh_updater(&app)?;

    let Some(update) = updater.check().await.map_err(|e| e.to_string())? else {
        return Err("Aucune mise à jour disponible".to_string());
    };

    // Always snapshot encrypted vault data + settings before replacing the app bundle.
    settings::snapshot_vault_data(env!("CARGO_PKG_VERSION"))
        .map_err(|err| format!("Échec de la sauvegarde locale avant mise à jour : {err}"))?;

    let progress_app = app.clone();
    let mut downloaded: u64 = 0;

    update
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
        .await
        .map_err(|e| e.to_string())?;

    app.restart();
}
