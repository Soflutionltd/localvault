//! What the settings page asks the backend, on an account this window opened: a preset, the
//! backup folder and its snapshots, an export, the first step of the account's 2FA, a new
//! password and the browser restriction.
//! One test, in its own process: it moves the home folder to a temporary one first, so nothing
//! of this computer's accounts, settings or trusted browsers is read or written.

use localvault_gpui::accounts::Account;
use localvault_gpui::demo::open_demo_vault;
use localvault_gpui::engine::Engine;
use localvault_gpui::settings_page::logic::{
    ExportFormat, PRESETS, account_state, backup_banner, detect_security_preset, exported, merged, snapshot_rows,
};
use localvault_gpui::vault::Vault;
use serde_json::json;
use vault_desktop_engine::Command;

const PASSWORD: &str = "Exemple-de-mot-2-passe";
const NEXT_PASSWORD: &str = "Un-autre-exemple-3-solide";

#[test]
fn the_settings_of_an_open_account_go_through_the_backend() {
    let home = std::env::temp_dir().join(format!("localvault-gpui-settings-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let backups = home.join("copies");
    std::fs::create_dir_all(&backups).unwrap();
    // Nothing else runs in this process yet: the variable is set before any thread reads it.
    unsafe { std::env::set_var("HOME", &home) };

    // No relay and no announce on the local network: the test stays on this computer.
    std::fs::create_dir_all(home.join(".localvault")).unwrap();
    std::fs::write(
        home.join(".localvault").join("settings.json"),
        r#"{"remote_relay_sync": false, "labs_lan_auto_sync": false}"#,
    )
    .unwrap();

    let engine = Engine::start("0.0.0-test").unwrap();
    let account =
        Account { id: "primary".into(), name: "Camille Martin".into(), db_path: home.join(".localvault").join("vault.db") };
    let vault = Vault::synced(&account, open_demo_vault(&account.db_path, PASSWORD).unwrap()).unwrap();
    engine.adopt(&account.id, &vault, &account.db_path, true).unwrap();
    let id = || Some(account.id.clone());

    // The account of the page is read from its own line of the status: nothing protects it yet.
    let state = account_state(&engine.run(Command::Status).unwrap(), &account.id);
    assert!(!state.has_totp_guard && !state.has_recovery_code && !state.touch_id);
    assert_eq!(state.sync_folder, "");

    // Older preferences have no vault order. It survives a fresh read and unrelated edits.
    let before = engine.run(Command::GetSettings).unwrap();
    assert_eq!(before["sidebar_vault_order"], json!([]));
    assert_eq!(before["mcp_block_when_locked"], false);
    for block in [true, false] {
        let next = merged(engine.run(Command::GetSettings).unwrap(), &json!({ "mcp_block_when_locked": block })).unwrap();
        engine.run(Command::SaveSettings { settings: Box::new(next) }).unwrap();
        assert_eq!(localvault_gpui::settings::Settings::load().mcp_block_when_locked, block);
    }
    let order = [uuid::Uuid::new_v4(), uuid::Uuid::new_v4()];
    localvault_gpui::settings_page::edit_settings(&engine, |settings| {
        settings.sidebar_vault_order = order.to_vec();
    }).unwrap();
    assert_eq!(localvault_gpui::settings::Settings::load().sidebar_vault_order, order);

    // Each preset is saved as one change of the settings and recognised once read back, and it
    // leaves the other settings alone.
    for preset in &PRESETS {
        let next = merged(engine.run(Command::GetSettings).unwrap(), &preset.values()).unwrap();
        engine.run(Command::SaveSettings { settings: Box::new(next) }).unwrap();
        let read = engine.run(Command::GetSettings).unwrap();
        assert_eq!(detect_security_preset(&read), preset.label);
        assert_eq!(read["remote_relay_sync"], false);
        assert_eq!(read["sidebar_vault_order"], json!(order));
    }

    // A value this window does not apply yet is kept all the same, where the shipped app reads it.
    let next = merged(engine.run(Command::GetSettings).unwrap(), &json!({ "launch_at_login": false, "ui_zoom": 110 })).unwrap();
    engine.run(Command::SaveSettings { settings: Box::new(next) }).unwrap();
    let read = engine.run(Command::GetSettings).unwrap();
    assert_eq!((read["launch_at_login"].clone(), read["ui_zoom"].clone()), (json!(false), json!(110)));

    // Without a folder nothing leaves this computer; with one, a snapshot is written and listed.
    let (protected, ..) = backup_banner(&engine.run(Command::BackupStatus { account_id: id() }).unwrap());
    assert!(!protected);
    assert!(engine.run(Command::RunAutoBackup { account_id: id() }).is_err());
    engine.run(Command::SetSyncFolder { path: backups.display().to_string(), account_id: id() }).unwrap();
    let written = engine.run(Command::RunAutoBackup { account_id: id() }).unwrap();
    let filename = written["entry"]["filename"].as_str().unwrap().to_string();
    assert!(filename.ends_with(".lvbk"));
    let info = engine.run(Command::BackupStatus { account_id: id() }).unwrap();
    assert!(backup_banner(&info).0);
    let rows = snapshot_rows(&info, &chrono::Utc);
    assert!(rows.iter().any(|(name, _)| *name == filename), "{rows:?}");
    assert_eq!(account_state(&engine.run(Command::Status).unwrap(), &account.id).sync_folder, backups.display().to_string());

    // The quick export writes an encrypted backup in the backups folder of the home.
    let answer = engine
        .run(Command::ExportBackup { account_id: id(), passphrase: "phrase d'exemple".into(), choose_path: false })
        .unwrap();
    let file = exported(ExportFormat::Lvbk, &answer).unwrap();
    assert!(std::path::Path::new(&file.path).starts_with(home.join(".localvault").join("backups")), "{}", file.path);
    assert!(std::fs::metadata(&file.path).unwrap().len() > 0);

    // The first step of the account's 2FA hands a key and its QR code; nothing is on until a
    // code confirms it.
    let setup = engine.run(Command::SetupAccountTotp { account_id: id() }).unwrap();
    assert!(setup["secret"].as_str().unwrap().len() >= 16);
    assert!(setup["uri"].as_str().unwrap().starts_with("otpauth://totp/"));
    assert!(setup["qr_svg"].as_str().unwrap().contains("<svg"));
    assert!(!account_state(&engine.run(Command::Status).unwrap(), &account.id).has_totp_guard);

    // The browser restriction is refused without the password of the account, saved with it.
    let restriction = |password: &str| Command::SetBrowserRestriction {
        password: password.into(),
        restricted_mode: true,
        allowed_vault_ids: Vec::new(),
        autofill_only: true,
        hide_page_eye: false,
    };
    assert!(engine.run(restriction("pas le bon")).is_err());
    assert_eq!(engine.run(Command::GetSettings).unwrap()["browser_restricted_mode"], false);
    let saved = engine.run(restriction(PASSWORD)).unwrap();
    assert_eq!((saved["browser_restricted_mode"].clone(), saved["browser_autofill_only"].clone()), (json!(true), json!(true)));
    assert_eq!(saved["browser_hide_page_eye"], false);

    // A new password needs the current one, and replaces it.
    let change = |current: &str, new: &str| Command::ChangeMasterPassword {
        account_id: id(),
        current_password: current.into(),
        new_password: new.into(),
        totp_code: None,
    };
    assert!(engine.run(change("pas le bon", NEXT_PASSWORD)).is_err());
    engine.run(change(PASSWORD, NEXT_PASSWORD)).unwrap();
    assert!(engine.run(change(PASSWORD, NEXT_PASSWORD)).is_err());
    assert!(engine.run(restriction(PASSWORD)).is_err());

    drop(vault);
    // The node closes in the background and may still hold a file: the next run clears the folder.
    let _ = std::fs::remove_dir_all(home);
}
