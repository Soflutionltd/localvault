//! Pilot of the LocalVault desktop interface in Rust with GPUI. The screens live here so the
//! window (`main.rs`) and the off-screen pictures (`examples/snapshot.rs`) draw the same code.

pub mod accounts;
pub mod accounts_page;
pub mod demo;
pub mod devices_page;
pub mod editor;
pub mod engine;
pub mod main_screen;
pub mod ui;
pub mod settings_page;
pub mod vault;
/// The backend's own modules: one identity for this computer, one `settings.json`, one rule for
/// when Touch ID may open an account, one check of passwords against known leaks.
pub use vault_desktop_engine::{device, settings, unlock_policy, watchtower};
