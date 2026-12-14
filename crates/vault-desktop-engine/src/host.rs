//! What the backend asks of the window shell around it.
//!
//! The backend opens vaults, answers commands and serves the browser extension; it never draws
//! a window. Everything it needs from the application that does (events for the interface, file
//! panels, the menu bar icon, the main window) goes through [`Host`], so the same backend runs
//! under any shell.

use std::ffi::c_void;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use serde_json::Value;

use crate::AppState;

/// A file or folder panel to show.
pub struct FileDialog {
    pub title: String,
    /// The name proposed in a save panel.
    pub file_name: Option<String>,
    /// The kind of file offered: its label and its extensions, without the dot.
    pub filter: Option<(String, Vec<String>)>,
    /// The folder the panel opens in.
    pub directory: Option<PathBuf>,
    pub can_create_directories: bool,
}

impl FileDialog {
    pub fn titled(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            file_name: None,
            filter: None,
            directory: None,
            can_create_directories: false,
        }
    }

    pub fn file_name(mut self, name: impl Into<String>) -> Self {
        self.file_name = Some(name.into());
        self
    }

    pub fn filter(mut self, label: impl Into<String>, extensions: &[&str]) -> Self {
        self.filter = Some((
            label.into(),
            extensions.iter().map(|ext| (*ext).to_string()).collect(),
        ));
        self
    }

    pub fn directory(mut self, directory: impl AsRef<Path>) -> Self {
        self.directory = Some(directory.as_ref().to_path_buf());
        self
    }

    pub fn can_create_directories(mut self) -> Self {
        self.can_create_directories = true;
        self
    }
}

/// Called once with the path the person chose, or `None` when they closed the panel.
pub type PathChosen = Box<dyn FnOnce(Option<PathBuf>) + Send + 'static>;
/// Work to run on the thread that owns the windows.
pub type MainThreadTask = Box<dyn FnOnce() + Send + 'static>;
/// Work to run on the shell's async runtime.
pub type HostFuture = Pin<Box<dyn Future<Output = ()> + Send + 'static>>;

/// The window shell, as the backend sees it.
pub trait Host: Send + Sync + 'static {
    /// Tells the interface something happened. `payload` is what the interface receives.
    fn emit(&self, event: &str, payload: Value);

    /// Runs `future` on the shell's async runtime, from any thread (also outside the runtime).
    fn spawn(&self, future: HostFuture);

    /// Queues `task` on the thread that owns the windows, without waiting for it.
    fn run_on_main_thread(&self, task: MainThreadTask) -> Result<(), String>;

    /// The main window's `NSWindow`, to embed the Touch ID view in it (macOS; `None` elsewhere
    /// or when there is no window). Only meaningful on the main thread.
    fn main_window_ns_ptr(&self) -> Option<*mut c_void>;

    /// Brings the application and its main window in front, out of the menu bar if needed.
    fn show_main_window(&self);

    /// Shows the main window again and gives it the keyboard, after another tool took the screen.
    fn focus_main_window(&self);

    /// Rebuilds the application menu: the accounts and vaults it lists changed.
    fn refresh_app_menu(&self, state: &AppState);

    /// Applies the menu bar settings just saved: whether the icon stays, and what a click does.
    fn apply_menu_bar_settings(&self, keep_in_menu_bar: bool, menu_on_left_click: bool);

    /// Registers or removes the login item.
    fn set_launch_at_login(&self, enabled: bool) -> Result<(), String>;

    /// The person's downloads folder, when the system knows it.
    fn downloads_dir(&self) -> Option<PathBuf>;

    /// Shows a panel to choose one file. Returns at once; `chosen` is called later.
    fn pick_file(&self, dialog: FileDialog, chosen: PathChosen);

    /// Shows a panel to choose where to save a file. Returns at once; `chosen` is called later.
    fn save_file(&self, dialog: FileDialog, chosen: PathChosen);

    /// Shows a panel to choose a folder. Returns at once; `chosen` is called later.
    fn pick_folder(&self, dialog: FileDialog, chosen: PathChosen);
}
