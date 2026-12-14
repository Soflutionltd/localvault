//! The backend of the shipped app answers its commands on an account this window opened.
//! One test, in its own process: it moves the home folder to a temporary one first, so nothing
//! of this computer's accounts, settings or trusted browsers is read or written.

use localvault_gpui::accounts::Account;
use localvault_gpui::demo::open_demo_vault;
use localvault_gpui::engine::Engine;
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
    assert_eq!(before["unlocked"], false);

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
