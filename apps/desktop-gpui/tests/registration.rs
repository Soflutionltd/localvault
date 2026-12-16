//! Only a synthetic account tree is reachable from this test process.
use localvault_gpui::{accounts, engine::Engine, settings::Settings, vault::Vault};
use vault_core::{Store, VaultKind, Role, build_totp_otpauth_uri, generate_totp_secret, totp_now};
use vault_desktop_engine::{Command, settings::AccountType};

#[test]
fn signup_protects_the_first_and_next_accounts_and_checks_the_signed_address() {
    let dir = tempfile::tempdir().unwrap();
    unsafe { std::env::set_var("HOME", dir.path()) };
    let path = localvault_gpui::settings::settings_path();
    assert!(path.starts_with(dir.path()));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, r#"{"remote_relay_sync":false,"labs_lan_auto_sync":false}"#).unwrap();
    assert_eq!(AccountType::saved("legacy"), None);
    AccountType::Organization.classify_legacy("legacy").unwrap();
    assert!(AccountType::Personal.classify_legacy("legacy").is_err());
    assert_eq!(AccountType::saved("legacy"), Some(AccountType::Organization));
    let engine = Engine::start("0.0.0-test").unwrap();
    let secret = generate_totp_secret().unwrap();
    let password = uuid::Uuid::new_v4().to_string();
    let first = "camille@exemple.fr";
    let second = "autre@exemple.fr";
    let register = |email: &str, valid: bool| {
        let uri = build_totp_otpauth_uri("LocalVault", email, &secret);
        let code = if valid { totp_now(&uri).unwrap().code.to_string() } else { "invalid".to_owned() };
        engine.run(Command::RegisterAccount {
            account_type: if email == second { AccountType::Organization } else { AccountType::Personal },
            email: email.into(), password: password.clone(), secret: secret.to_string(), code,
        })
    };
    let unlock = |create| engine.run(Command::Unlock {
        account_id: None, path: None, password: password.clone(), create,
        remember_touch_id: false, totp_code: None,
    });
    assert!(unlock(true).is_err(), "legacy creation must never publish an unprotected session");
    assert!(register(first, false).is_err());
    assert!(accounts::accounts().is_empty());
    assert_eq!(register(first, true).unwrap()["created_account_id"], "primary");
    let primary = accounts::accounts().remove(0);
    assert_eq!(Settings::load().account_identity("primary").1, first);
    assert!(register("CAMILLE@exemple.fr", true).is_err());
    assert!(localvault_gpui::device::login_seen(&primary.db_path));
    std::fs::remove_file(primary.db_path.with_file_name("gpui-2fa-confirmed")).unwrap();
    assert!(unlock(false).is_err(), "a background unlock cannot bypass the first challenge");
    assert!(engine.opened_vault(&primary.id).is_none());
    assert!(Store::open(&primary.db_path, "wrong").is_err());
    let mut store = Store::open(&primary.db_path, &password).unwrap();
    assert!(store.has_account_totp().unwrap().is_some());
    store.set_device_id("another-device").unwrap();
    assert!(store.needs_totp_on_this_device().unwrap());
    store.set_device_id(&localvault_gpui::device::this_device_id().unwrap()).unwrap();
    assert!(!store.needs_totp_on_this_device().unwrap());
    let id = store.create_vault("Projet", VaultKind::Shared).unwrap();
    let vault = Vault::synced(&primary, store).unwrap();
    let invitation = vault.node().unwrap().create_invitation(id, second, Role::Editor, "Camille").unwrap();
    let path = dir.path().join("invite.localvault");
    let stage = || engine.run(Command::ReceiveInvitationFile { path: path.clone(), replace_later: false });
    std::fs::write(&path, invitation.replace(second, first)).unwrap();
    assert!(stage().is_err());
    assert!(engine.run(Command::PendingInvitationFile).unwrap().is_null());
    std::fs::write(&path, invitation).unwrap();
    stage().unwrap();
    assert_eq!(engine.run(Command::PendingInvitationFile).unwrap()["email"], second);
    assert!(register(second, false).is_err());
    assert_eq!(accounts::accounts().len(), 1);
    let account = register(second, true).unwrap();
    assert_ne!(account["created_account_id"], "primary");
    assert_eq!(accounts::accounts().len(), 2);
    let company = account["created_account_id"].as_str().unwrap();
    assert_eq!(AccountType::load(company), AccountType::Organization);
    assert_eq!(AccountType::load("primary"), AccountType::Personal);
    std::fs::write(dir.path().join(".localvault").join(format!("avatar-{}", hex::encode(company))), "glasses").unwrap();
    assert_eq!(AccountType::load(company), AccountType::Organization);
    assert_eq!(Settings::load().account_identity("primary").1, first);
    engine.run(Command::DismissInvitationFile).unwrap();
    assert!(engine.run(Command::PendingInvitationFile).unwrap().is_null());

    engine.adopt(&primary.id, &vault, &primary.db_path, true).unwrap();
    let pinned = engine.for_account(&primary.id);
    assert_eq!(pinned.run(Command::Status).unwrap()["screen_account_id"], "primary");
    for role in ["manager", "coowner", "admin", "owner"] {
        let denial = pinned.run(Command::SetMemberRole {
            vault_id: id.to_string(), ed25519: vault_core::encode_public_key(&[7; 32]),
            role: role.into(), totp_code: None, current_password: None,
        }).unwrap_err();
        assert!(denial.contains("organisation"), "{denial}");
    }
    let sample = generate_totp_secret().unwrap();
    let import = |issuer, apply| pinned.run(Command::AuthenticatorImport {
        payload: build_totp_otpauth_uri(issuer, first, &sample), apply,
    }).unwrap();
    assert_eq!(import("LocalVault", false)["entries"].as_array().unwrap().len(), 0);
    let preview = import("Exemple", false);
    assert_eq!(preview["entries"].as_array().unwrap().len(), 1);
    assert!(!preview.to_string().contains(sample.as_str()));
    assert_eq!(import("Exemple", true)["created"], 1);
    assert_eq!(import("Exemple", true)["created"], 0);
}
