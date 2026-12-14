//! The Tauri window shell, as the backend sees it.

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::Ordering;

use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_dialog::{DialogExt, FileDialogBuilder};

use crate::engine::AppState;
use crate::engine::host::{FileDialog, Host, HostFuture, MainThreadTask, PathChosen};

pub(crate) struct TauriHost(AppHandle);

impl TauriHost {
    pub(crate) fn new(app_handle: AppHandle) -> Self {
        Self(app_handle)
    }

    fn file_dialog(&self, dialog: FileDialog) -> FileDialogBuilder<tauri::Wry> {
        let mut builder = self.0.dialog().file().set_title(dialog.title);
        if dialog.can_create_directories {
            builder = builder.set_can_create_directories(true);
        }
        if let Some(name) = dialog.file_name {
            builder = builder.set_file_name(name);
        }
        if let Some((label, extensions)) = dialog.filter {
            let extensions: Vec<&str> = extensions.iter().map(String::as_str).collect();
            builder = builder.add_filter(label, &extensions);
        }
        if let Some(directory) = dialog.directory {
            builder = builder.set_directory(directory);
        }
        builder
    }
}

impl Host for TauriHost {
    fn emit(&self, event: &str, payload: Value) {
        let _ = self.0.emit(event, payload);
    }

    fn spawn(&self, future: HostFuture) {
        tauri::async_runtime::spawn(future);
    }

    fn run_on_main_thread(&self, task: MainThreadTask) -> Result<(), String> {
        self.0
            .run_on_main_thread(task)
            .map_err(|err| err.to_string())
    }

    fn main_window_ns_ptr(&self) -> Option<*mut c_void> {
        #[cfg(target_os = "macos")]
        {
            self.0
                .get_webview_window("main")
                .and_then(|window| window.ns_window().ok())
        }
        #[cfg(not(target_os = "macos"))]
        {
            None
        }
    }

    fn show_main_window(&self) {
        crate::show_main_window(&self.0);
    }

    fn focus_main_window(&self) {
        if let Some(win) = self.0.get_webview_window("main") {
            let _ = win.show();
            let _ = win.set_focus();
        }
    }

    fn refresh_app_menu(&self, state: &AppState) {
        let _ = crate::build_and_set_app_menu(&self.0, state);
    }

    fn apply_menu_bar_settings(&self, keep_in_menu_bar: bool, menu_on_left_click: bool) {
        if let Some(tray) = self.0.tray_by_id(crate::TRAY_ID) {
            let _ = tray.set_visible(
                keep_in_menu_bar || crate::STARTED_IN_MENU_BAR.load(Ordering::SeqCst),
            );
            let _ = tray.set_show_menu_on_left_click(menu_on_left_click);
        }
        #[cfg(target_os = "macos")]
        if !keep_in_menu_bar {
            let _ = self.0.set_activation_policy(tauri::ActivationPolicy::Regular);
        }
    }

    fn set_launch_at_login(&self, enabled: bool) -> Result<(), String> {
        crate::set_launch_at_login(&self.0, enabled)
    }

    fn downloads_dir(&self) -> Option<PathBuf> {
        self.0.path().download_dir().ok()
    }

    fn pick_file(&self, dialog: FileDialog, chosen: PathChosen) {
        self.file_dialog(dialog)
            .pick_file(move |picked| chosen(picked.and_then(|file| file.into_path().ok())));
    }

    fn save_file(&self, dialog: FileDialog, chosen: PathChosen) {
        self.file_dialog(dialog)
            .save_file(move |picked| chosen(picked.and_then(|file| file.into_path().ok())));
    }

    fn pick_folder(&self, dialog: FileDialog, chosen: PathChosen) {
        self.file_dialog(dialog)
            .pick_folder(move |picked| chosen(picked.and_then(|folder| folder.into_path().ok())));
    }
}
