//! The vault, sharing and import screens ask the backend of the shipped app, and read its
//! answers with `share_data`. One test, in its own process: it moves the home folder to a
//! temporary one first, so nothing of this computer's accounts or settings is read or written.

use localvault_gpui::accounts::Account;
use localvault_gpui::demo::open_demo_vault;
use localvault_gpui::engine::Engine;
use localvault_gpui::import_page::{Format, import_toast, preview_meta, report_summary, source_note};
use localvault_gpui::share_data::{
    backend_of, invitations_of, joined_of, members_of, pending_of, status_of, transfers_of, vaults_of, visible_members,
};
use localvault_gpui::vault::Vault;
use vault_desktop_engine::Command;

const CSV: &str = "name,url,username,password\nBoulangerie,https://boulangerie.exemple.fr,camille,Pain-au-levain-42\nMairie,https://mairie.exemple.fr,camille.martin,Etat-civil-2031\n";

#[test]
fn vaults_are_created_changed_filled_by_an_import_and_deleted_through_the_backend() {
    let home = std::env::temp_dir().join(format!("localvault-gpui-sharing-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    // Nothing else runs in this process yet: the variable is set before any thread reads it.
    unsafe { std::env::set_var("HOME", &home) };

    // No relay and no announce on the local network: the test stays on this computer.
    std::fs::create_dir_all(home.join(".localvault")).unwrap();
    // The account of the test is a known one, as the accounts the window opens are.
    let account = Account { id: "essai".into(), name: "Camille Martin".into(), db_path: home.join("essai").join("vault.db") };
    let settings = serde_json::json!({
        "remote_relay_sync": false,
        "labs_lan_auto_sync": false,
        "active_account_id": "essai",
        "agent_open_vaults": [{"account_id":"other","vault_id":"0e972849-5227-4b0d-9349-396741978a30","vault_name":"Demo"}],
        "accounts": [{ "id": "essai", "name": "Camille Martin", "email": "camille@exemple.fr", "color": "blue", "db_path": account.db_path, "sync_folder_path": "" }],
    });
    std::fs::write(home.join(".localvault").join("settings.json"), settings.to_string()).unwrap();

    let engine = Engine::start("0.0.0-test").unwrap();
    let store = open_demo_vault(&account.db_path, "correct horse").unwrap();
    let vault = Vault::synced(&account, store).unwrap();
    engine.adopt(&account.id, &vault, &account.db_path, true).unwrap();
    let backend = backend_of(engine.clone());
    let vault_named = |name: &str| vaults_of(&backend(Command::ListVaults).unwrap()).into_iter().find(|vault| vault.name == name);

    // The "+" of the sidebar: a vault to share, owned by who created it, shared with nobody yet.
    let created = backend(Command::CreateVault { account_id: None, name: "Association".into(), kind: "shared".into() }).unwrap();
    let id = created["id"].as_str().unwrap().to_string();
    let association = vault_named("Association").unwrap();
    assert_eq!(association.id, id);
    assert!(!association.personal && association.can_manage && association.is_owner() && !association.shared);
    assert!(vault_named("Personnel").unwrap().personal);
    // The window and the backend read the same open vault.
    assert!(vault.store().list_vaults().unwrap().iter().any(|vault| vault.id.to_string() == id));

    // "Modifier le coffre" then "Accès à l'application".
    backend(Command::SetVaultDetails {
        vault_id: id.clone(),
        name: "Maison".into(),
        icon: "fluent:house".into(),
        description: "Les comptes de la maison".into(),
    })
    .unwrap();
    backend(Command::SetVaultAccess { vault_id: id.clone(), desktop: true, mobile: false, browser: true, cli: false, agents: "read".into() }).unwrap();
    let house = vault_named("Maison").unwrap();
    assert_eq!((house.icon.as_str(), house.description.as_str()), ("fluent:house", "Les comptes de la maison"));
    assert_eq!((house.access.desktop, house.access.mobile, house.access.browser, house.access.cli), (true, false, true, false));
    assert_eq!(house.access.agents, "read");

    // A settings screen can only edit the selected permission in its own account.
    let saved = backend(Command::GetSettings).unwrap()["agent_open_vaults"].clone();
    assert_eq!(saved[0]["account_id"], "other");
    engine.for_account(&account.id).run(Command::SetAgentOpenVault {
        vault_id: saved[0]["vault_id"].as_str().unwrap().into(), open: false,
    }).unwrap();
    assert_eq!(backend(Command::GetSettings).unwrap()["agent_open_vaults"], saved);
    let set_agents = |expected: &str, agents: &str| Command::SetVaultAgentAccess {
        vault_id: id.clone(), expected: expected.into(), agents: agents.into(),
    };
    assert!(engine.for_account("another").run(set_agents("read", "write")).is_err());
    assert!(backend(set_agents("read", "invalid")).is_err());
    assert_eq!(vault_named("Maison").unwrap().access, house.access);
    backend(set_agents("read", "none")).unwrap();
    assert!(backend(set_agents("read", "write")).is_err());
    backend(Command::SetVaultAppAccess { vault_id: id.clone(), app: "browser".into(), enabled: false }).unwrap();
    let isolated = vault_named("Maison").unwrap().access;
    assert!(!isolated.browser);
    assert_eq!(isolated.agents, "none");
    backend(set_agents("none", "write")).unwrap();
    let changed = vault_named("Maison").unwrap().access;
    assert_eq!((changed.desktop, changed.mobile, changed.browser, changed.cli), (true, false, false, false));
    assert_eq!(changed.agents, "write");
    backend(set_agents("write", "read")).unwrap();
    backend(Command::SetVaultAppAccess { vault_id: id.clone(), app: "browser".into(), enabled: true }).unwrap();
    assert_eq!(vault_named("Maison").unwrap().access, house.access);

    // The members: this device alone, and nothing waiting.
    let members = members_of(&backend(Command::ListMembers { vault_id: id.clone() }).unwrap());
    assert!(members.can_manage);
    assert!(visible_members(&members).iter().any(|member| member.me));
    assert!(invitations_of(&backend(Command::ListEmailInvitations).unwrap()).is_empty());
    assert!(transfers_of(&backend(Command::ListVaultTransfers).unwrap()).is_empty());
    assert!(joined_of(&backend(Command::JoinedInvitations).unwrap()).is_empty());
    assert_eq!(pending_of(&backend(Command::PendingInvitationFile).unwrap()), Ok(None));
    let status = status_of(&backend(Command::Status).unwrap());
    assert_eq!(status.email_of(&house.account_id), "camille@exemple.fr");
    assert!(!status.account(&house.account_id).unwrap().has_totp);

    // One's identity card: a text to send and its QR code.
    let card = backend(Command::IdentityCard { account_id: None }).unwrap();
    assert!(!card["payload"].as_str().unwrap().is_empty());
    assert!(card["svg"].as_str().unwrap().contains("<svg"));

    // A pasted CSV: previewed, imported, and imported again without doubles.
    let before = vault.store().list_all_items().unwrap().len();
    let found = backend(Command::PreviewCsv { path: None, csv: Some(CSV.into()) }).unwrap();
    assert!(preview_meta(Format::Csv, &found).contains("2 élément(s)"), "{found}");
    let report = backend(Command::ImportCsv { vault_id: id.clone(), csv: CSV.into() }).unwrap();
    assert_eq!(import_toast(Format::Csv, false, &report), "2 importé(s).");
    assert_eq!(vault.store().list_all_items().unwrap().len(), before + 2);
    assert_eq!(source_note(Format::Csv, &report, false), None);

    // The same export as a file: nothing new, and the plain file is deleted when asked.
    let export = home.join("Chrome Passwords.csv");
    std::fs::write(&export, CSV).unwrap();
    let path = export.display().to_string();
    let found = backend(Command::PreviewCsv { path: Some(path.clone()), csv: None }).unwrap();
    assert_eq!(found["total_items"], 2);
    let report = backend(Command::ImportCsvFile { vault_id: id.clone(), path, delete_source: true }).unwrap();
    assert_eq!(report_summary(Format::Csv, &report), "2 doublon(s) ignoré(s)", "{report}");
    assert_eq!(source_note(Format::Csv, &report, true), Some(("Le fichier d'export en clair a été supprimé du disque.".to_string(), true)));
    assert!(!export.exists());
    assert_eq!(vault.store().list_all_items().unwrap().len(), before + 2);

    // A code cannot overwrite another one without confirmation, even for an open account.
    let items = backend(Command::ListAllItems).unwrap();
    let item_id = |name: &str| items.as_array().unwrap().iter().find(|row| row["title"] == name).unwrap()["id"].as_str().unwrap().to_string();
    let source = item_id("Boulangerie en ligne");
    {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(4, 4).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let data_url = format!("data:image/png;base64,{}", STANDARD.encode(png.into_inner()));
        let host = "exemple.fr".to_string();
        let read = || backend(Command::GetFavicons { hosts: vec![host.clone()], item_ids: vec![source.clone()] }).unwrap();
        for (host, item_id) in [(None, Some(source.clone())), (Some(host.clone()), None)] {
            backend(Command::SaveFavicon { host, item_id, data_url: data_url.clone() }).unwrap();
        }
        let loaded = read();
        assert_eq!(loaded["by_item"][&source], data_url);
        assert_eq!(loaded["by_host"][&host], data_url);
        backend(Command::DeleteFavicon { host: None, item_id: Some(source.clone()) }).unwrap();
        assert!(read()["by_item"][&source].is_null());
        assert_eq!(read()["by_host"][&host], data_url);
        backend(Command::DeleteFavicon { host: Some(host.clone()), item_id: None }).unwrap();
        assert!(read()["by_host"][&host].is_null());
    }
    let other = item_id("Banque Démo");
    let target = item_id("Fournisseur légumes");
    let move_to = |to_item_id| Command::MoveTotp {
        from_item_id: source.clone(), to_item_id, include_recovery_codes: false, overwrite_target: false,
    };
    assert!(backend(move_to(other)).is_err());
    assert_eq!(backend(move_to(target.clone())).unwrap()["moved"], true);
    let after = backend(Command::ListAllItems).unwrap();
    let has_code = |id: &str| after.as_array().unwrap().iter().find(|row| row["id"] == id).unwrap()["has_totp"].as_bool().unwrap();
    assert!(!has_code(&source) && has_code(&target));

    let journal = backend(Command::ListActivityLog { account_id: Some(account.id.clone()), limit: Some(500) }).unwrap();
    let events = journal["events"].as_array().unwrap();
    assert!(events.iter().any(|e| e["item_id"] == target && e["kind"] == "totp_moved" && e["account_id"] == account.id));
    let key = format!("weak_password:{target}");
    backend(Command::DismissSecurityAlert { account_id: Some(account.id.clone()), alert_key: key.clone() }).unwrap();
    assert!(vault.store().list_dismissed_alerts().unwrap().contains(&key));
    assert!(backend(Command::RestoreSecurityAlert { account_id: Some("absent".into()), alert_key: key.clone() }).is_err());
    backend(Command::RestoreSecurityAlert { account_id: Some(account.id.clone()), alert_key: key.clone() }).unwrap();
    assert!(!vault.store().list_dismissed_alerts().unwrap().contains(&key));

    // The copy appears alongside the original, in a different vault, and stays linked.
    let copy = backend(Command::CopyItemToVaults { item_id: source.clone(), target_vault_ids: vec![id.clone()] }).unwrap();
    assert_eq!(copy["copied"], 1);
    let linked = backend(Command::LinkedCopies { item_id: source }).unwrap();
    assert_eq!(linked["copies"][0]["vault_id"], id);
    assert_eq!(linked["copies"][0]["same"], true);

    // "Supprimer le coffre…": the vault and its entries are gone, here and in the window.
    backend(Command::DeleteVault { vault_id: id.clone() }).unwrap();
    assert!(vault_named("Maison").is_none());
    assert!(!vault.store().list_vaults().unwrap().iter().any(|vault| vault.id.to_string() == id));
    // The Personal vault is never deleted.
    let personal = vault_named("Personnel").unwrap();
    assert!(backend(Command::DeleteVault { vault_id: personal.id }).is_err());

    engine.lock(&account.id);
    drop(vault);
    // The node closes in the background and may still hold a file: the next run clears the folder.
    let _ = std::fs::remove_dir_all(home);
}
