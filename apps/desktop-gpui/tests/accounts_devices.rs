//! What the pages of the devices and of the accounts read from the backend, on real answers.
//! One test, in its own process: it moves the home folder to a temporary one first, so nothing
//! of this computer's accounts, settings or Keychain is read or written. No account is removed
//! or recovered here and no password is remembered: those reach the Keychain of the computer.

use chrono::Utc;
use localvault_gpui::accounts::{self, Account};
use localvault_gpui::accounts_page::{accounts_of, close_others, open_elsewhere};
use localvault_gpui::demo::open_demo_vault;
use localvault_gpui::devices_page::{QrAnswer, card_of, folder_of, folder_toast, guardians_of, peers_of, providers_of, pushed_count, qr_answer};
use localvault_gpui::engine::Engine;
use localvault_gpui::settings::{PRIMARY_ACCOUNT_ID, primary_db_path};
use localvault_gpui::vault::Vault;
use vault_desktop_engine::Command;

#[test]
fn the_pages_read_the_devices_and_the_accounts_of_a_computer_from_the_backend() {
    let home = std::env::temp_dir().join(format!("localvault-gpui-accounts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(home.join(".localvault")).unwrap();
    // Nothing else runs in this process yet: the variable is set before any thread reads it.
    unsafe { std::env::set_var("HOME", &home) };
    // No relay and no announce on the local network: the test stays on this computer.
    std::fs::write(
        home.join(".localvault").join("settings.json"),
        r#"{"remote_relay_sync": false, "labs_lan_auto_sync": false, "profile_name": "Camille Martin", "profile_email": "camille@exemple.fr"}"#,
    )
    .unwrap();

    // The main account of the computer, opened by the window and handed to the backend.
    let account = Account { id: PRIMARY_ACCOUNT_ID.into(), name: "Camille Martin".into(), db_path: primary_db_path() };
    assert!(account.db_path.starts_with(&home), "the vault is made in the temporary home");
    let store = open_demo_vault(&account.db_path, "correct horse").unwrap();
    let engine = Engine::start("0.0.0-test").unwrap();
    let vault = Vault::synced(&account, store).unwrap();
    engine.adopt(&account.id, &vault, &account.db_path, true).unwrap();
    let primary = || Some(PRIMARY_ACCOUNT_ID.to_string());

    let rows = accounts_of(&engine.run(Command::Status).unwrap());
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].id.as_str(), rows[0].name.as_str(), rows[0].email.as_str()), ("primary", "Camille Martin", "camille@exemple.fr"));
    assert!(rows[0].unlocked && !rows[0].has_recovery_code);

    // The devices: the demo vault has a protected vault, so its pairing code waits for the
    // two-factor code of the account, which has none yet; nobody paired, nothing to synchronise.
    let code = engine.run(Command::PairingQr { account_id: primary(), totp_code: None, current_password: None }).unwrap();
    assert_eq!(qr_answer(&code), Ok(QrAnswer::NeedsProof { account_id: primary(), has_totp: false }));
    assert!(peers_of(&engine.run(Command::PeerSummaries { account_id: primary() }).unwrap()).is_empty());
    assert_eq!(engine.run(Command::SyncNow { account_id: primary() }).unwrap()["peers"], 0);
    // A code that is not one is refused, and says why.
    assert!(engine.run(Command::AcceptPairing { account_id: primary(), payload: "ceci n'est pas un code".into() }).is_err());
    assert!(engine.run(Command::RevokePeer { account_id: primary(), endpoint_id: "inconnu".into() }).is_err());

    // The sync folder: none, then one, then none again; each cloud found has a name and a root.
    for provider in providers_of(&engine.run(Command::DetectCloudFolders).unwrap()) {
        assert!(!provider.label.is_empty() && !provider.root.is_empty());
    }
    assert_eq!(folder_of(&engine.run(Command::Status).unwrap(), PRIMARY_ACCOUNT_ID), "");
    let folder = home.join("Nuage").join("LocalVault");
    let set = engine.run(Command::SetSyncFolder { path: folder.to_string_lossy().into_owned(), account_id: primary() }).unwrap();
    assert!(folder.is_dir());
    let now = folder_of(&engine.run(Command::Status).unwrap(), PRIMARY_ACCOUNT_ID);
    assert_eq!(now, folder.to_string_lossy());
    assert_eq!(folder_toast(&now, "dossier personnalisé", set["applied_ops"].as_u64().unwrap()), "Synchro dossier personnalisé activée.");
    engine.run(Command::SetSyncFolder { path: String::new(), account_id: primary() }).unwrap();
    assert_eq!(folder_of(&engine.run(Command::Status).unwrap(), PRIMARY_ACCOUNT_ID), "");

    // The guardians: none chosen, no copy kept for anyone, a card to hand to one.
    let backup = engine.run(Command::BackupStatus { account_id: primary() }).unwrap();
    assert_eq!(guardians_of(&backup, &Utc), (Vec::new(), Vec::new()));
    assert_eq!(pushed_count(&engine.run(Command::PushGuardians { account_id: primary() }).unwrap()), (0, 0));
    let card = engine.run(Command::IdentityCard { account_id: primary() }).unwrap();
    assert!(!card_of(&card).unwrap().is_empty());
    assert!(card_of(&serde_json::json!({})).is_err());
    assert!(engine.run(Command::EnrollGuardian { account_id: primary(), card: "ceci n'est pas une carte".into(), label: "Conjoint".into() }).is_err());
    assert!(engine.run(Command::CreateGuardianRestoreQr { account_id: primary(), owner_ed25519_hex: "00".into() }).is_err());

    // A second account: the backend opens it, the window keeps open only the one it shows, and
    // the list the lock screen reads has it at once.
    let refused = engine.run(Command::AddAccount {
        name: "Équipe".into(),
        email: "equipe@exemple.fr".into(),
        color: "indigo".into(),
        password: "court".into(),
        remember_touch_id: false,
    });
    assert!(refused.is_err());
    let legacy = engine.run(Command::AddAccount {
        name: "Équipe".into(), email: "equipe@exemple.fr".into(), color: "indigo".into(),
        password: "Tournesol-Vert-42".into(), remember_touch_id: false,
    });
    assert!(legacy.is_err(), "password-only registration is disabled");
    assert_eq!(accounts::accounts().len(), 1);
    let secret = vault_core::generate_totp_secret().unwrap();
    let password = "Tournesol-Vert-42";
    let added = engine.run(Command::RegisterAccount { account_type: Default::default(),
        email: "equipe@exemple.fr".into(), password: password.into(),
        code: vault_core::totp_now(&secret).unwrap().code, secret: secret.to_string(),
    }).unwrap();
    let added_id = added["created_account_id"].as_str().unwrap().to_string();
    let team = localvault_gpui::accounts::accounts().into_iter().find(|a| a.id == added_id).unwrap();
    assert!(engine.opened_vault(&added_id).is_none());
    let (store, _hold) = localvault_gpui::accounts::open(&team, password, localvault_gpui::accounts::Proof::Password, None).unwrap();
    let mut team_vault = Vault::synced(&team, store).unwrap();
    engine.adopt(&added_id, &team_vault, &team.db_path, true).unwrap();
    team_vault.managed_by_engine();
    engine.run(Command::UpdateAccount {
        account_id: added_id.clone(), name: "Équipe".into(), email: "equipe@exemple.fr".into(), color: "indigo".into(),
    }).unwrap();
    // A new account administers no protected vault: its pairing code shows at once, with its picture.
    let code = engine.run(Command::PairingQr { account_id: Some(added_id.clone()), totp_code: None, current_password: None }).unwrap();
    match qr_answer(&code).unwrap() {
        QrAnswer::Ready { payload, svg } => assert!(!payload.is_empty() && svg.contains("<svg")),
        QrAnswer::NeedsProof { .. } => panic!("a new account shows its pairing code at once"),
    }
    assert!(open_elsewhere(&engine.run(Command::Status).unwrap(), Some(PRIMARY_ACCOUNT_ID)).contains(&added_id));
    // The active account in settings is now the second one. A pending
    // action from the first screen must still write to the first account.
    let first = engine.for_account(PRIMARY_ACCOUNT_ID);
    let second = engine.for_account(&added_id);
    for (screen, id) in [(&first, PRIMARY_ACCOUNT_ID), (&second, added_id.as_str())] {
        let list = screen.run(Command::ListVaults).unwrap();
        let rows = list.as_array().unwrap();
        assert!(!rows.is_empty());
        assert!(rows.iter().all(|row| row["account_id"] == id));
    }
    let create = || Command::CreateVault { account_id: None, name: "Essai".into(), kind: "shared".into() };
    assert_eq!(first.run(create()).unwrap()["account_id"], PRIMARY_ACCOUNT_ID);
    assert_eq!(second.run(create()).unwrap()["account_id"], added_id);
    drop(engine.opened_vault(PRIMARY_ACCOUNT_ID).unwrap());
    assert!(engine.opened_vault(PRIMARY_ACCOUNT_ID).is_some());
    close_others(&engine, Some(PRIMARY_ACCOUNT_ID), &[]);
    assert!(engine.opened_vault(&added_id).is_some());
    close_others(&engine, Some(PRIMARY_ACCOUNT_ID), &[&added_id]);
    assert!(second.run(create()).is_err(), "never fall back to another account");
    let status = engine.run(Command::Status).unwrap();
    assert!(open_elsewhere(&status, Some(PRIMARY_ACCOUNT_ID)).is_empty());
    let rows = accounts_of(&status);
    assert_eq!(rows.len(), 2);
    let team = rows.iter().find(|row| row.id == added_id).unwrap();
    assert_eq!((team.name.as_str(), team.email.as_str(), team.color.as_str(), team.unlocked), ("Équipe", "equipe@exemple.fr", "indigo", false));
    assert!(rows.iter().any(|row| row.id == PRIMARY_ACCOUNT_ID && row.unlocked), "the account shown stays open");
    let listed = accounts::accounts();
    assert_eq!(listed.len(), 2);
    assert!(listed.iter().any(|account| account.id == added_id && account.name == "Équipe" && account.db_path.is_file()));

    // Its name, e-mail and colour change in the settings, and the lists follow.
    let renamed = engine
        .run(Command::UpdateAccount { account_id: added_id.clone(), name: "Atelier".into(), email: "atelier@exemple.fr".into(), color: "rose".into() })
        .unwrap();
    let team = accounts_of(&renamed).into_iter().find(|row| row.id == added_id).unwrap();
    assert_eq!((team.name.as_str(), team.email.as_str(), team.color.as_str()), ("Atelier", "atelier@exemple.fr", "rose"));
    assert!(accounts::accounts().iter().any(|account| account.id == added_id && account.name == "Atelier"));
    // The main account takes its name from the profile.
    let renamed = engine
        .run(Command::UpdateAccount { account_id: PRIMARY_ACCOUNT_ID.into(), name: "Camille M.".into(), email: "camille@exemple.fr".into(), color: "emerald".into() })
        .unwrap();
    assert!(accounts_of(&renamed).iter().any(|row| row.id == PRIMARY_ACCOUNT_ID && row.name == "Camille M." && row.color == "emerald"));

    // A code that pairs nothing joins no account.
    let joined = engine.run(Command::JoinAccount {
        name: "Partagé".into(),
        email: String::new(),
        color: "emerald".into(),
        password: "Tournesol-Vert-42".into(),
        payload: "ceci n'est pas un code".into(),
        remember_touch_id: false,
    });
    assert!(joined.is_err());
    close_others(&engine, Some(PRIMARY_ACCOUNT_ID), &[]);
    assert_eq!(accounts::accounts().len(), 2, "a join that failed leaves no account behind");

    // Exercise the same list transition without touching a real Keychain entry.
    let mut settings = localvault_gpui::settings::Settings::load();
    let record = settings.accounts.iter().find(|a| a.id == added_id).unwrap().clone();
    let before = std::fs::read(&record.db_path).unwrap();
    assert!(settings.disconnect_secondary(PRIMARY_ACCOUNT_ID).is_err());
    assert!(settings.disconnect_secondary("").is_err());
    settings.disconnect_secondary(&added_id).unwrap();
    assert!(settings.disconnect_secondary(&added_id).is_err());
    settings.save().unwrap();
    assert_eq!(accounts::accounts().len(), 1);
    assert_eq!(accounts_of(&engine.run(Command::Status).unwrap()).len(), 1);
    assert!(engine.opened_vault(PRIMARY_ACCOUNT_ID).is_some());
    let reconnect = || Command::ReconnectAccount { account_id: added_id.clone() };
    let restored = accounts_of(&first.run(reconnect()).unwrap());
    assert_eq!(restored.len(), 2);
    assert!(restored.iter().any(|row| row.id == added_id && !row.unlocked));
    assert!(first.run(reconnect()).is_err());
    assert!(engine.opened_vault(&added_id).is_none());
    assert_eq!(std::fs::read(&record.db_path).unwrap(), before);
    let restored = localvault_gpui::settings::Settings::load();
    assert!(restored.disconnected_accounts.is_empty());
    assert!(restored.accounts.contains(&record));

    engine.lock(&account.id);
    engine.wait_closed();
    assert_eq!(engine.run(Command::Status).unwrap()["unlocked"], false);
    drop(vault);
    // The node closes in the background and may still hold a file: the next run clears the folder.
    let _ = std::fs::remove_dir_all(home);
}
