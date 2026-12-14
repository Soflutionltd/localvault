//! Pilot of the LocalVault desktop interface in Rust with GPUI. The screens live here so the
//! window (`main.rs`) and the off-screen pictures (`examples/snapshot.rs`) draw the same code.

pub mod accounts;
pub mod demo;
/// The same file as the shipped app: one identity for this computer, whichever window opens a vault.
#[path = "../../../crates/vault-desktop-engine/src/device.rs"]
pub mod device;
pub mod editor;
pub mod main_screen;
pub mod ui;
/// The same file as the shipped app: both read and write one `settings.json`.
#[path = "../../../crates/vault-desktop-engine/src/settings.rs"]
pub mod settings;
/// The same file as the shipped app: one rule for when Touch ID may open an account.
#[path = "../../../crates/vault-desktop-engine/src/unlock_policy.rs"]
pub mod unlock_policy;
pub mod vault;
/// The same file as the shipped app: the check of passwords against known leaks.
#[path = "../../../crates/vault-desktop-engine/src/watchtower.rs"]
pub mod watchtower;
