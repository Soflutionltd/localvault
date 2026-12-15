//! Only device unlock belongs to this desktop. Accounts and vaults stay shared.
//! The shipped app rewrites settings.json, dropping any fields it does not know.
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::{Settings, save_to_path, settings_path};

#[derive(Serialize, Deserialize)]
struct Unlock {
    unlock_with_touch_id: bool,
    unlock_with_mac_password: bool,
    unlock_with_device: String,
    require_master_password_days: u32,
    last_master_unlock_epoch: u64,
}

impl From<&Settings> for Unlock {
    fn from(settings: &Settings) -> Self {
        Self {
            unlock_with_touch_id: settings.unlock_with_touch_id,
            unlock_with_mac_password: settings.unlock_with_mac_password,
            unlock_with_device: settings.unlock_with_device.clone(),
            require_master_password_days: settings.require_master_password_days,
            last_master_unlock_epoch: settings.last_master_unlock_epoch,
        }
    }
}

impl Unlock {
    fn apply(self, mut settings: Settings) -> Settings {
        settings.unlock_with_touch_id = self.unlock_with_touch_id;
        settings.unlock_with_mac_password = self.unlock_with_mac_password;
        settings.unlock_with_device = self.unlock_with_device;
        settings.require_master_password_days = self.require_master_password_days;
        settings.last_master_unlock_epoch = self.last_master_unlock_epoch;
        settings
    }
}

fn path() -> PathBuf {
    settings_path().with_file_name("gpui-unlock.json")
}

pub(super) fn load(mut shared: Settings) -> Settings {
    match fs::read(path()) {
        Ok(bytes) => {
            if let Ok(unlock) = serde_json::from_slice::<Unlock>(&bytes)
                && matches!(unlock.unlock_with_device.as_str(), "always" | "after_master" | "never")
                && matches!(unlock.require_master_password_days, 0 | 1 | 7 | 14 | 30)
            {
                return unlock.apply(shared);
            }
        }
        Err(err) if err.kind() == ErrorKind::NotFound
            && matches!(super::super::touch::gpui_marker_dir().try_exists(), Ok(false)) => {
            // Start with the existing security policy, never with another app's proof.
            shared.last_master_unlock_epoch = 0;
            return shared;
        }
        Err(_) => {}
    }
    // A damaged policy must not silently relax the conditions for device unlock.
    shared.unlock_with_device = "never".into();
    shared.unlock_with_touch_id = false;
    shared.unlock_with_mac_password = false;
    shared.last_master_unlock_epoch = 0;
    shared
}

pub(super) fn save(settings: &Settings) -> Result<(), String> {
    save_to_path(&Unlock::from(settings), &path())
}

pub(super) fn save_all(settings: &Settings) -> Result<(), String> {
    // Read the latest shipped policy at write time, even if the UI holds an older snapshot.
    let path = settings_path();
    let shipped = match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice::<Settings>(&bytes).map_err(|err| err.to_string())?,
        Err(err) if err.kind() == ErrorKind::NotFound => Settings::load_shared(),
        Err(err) => return Err(err.to_string()),
    };
    let shared = Unlock::from(&shipped).apply(settings.clone());
    save(settings)?;
    save_to_path(&shared, &path)
}
