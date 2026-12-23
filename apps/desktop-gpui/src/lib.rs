//! Pilot of the LocalVault desktop interface in Rust with GPUI. The screens live here so the
//! window (`main.rs`) and the off-screen pictures (`examples/snapshot.rs`) draw the same code.

mod avatar;
pub mod accounts;
pub mod accounts_page;
pub mod app_menu;
pub mod center;
pub mod demo;
pub mod devices_page;
pub mod editor;
mod expiry;
pub mod engine;
pub mod import_page;
pub mod look;
pub mod login;
pub mod language;
pub mod main_screen;
pub mod otpauth_link;
mod site_icons;
pub mod templates;
pub mod ui;
pub mod updater;
pub mod settings_page;
pub mod share_data;
pub mod share_ui;
pub mod sharing_page;
pub mod vault;
pub mod vault_dialogs;
/// The backend's own modules: one identity for this computer, one `settings.json`, one rule for
/// when Touch ID may open an account, one check of passwords against known leaks.
pub use vault_desktop_engine::{device, settings, unlock_policy, watchtower};

/// Keep the updater on the public version; show the package number in About and --version.
pub fn display_version() -> String {
    let release = env!("CARGO_PKG_VERSION");
    match option_env!("LOCALVAULT_BUILD_NUMBER") {
        Some(build) => format!("{release} ({build})"),
        None => release.into(),
    }
}
