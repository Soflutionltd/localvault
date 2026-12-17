//! The backend of the shipped app answers its commands on an account this window opened.
//! One test, in its own process: it moves the home folder to a temporary one first, so nothing
//! of this computer's accounts, settings or trusted browsers is read or written.

use localvault_gpui::accounts::Account;
use localvault_gpui::demo::open_demo_vault;
use localvault_gpui::engine::Engine;
use localvault_gpui::settings_page::changed;
use localvault_gpui::vault::Vault;
use vault_desktop_engine::Command;

#[test]
fn the_backend_answers_on_an_account_the_window_opened_and_refuses_once_it_is_locked() {
    let home = std::env::temp_dir().join(format!("localvault-gpui-engine-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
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
    let before = engine.run(Command::Status).unwrap();
    assert!(engine.run(Command::PendingHost).unwrap()["public_key"].is_null());
    assert!(engine.run(Command::ApproveHost { accept: true, expected_key: Some("absent".into()) }).is_err());
    assert!(engine.run(Command::BrowserUnlockApprove { request_id: "expired".into(), password: None }).is_err());
    let path = home.join("invalide.localvault");
    std::fs::write(&path, "{}").unwrap();
    assert!(engine.run(Command::ReceiveInvitationFile { path, replace_later: false }).is_err());
    assert!(engine.run(Command::PendingInvitationFile).unwrap().is_null());
    assert_eq!(before["unlocked"], false);

    // One setting changed the way the settings page does it: read, change, save. The file of
    // the temporary home holds it, and the settings left alone keep their value.
    let read = engine.run(Command::GetSettings).unwrap();
    assert_eq!(read["auto_lock_minutes"], 0);
    let next = changed(read, "auto_lock_minutes", serde_json::json!(5)).unwrap();
    engine.run(Command::SaveSettings { settings: Box::new(next) }).unwrap();
    let on_disk: serde_json::Value =
        serde_json::from_slice(&std::fs::read(home.join(".localvault").join("settings.json")).unwrap()).unwrap();
    assert_eq!(on_disk["auto_lock_minutes"], 5);
    assert_eq!(on_disk["remote_relay_sync"], false);
    assert_eq!(engine.run(Command::GetSettings).unwrap()["auto_lock_minutes"], 5);

    let account = Account { id: "essai".into(), name: "Essai".into(), db_path: home.join("essai").join("vault.db") };
    let store = open_demo_vault(&account.db_path, "correct horse").unwrap();
    let entries = store.list_all_items().unwrap().len();

    // A vault that stays on this computer has no node to hand over: the backend says so.
    let local = Vault::local(open_demo_vault(&home.join("local").join("vault.db"), "correct horse").unwrap());
    assert!(engine.adopt("local", &local, &home.join("local").join("vault.db"), true).is_err());

    let vault = Vault::synced(&account, store).unwrap();
    engine.adopt(&account.id, &vault, &account.db_path, true).unwrap();
    let open = engine.run(Command::Status).unwrap();
    assert_eq!(open["unlocked"], true);
    // The window and the backend read the same open vault.
    assert_eq!(vault.store().list_all_items().unwrap().len(), entries);

    // An account the backend holds open can be shown by the window: same vault, same entries.
    let shown = engine.opened_vault(&account.id).expect("the open account has a vault to show");
    assert_eq!(shown.store().list_all_items().unwrap().len(), entries);
    drop(shown);
    assert!(engine.opened_vault(&account.id).is_some());
    assert!(engine.opened_vault("inconnu").is_none());

    // The window answers the browser extension: its own socket is not "another LocalVault".
    #[cfg(unix)]
    {
        use localvault_gpui::accounts::{shipped_app_running, socket_answers};
        assert!(!shipped_app_running());
        assert!(engine.serve_extension());
        let mut answering = false;
        for _ in 0..100 {
            if socket_answers() {
                answering = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(answering, "the extension's socket answers");
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(!shipped_app_running(), "the socket this window made is its own");
        // Another LocalVault starts: it removes the socket and makes its own. The window sees it.
        let socket = home.join(".localvault").join("ipc.sock");
        std::fs::rename(&socket, home.join(".localvault").join("ipc.old")).unwrap();
        let _other = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        assert!(shipped_app_running(), "a socket made by another program is seen");
    }

    engine.lock(&account.id);
    let mut locked = false;
    for _ in 0..100 {
        if engine.run(Command::Status).unwrap()["unlocked"] == false {
            locked = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(locked);
    drop(vault);
    // The node closes in the background and may still hold a file: the next run clears the folder.
    let _ = std::fs::remove_dir_all(home);
}
