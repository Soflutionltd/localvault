//! Exercise the real settings and marker paths, with no credential API calls.
use localvault_gpui::accounts::{Account, touch_policy};
use localvault_gpui::settings::{PRIMARY_ACCOUNT_ID, Settings, settings_path};
use serde_json::{Value, json};
use std::fs;
use vault_desktop_engine::touch;

#[test]
fn the_two_desktops_keep_separate_unlock_policies_and_markers() {
    let home = std::env::temp_dir().join(format!("localvault-gpui-unlock-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&home).unwrap();
    // This integration test runs alone, before any worker threads start.
    unsafe { std::env::set_var("HOME", &home) };
    let folder = home.join(".localvault");
    fs::create_dir(&folder).unwrap();
    assert_eq!(settings_path(), folder.join("settings.json"));
    assert_eq!(touch::SERVICE, "com.localvault.desktop.gpui");
    let primary = Account { id: PRIMARY_ACCOUNT_ID.into(), name: "Camille Martin".into(), db_path: folder.join("vault.db") };
    let other = "acc-2";
    let shipped = json!({
        "unlock_with_touch_id": false, "unlock_with_device": "never",
        "unlock_with_mac_password": false, "require_master_password_days": 7,
        "last_master_unlock_epoch": 123,
        "ui_zoom": 100
    });
    fs::write(settings_path(), shipped.to_string()).unwrap();
    for file in ["touchid.enabled", "touchid.acc-2.enabled"] {
        fs::write(folder.join(file), b"1").unwrap();
    }
    assert!(!touch::is_enabled_for(&primary.id));
    assert!(!touch::is_enabled_for(other));
    let mut settings = Settings::load();
    assert_eq!(settings.last_master_unlock_epoch, 0);
    settings.unlock_with_touch_id = true;
    settings.unlock_with_device = "always".into();
    settings.unlock_with_mac_password = true;
    settings.require_master_password_days = 0;
    settings.last_master_unlock_epoch = 456;
    settings.save_unlock().unwrap();
    let on_disk = || serde_json::from_slice::<Value>(&fs::read(settings_path()).unwrap()).unwrap();
    assert_eq!(on_disk(), shipped);
    assert!(!touch_policy(&primary, true).allowed);
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        let markers = folder.join("gpui-touch");
        fs::create_dir_all(&markers).unwrap();
        fs::write(markers.join("primary.enabled"), b"1").unwrap();
        assert!(touch_policy(&primary, true).allow_biometrics);
        assert!(touch::is_enabled_for(""));
        assert!(!touch::is_enabled_for(other));
        fs::write(markers.join(format!("{}.enabled", hex::encode(other))), b"1").unwrap();
        assert!(touch::is_enabled_for(other));
    }
    // A settings change by the other desktop must survive a stale GPUI save.
    let mut changed = shipped.clone();
    changed["last_master_unlock_epoch"] = json!(789);
    fs::write(settings_path(), changed.to_string()).unwrap();
    settings.ui_zoom = 110;
    settings.save().unwrap();
    let saved = on_disk();
    for field in ["unlock_with_touch_id", "unlock_with_device", "unlock_with_mac_password", "require_master_password_days", "last_master_unlock_epoch"] {
        assert_eq!(saved[field], changed[field], "{field}");
    }
    assert_eq!(saved["ui_zoom"], 110);
    let restored = Settings::load();
    assert!(restored.unlock_with_touch_id && restored.unlock_with_mac_password);
    assert_eq!(restored.unlock_with_device, "always");
    assert_eq!(restored.require_master_password_days, 0);
    assert_eq!(restored.last_master_unlock_epoch, 456);
    // Losing the standalone policy must not reactivate device unlock from a permissive shared file.
    fs::write(settings_path(), b"{}").unwrap();
    fs::create_dir_all(folder.join("gpui-touch")).unwrap();
    fs::remove_file(folder.join("gpui-unlock.json")).unwrap();
    assert!(!touch_policy(&primary, true).allowed);
    assert_eq!(Settings::load().unlock_with_device, "never");
    fs::write(folder.join("gpui-unlock.json"), b"{}").unwrap();
    assert!(!touch_policy(&primary, true).allowed);
    assert_eq!(Settings::load().unlock_with_device, "never");
    assert_eq!(fs::read(folder.join("touchid.enabled")).unwrap(), b"1");
    assert_eq!(fs::read(folder.join("touchid.acc-2.enabled")).unwrap(), b"1");
    fs::remove_dir_all(home).unwrap();
}
