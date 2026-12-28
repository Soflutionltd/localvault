use crate::{
    Error, ItemDraft, ItemKind, KdfParams, OnePuxImportMode, PasswordOptions, Role, Store,
    VaultKind, generate_password, preview_1password_1pux_bytes, totp_now,
};
use zeroize::Zeroizing;

fn fresh(name: &str) -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::create(
        &dir.path().join(name),
        "correct-horse",
        &KdfParams::testing(),
    )
    .unwrap();
    (dir, store)
}

fn sync(left: &mut Store, right: &mut Store) {
    let left_ids = left.vault_ids().unwrap();
    let right_ids = right.vault_ids().unwrap();
    let mut ids = left_ids.clone();
    for id in right_ids {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    let left_marks = left.watermarks().unwrap();
    let right_marks = right.watermarks().unwrap();
    let from_left = left.export_ops_since(&ids, &right_marks).unwrap();
    let from_right = right.export_ops_since(&ids, &left_marks).unwrap();
    left.apply_remote_ops(&from_right).unwrap();
    right.apply_remote_ops(&from_left).unwrap();
}

fn login(title: &str, url: &str, password: &str) -> ItemDraft {
    ItemDraft {
        id: None,
        kind: ItemKind::Login,
        title: title.into(),
        urls: vec![url.into()],
        username: format!("{title}@example"),
        password: Zeroizing::new(password.into()),
        totp_uri: None,
        notes: Zeroizing::new(String::new()),
        custom_fields: Vec::new(),
        tags: Vec::new(),
        favorite: false,
        attachments: Vec::new(),
        passkeys: Vec::new(),
    }
}

#[test]
fn rejects_wrong_password_and_tampered_payload() {
    let (dir, mut store) = fresh("vault.db");
    let vault = store
        .create_vault("Personnel", VaultKind::Personal)
        .unwrap();
    let item = store
        .put_item(vault, login("Mail", "https://mail.example", "secret"))
        .unwrap();
    drop(store);
    let err = Store::open(&dir.path().join("vault.db"), "wrong-password").unwrap_err();
    assert!(matches!(err, Error::BadPassword));
    let store = Store::open(&dir.path().join("vault.db"), "correct-horse").unwrap();
    store.testing_flip_payload(item.id).unwrap();
    assert!(matches!(
        store.get_item(item.id).unwrap_err(),
        Error::Corrupt
    ));
}

#[test]
fn a_new_vault_is_shared_only_once_someone_else_joins() {
    let (_alice_dir, mut alice) = fresh("alice.db");
    let (_bob_dir, bob) = fresh("bob.db");
    let vault = alice.create_vault("Restaurant", VaultKind::Shared).unwrap();
    assert!(!alice.vaults_shared_with_others().unwrap().contains(&vault));
    let bob_id = bob.identity().unwrap();
    alice.invite(vault, &bob_id, Role::Editor).unwrap();
    assert!(alice.vaults_shared_with_others().unwrap().contains(&vault));
    alice.revoke(vault, &bob_id.ed25519).unwrap();
    assert!(!alice.vaults_shared_with_others().unwrap().contains(&vault));
}

#[test]
fn a_device_added_through_another_one_does_not_make_a_vault_shared() {
    let (_mac_dir, mut mac) = fresh("mac.db");
    let (_phone_dir, phone) = fresh("phone.db");
    let (_pad_dir, mut pad) = fresh("pad.db");
    mac.ensure_personal_vault().unwrap();
    let vault = mac.create_vault("Restaurant", VaultKind::Shared).unwrap();
    let phone_id = phone.identity().unwrap();
    let pad_id = pad.identity().unwrap();
    mac.mark_own_device(&phone_id, false).unwrap();
    mac.enroll_own_device(&phone_id).unwrap();
    mac.mark_own_device(&pad_id, false).unwrap();
    mac.enroll_own_device(&pad_id).unwrap();
    assert!(!mac.vaults_shared_with_others().unwrap().contains(&vault));
    sync(&mut mac, &mut pad);
    assert!(pad.list_vaults().unwrap().iter().any(|v| v.id == vault));
    assert!(!pad.vaults_shared_with_others().unwrap().contains(&vault));
}

#[test]
fn a_device_counts_the_other_devices_of_its_owner() {
    let (_mac_dir, mut mac) = fresh("mac.db");
    let (_phone_dir, mut phone) = fresh("phone.db");
    let (_friend_dir, friend) = fresh("friend.db");
    assert_eq!(phone.other_own_device_count().unwrap(), 0);
    mac.ensure_personal_vault().unwrap();
    let phone_id = phone.identity().unwrap();
    let mac_id = mac.identity().unwrap();
    // The phone scanned the Mac's pairing code: each knows the other as its own device.
    phone.mark_own_device(&mac_id, false).unwrap();
    mac.mark_own_device(&phone_id, true).unwrap();
    // Someone invited to a shared vault is not one of this person's devices.
    let vault = mac.create_vault("Restaurant", VaultKind::Shared).unwrap();
    mac.invite(vault, &friend.identity().unwrap(), Role::Editor).unwrap();
    assert_eq!(phone.other_own_device_count().unwrap(), 1);
    assert_eq!(mac.other_own_device_count().unwrap(), 1);
}

#[test]
fn share_then_revoke_hides_new_items() {
    let (_alice_dir, mut alice) = fresh("alice.db");
    let (_bob_dir, mut bob) = fresh("bob.db");
    let vault = alice.create_vault("Famille", VaultKind::Shared).unwrap();
    let bob_id = bob.identity().unwrap();
    alice.invite(vault, &bob_id, Role::Editor).unwrap();
    let old = alice
        .put_item(vault, login("Banque", "https://bank.example", "ancien"))
        .unwrap();
    sync(&mut alice, &mut bob);
    assert_eq!(bob.get_item(old.id).unwrap().password.as_str(), "ancien");

    alice.revoke(vault, &bob_id.ed25519).unwrap();
    let new = alice
        .put_item(
            vault,
            login("Banque 2", "https://bank.example/new", "nouveau"),
        )
        .unwrap();
    sync(&mut alice, &mut bob);

    assert_eq!(alice.get_item(new.id).unwrap().password.as_str(), "nouveau");
    assert!(matches!(
        bob.get_item(old.id).unwrap_err(),
        Error::NoVaultKey
    ));
    assert!(matches!(
        bob.get_item(new.id).unwrap_err(),
        Error::NoVaultKey
    ));
    assert!(bob.list_vaults().unwrap().is_empty());
}

#[test]
fn offline_edits_merge_to_the_same_state() {
    let (_alice_dir, mut alice) = fresh("alice.db");
    let (_bob_dir, mut bob) = fresh("bob.db");
    alice.set_time_ms(1_000);
    bob.set_time_ms(1_000);
    let vault = alice.create_vault("Équipe", VaultKind::Shared).unwrap();
    let bob_id = bob.identity().unwrap();
    alice.invite(vault, &bob_id, Role::Editor).unwrap();
    sync(&mut alice, &mut bob);

    alice.set_time_ms(2_000);
    let alpha = alice
        .put_item(vault, login("Alpha", "https://alpha.example", "a"))
        .unwrap();
    bob.set_time_ms(2_000);
    let beta = bob
        .put_item(vault, login("Beta", "https://beta.example", "b"))
        .unwrap();
    sync(&mut alice, &mut bob);

    alice.set_time_ms(3_000);
    let mut alpha_edit = login("Alpha", "https://alpha.example", "a1");
    alpha_edit.id = Some(alpha.id);
    alice.put_item(vault, alpha_edit).unwrap();
    bob.set_time_ms(4_000);
    let mut alpha_edit = login("Alpha Bob", "https://alpha.example", "a2");
    alpha_edit.id = Some(alpha.id);
    bob.put_item(vault, alpha_edit).unwrap();
    let report = {
        let marks = alice.watermarks().unwrap();
        let bundle = bob.export_ops_since(&[vault], &marks).unwrap();
        alice.apply_remote_ops(&bundle).unwrap()
    };
    sync(&mut alice, &mut bob);

    assert!(!report.conflicts.is_empty());
    let alice_items = alice.list_items(vault).unwrap();
    let bob_items = bob.list_items(vault).unwrap();
    assert_eq!(alice_items.len(), 2);
    assert_eq!(bob_items.len(), 2);
    let alice_alpha = alice.get_item(alpha.id).unwrap();
    let bob_alpha = bob.get_item(alpha.id).unwrap();
    assert_eq!(alice_alpha.title, "Alpha Bob");
    assert_eq!(bob_alpha.title, "Alpha Bob");
    assert_eq!(alice_alpha.password.as_str(), bob_alpha.password.as_str());
    assert_eq!(alice.get_item(beta.id).unwrap().title, "Beta");
    let again = alice
        .apply_remote_ops(
            &bob.export_ops_since(&[vault], &alice.watermarks().unwrap())
                .unwrap(),
        )
        .unwrap();
    assert_eq!(again.applied_ops, 0);
    assert!(again.conflicts.is_empty());
}

#[test]
fn imports_1password_csv_and_searches_domain() {
    let (_dir, mut store) = fresh("vault.db");
    let vault = store
        .create_vault("Personnel", VaultKind::Personal)
        .unwrap();
    let csv = "\
Title,Url,Username,Password,Notes,OTPAuth,Type
GitHub,https://www.github.com/login,alice,s3cret,note,otpauth://totp/GitHub:alice?secret=JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP&issuer=GitHub,Login
";
    assert_eq!(store.import_1password_csv(vault, csv).unwrap(), 1);
    let found = store.search_by_domain("https://gist.github.com").unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].username, "alice");
    let code = totp_now(found[0].totp_uri.as_ref().unwrap()).unwrap();
    assert_eq!(code.code.len(), 6);
    assert!(code.seconds_remaining <= 30);

    // 80-bit (16-char Base32) secrets are widely emitted by real services.
    let short_code = totp_now("otpauth://totp/Example:alice?secret=JBSWY3DPEHPK3PXP&issuer=Example")
        .expect("80-bit TOTP secret must be accepted");
    assert_eq!(short_code.code.len(), 6);
}

#[test]
fn backup_roundtrip_uses_the_master_password() {
    let (dir, mut store) = fresh("vault.db");
    let vault = store
        .create_vault("Personnel", VaultKind::Personal)
        .unwrap();
    store
        .put_item(vault, login("Mail", "https://mail.example", "secret"))
        .unwrap();
    let backup = store.export_backup("backup-phrase").unwrap();
    assert!(Store::restore_backup(&dir.path().join("other.db"), "nope-nope", &backup).is_err());
    Store::restore_backup(&dir.path().join("other.db"), "backup-phrase", &backup).unwrap();
    let restored = Store::open(&dir.path().join("other.db"), "correct-horse").unwrap();
    assert_eq!(
        restored.list_items(vault).unwrap()[0].password.as_str(),
        "secret"
    );
}

#[test]
fn password_generator_covers_requested_classes() {
    let password = generate_password(PasswordOptions {
        length: 24,
        lower: true,
        upper: true,
        digits: true,
        symbols: true,
    })
    .unwrap();
    assert_eq!(password.len(), 24);
    assert!(password.chars().any(|char| char.is_ascii_lowercase()));
    assert!(password.chars().any(|char| char.is_ascii_uppercase()));
    assert!(password.chars().any(|char| char.is_ascii_digit()));
    assert!(password.chars().any(|char| "!@#$%^&*-_=+?".contains(char)));
}

#[test]
fn readonly_cannot_write_and_last_owner_stays() {
    let (_dir, mut alice) = fresh("alice.db");
    let (_bob_dir, bob) = fresh("bob.db");
    let vault = alice.create_vault("Famille", VaultKind::Shared).unwrap();
    let bob_id = bob.identity().unwrap();
    alice.invite(vault, &bob_id, Role::ReadOnly).unwrap();
    let bundle = alice.export_ops_since(&[vault], &[]).unwrap();
    let mut bob = bob;
    bob.apply_remote_ops(&bundle).unwrap();
    let csv = "name,url,username,password,note\nDemo,https://example.com,demo,demo,Test\n";
    assert!(matches!(bob.import_csv_smart(vault, csv), Err(Error::AccessDenied)));
    assert!(bob.list_items(vault).unwrap().is_empty());
    assert!(matches!(
        bob.put_item(vault, login("X", "https://x.example", "no"))
            .unwrap_err(),
        Error::AccessDenied
    ));
    assert!(matches!(
        bob.invite(vault, &alice.identity().unwrap(), Role::Editor)
            .unwrap_err(),
        Error::AccessDenied
    ));
    assert!(matches!(
        alice
            .revoke(vault, &alice.identity().unwrap().ed25519)
            .unwrap_err(),
        Error::LastOwner
    ));
}

#[test]
fn default_kdf_matches_the_spec() {
    let params = KdfParams::default();
    assert_eq!(params.memory_kib, 64 * 1024);
    assert_eq!(params.iterations, 3);
    assert_eq!(params.parallelism, 4);
    params.validate().unwrap();
}

#[test]
fn file_invite_delivers_then_revoke_hides() {
    let (_alice_dir, mut alice) = fresh("alice.db");
    let (_bob_dir, mut bob) = fresh("bob.db");
    let (_carol_dir, mut carol) = fresh("carol.db");
    let vault = alice.create_vault("Cliente", VaultKind::Shared).unwrap();
    let bob_id = bob.identity().unwrap();
    alice.invite(vault, &bob_id, Role::ReadOnly).unwrap();
    alice
        .set_member_label(vault, &bob_id.ed25519, "Cliente@Example.com")
        .unwrap();
    let bundle = alice.share_bundle(vault, &bob_id.ed25519).unwrap();
    assert!(bundle.ops.is_empty());
    assert!(matches!(
        carol.accept_share_bundle(&bundle).unwrap_err(),
        Error::AccessDenied
    ));
    bob.accept_share_bundle(&bundle).unwrap();
    let mine = bob
        .list_members(vault)
        .unwrap()
        .into_iter()
        .find(|member| member.ed25519 == bob_id.ed25519)
        .unwrap();
    assert_eq!(mine.label, "cliente@example.com");
    assert_eq!(mine.role, Role::ReadOnly);
    let item = alice
        .put_item(vault, login("Portail", "https://portail.example", "secret"))
        .unwrap();
    sync(&mut alice, &mut bob);
    assert_eq!(bob.get_item(item.id).unwrap().password.as_str(), "secret");
    alice.revoke(vault, &bob_id.ed25519).unwrap();
    sync(&mut alice, &mut bob);
    assert!(bob.list_vaults().unwrap().is_empty());
    assert!(matches!(
        bob.get_item(item.id).unwrap_err(),
        Error::NoVaultKey
    ));
    bob.accept_share_bundle(&bundle).unwrap();
    assert!(bob.list_vaults().unwrap().is_empty());
}

#[test]
fn invalid_email_is_rejected() {
    let (_dir, mut alice) = fresh("alice.db");
    let (_bob_dir, bob) = fresh("bob.db");
    let vault = alice.create_vault("Cliente", VaultKind::Shared).unwrap();
    let bob_id = bob.identity().unwrap();
    alice.invite(vault, &bob_id, Role::ReadOnly).unwrap();
    let err = alice
        .set_member_label(vault, &bob_id.ed25519, "pas un email")
        .unwrap_err();
    assert!(matches!(err, Error::Message(_)));
}

#[test]
fn rfc6238_sha1_vector() {
    let code = crate::totp::totp_at("12345678901234567890", 8, 59).unwrap();
    assert_eq!(code, "94287082");
}

#[test]
fn ensure_personal_vault_is_idempotent_and_cannot_be_deleted() {
    let (_dir, mut store) = fresh("personal.db");
    let first = store.ensure_personal_vault().unwrap();
    let second = store.ensure_personal_vault().unwrap();
    assert_eq!(first, second);
    let dup = store
        .create_vault("Autre perso", VaultKind::Personal)
        .unwrap_err();
    assert!(matches!(dup, Error::Message(_)));
    let vaults = store.list_vaults().unwrap();
    assert_eq!(vaults.len(), 1);
    assert_eq!(vaults[0].name, "Personnel");
    assert_eq!(vaults[0].kind, VaultKind::Personal);
    let err = store.delete_vault(first).unwrap_err();
    assert!(matches!(err, Error::Message(_)));
    assert_eq!(store.list_vaults().unwrap().len(), 1);
}

#[test]
fn delete_vault_requires_no_other_members_and_replicates_over_sync() {
    let (_alice_dir, mut alice) = fresh("alice-del.db");
    let (_bob_dir, mut bob) = fresh("bob-del.db");
    let vault = alice.create_vault("Temporaire", VaultKind::Shared).unwrap();
    let bob_id = bob.identity().unwrap();
    alice.invite(vault, &bob_id, Role::Editor).unwrap();
    let item = alice
        .put_item(vault, login("Site", "https://site.example", "secret"))
        .unwrap();
    sync(&mut alice, &mut bob);
    assert_eq!(bob.list_vaults().unwrap().len(), 1);

    // Cannot delete while another active member remains.
    assert!(matches!(
        alice.delete_vault(vault).unwrap_err(),
        Error::Message(_)
    ));

    // After revoking the other member, deletion succeeds and propagates without resurrection.
    alice.revoke(vault, &bob_id.ed25519).unwrap();
    alice.delete_vault(vault).unwrap();
    assert!(alice.list_vaults().unwrap().is_empty());
    assert!(matches!(
        alice.get_item(item.id).unwrap_err(),
        Error::ItemNotFound
    ));
    sync(&mut alice, &mut bob);
    assert!(bob.list_vaults().unwrap().is_empty());
    assert!(alice.list_vaults().unwrap().is_empty());
}

#[test]
fn shared_vault_can_be_deleted_and_personal_stays_first() {
    let (_dir, mut store) = fresh("delete.db");
    let shared = store.create_vault("AAA Équipe", VaultKind::Shared).unwrap();
    let personal = store.ensure_personal_vault().unwrap();
    let vaults = store.list_vaults().unwrap();
    assert_eq!(vaults[0].id, personal);
    assert_eq!(vaults[1].id, shared);
    store
        .put_item(shared, login("Portail", "https://portail.example", "pw"))
        .unwrap();
    store.delete_vault(shared).unwrap();
    let after = store.list_vaults().unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].id, personal);
}

#[test]
fn list_all_items_and_favorites_work_across_vaults() {
    let (_dir, mut store) = fresh("all.db");
    let personal = store.ensure_personal_vault().unwrap();
    let shared = store.create_vault("Projet", VaultKind::Shared).unwrap();
    let first = store
        .put_item(personal, login("Zeta", "https://zeta.example", "1"))
        .unwrap();
    let second = store
        .put_item(shared, login("Alpha", "https://alpha.example", "2"))
        .unwrap();
    let updated = store.set_favorite(first.id, true).unwrap();
    assert!(updated.favorite);
    let all = store.list_all_items().unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].id, second.id);
    assert_eq!(all[1].id, first.id);
    assert!(all[1].favorite);
}

#[test]
fn rich_categories_custom_fields_and_tags_roundtrip() {
    let (_dir, mut store) = fresh("rich.db");
    let personal = store.ensure_personal_vault().unwrap();
    let saved = store
        .put_item(
            personal,
            ItemDraft {
                id: None,
                kind: ItemKind::Card,
                title: "Carte Principale".into(),
                urls: Vec::new(),
                username: String::new(),
                password: Zeroizing::new(String::new()),
                totp_uri: None,
                notes: Zeroizing::new("Usage quotidien".into()),
                custom_fields: vec![crate::CustomField {
                    name: "Code PIN".into(),
                    value: Zeroizing::new("1234".into()),
                    kind: "password".into(),
                    section: "Détails complémentaires".into(),
                }],
                tags: vec!["Banque".into(), " banque ".into(), "Perso".into()],
                favorite: true,
                attachments: Vec::new(),
                passkeys: Vec::new(),
            },
        )
        .unwrap();
    let loaded = store.get_item(saved.id).unwrap();
    assert_eq!(loaded.kind, ItemKind::Card);
    assert_eq!(loaded.tags, vec!["Banque", "Perso"]);
    assert_eq!(loaded.custom_fields.len(), 1);
    assert_eq!(loaded.custom_fields[0].kind, "password");
    assert_eq!(loaded.custom_fields[0].section, "Détails complémentaires");
    assert_eq!(loaded.custom_fields[0].value.as_str(), "1234");
}

#[test]
fn archive_restore_purge_and_expiry_work() {
    let (_dir, mut store) = fresh("archive-trash.db");
    store.set_time_ms(1_000_000);
    let personal = store.ensure_personal_vault().unwrap();
    let kept = store.put_item(personal, login("Actif", "https://a.test", "pw-1")).unwrap();
    let old = store.put_item(personal, login("Ancien", "https://b.test", "pw-2")).unwrap();
    let gone = store.put_item(personal, login("Supprimé", "https://c.test", "pw-3")).unwrap();

    store.archive_item(old.id, true).unwrap();
    assert_eq!(store.list_all_items().unwrap().len(), 2);
    assert_eq!(store.list_archived_items().unwrap().len(), 1);
    assert_eq!(store.list_archived_items().unwrap()[0].id, old.id);

    store.archive_item(old.id, false).unwrap();
    assert!(store.list_archived_items().unwrap().is_empty());
    assert_eq!(store.list_all_items().unwrap().len(), 3);

    store.delete_item(gone.id).unwrap();
    assert!(store.get_item(gone.id).is_err());
    assert_eq!(store.list_deleted_items().unwrap().len(), 1);
    assert_eq!(store.get_item_any(gone.id).unwrap().title, "Supprimé");

    store.restore_item(gone.id).unwrap();
    assert!(store.list_deleted_items().unwrap().is_empty());
    assert_eq!(store.get_item(gone.id).unwrap().title, "Supprimé");

    store.delete_item(gone.id).unwrap();
    store.set_time_ms(1_000_000 + 31 * 86_400 * 1_000);
    let expired = store.purge_expired_trash(30 * 86_400).unwrap();
    assert_eq!(expired, 1);
    assert!(store.list_deleted_items().unwrap().is_empty());
    assert!(store.get_item_any(gone.id).is_err());
    assert_eq!(store.get_item(kept.id).unwrap().title, "Actif");
}

#[test]
fn recovery_code_resets_master_password_and_preserves_data() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("recovery.db");
    let mut store = Store::create(&path, "mot-de-passe-initial", &KdfParams::testing()).unwrap();
    let personal = store.ensure_personal_vault().unwrap();
    let item = store
        .put_item(personal, login("Banque", "https://banque.test", "secret-99"))
        .unwrap();

    assert!(store.verify_master_password("mot-de-passe-initial").unwrap());
    assert!(!store.verify_master_password("mauvais").unwrap());
    assert!(store.has_recovery_code().unwrap().is_none());
    assert!(!Store::has_recovery_code_on_disk(&path));

    let code = store.create_recovery_code().unwrap();
    assert!(code.starts_with("LV-"));
    assert!(store.has_recovery_code().unwrap().is_some());
    assert!(Store::has_recovery_code_on_disk(&path));
    drop(store);

    assert!(Store::recover_with_code(&path, "LV-AAAA-BBBB-CCCC-DDDD-EEEE-FFFF-GGGG-HHHH", "nouveau-mot-de-passe").is_err());

    let recovered =
        Store::recover_with_code(&path, &code.to_lowercase(), "nouveau-mot-de-passe").unwrap();
    assert_eq!(recovered.get_item(item.id).unwrap().password.as_str(), "secret-99");
    drop(recovered);

    assert!(Store::open(&path, "mot-de-passe-initial").is_err());
    let mut reopened = Store::open(&path, "nouveau-mot-de-passe").unwrap();
    assert_eq!(reopened.get_item(item.id).unwrap().password.as_str(), "secret-99");

    reopened.revoke_recovery_code().unwrap();
    assert!(reopened.has_recovery_code().unwrap().is_none());
    assert!(!Store::has_recovery_code_on_disk(&path));
}

#[test]
fn change_master_password_rekeys_identity_and_preserves_data_and_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rekey.db");
    let mut store = Store::create(&path, "InitialPass!2026", &KdfParams::testing()).unwrap();
    let personal = store.ensure_personal_vault().unwrap();
    let item = store
        .put_item(personal, login("Banque", "https://banque.test", "secret-42"))
        .unwrap();
    let code = store.create_recovery_code().unwrap();

    // Reject wrong current password and too-short new password
    assert!(matches!(
        store.change_master_password("WrongPass!2026", "NewStrongPass!2026"),
        Err(Error::BadPassword)
    ));
    assert!(matches!(
        store.change_master_password("InitialPass!2026", "short"),
        Err(Error::ShortPassword)
    ));

    // Change master password cleanly
    store
        .change_master_password("InitialPass!2026", "NewStrongPass!2026")
        .unwrap();
    assert!(store.verify_master_password("NewStrongPass!2026").unwrap());
    assert!(!store.verify_master_password("InitialPass!2026").unwrap());
    assert!(store.has_recovery_code().unwrap().is_some());
    drop(store);

    // Old password fails, new password opens and reads existing data
    assert!(Store::open(&path, "InitialPass!2026").is_err());
    let reopened = Store::open(&path, "NewStrongPass!2026").unwrap();
    assert_eq!(reopened.get_item(item.id).unwrap().password.as_str(), "secret-42");
    drop(reopened);

    // Existing recovery code remains valid after changing master password
    let recovered = Store::recover_with_code(&path, &code, "RecoveredPass!2026").unwrap();
    assert_eq!(recovered.get_item(item.id).unwrap().password.as_str(), "secret-42");
}

fn make_test_1pux(attributes: &str, data: &str) -> Vec<u8> {
    use std::io::{Cursor, Write};
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        writer.start_file("export.attributes", options).unwrap();
        writer.write_all(attributes.as_bytes()).unwrap();
        writer.start_file("export.data", options).unwrap();
        writer.write_all(data.as_bytes()).unwrap();
        writer.finish().unwrap();
    }
    cursor.into_inner()
}

#[test]
fn import_1pux_preserves_vaults_categories_fields_tags_favorites_and_archived() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::create(
        &dir.path().join("1pux.db"),
        "mot-de-passe-long",
        &KdfParams::testing(),
    )
    .unwrap();
    let personal = store.ensure_personal_vault().unwrap();

    let export_data = r#"{
      "accounts": [{
        "attrs": { "accountName": "Compte Test", "email": "alice@example.com" },
        "vaults": [
          {
            "attrs": { "uuid": "v1", "name": "Personal", "type": "P" },
            "items": [
              {
                "uuid": "i1",
                "favIndex": 1,
                "state": "active",
                "categoryUuid": "001",
                "overview": {
                  "title": "MonApp",
                  "url": "https://monapp.test/",
                  "urls": [
                    { "label": "site", "url": "https://monapp.test/" },
                    { "label": "admin", "url": "https://admin.monapp.test/" }
                  ],
                  "tags": ["Travail", "Principal", "travail"]
                },
                "details": {
                  "loginFields": [
                    { "value": "alice@example.com", "designation": "username", "fieldType": "E" },
                    { "value": "s3cr3t-pass", "designation": "password", "fieldType": "P" },
                    { "value": "✓", "name": "remember", "fieldType": "C" },
                    { "value": "4821", "name": "PIN", "fieldType": "P" }
                  ],
                  "notesPlain": "Note en **markdown**",
                  "sections": [
                    {
                      "title": "Sécurité",
                      "fields": [
                        { "id": "totp_1", "title": "2FA", "value": { "totp": "JBSWY3DPEHPK3PXP" } },
                        { "id": "q1", "title": "Code secours", "value": { "concealed": "998877" } }
                      ]
                    }
                  ]
                }
              },
              {
                "uuid": "i2",
                "favIndex": 0,
                "state": "active",
                "categoryUuid": "002",
                "overview": { "title": "Carte Pro", "tags": ["Banque"] },
                "details": {
                  "sections": [
                    {
                      "title": "",
                      "fields": [
                        { "id": "cardholder", "title": "cardholder", "value": { "string": "Alice Exemple" } },
                        { "id": "ccnum", "title": "number", "value": { "creditCardNumber": "4111 1111 1111 1111" } },
                        { "id": "cvv", "title": "verification number", "value": { "concealed": "123" } },
                        { "id": "expiry", "title": "expiry date", "value": { "monthYear": 202804 } }
                      ]
                    }
                  ]
                }
              },
              {
                "uuid": "i3",
                "favIndex": 0,
                "state": "archived",
                "categoryUuid": "005",
                "overview": { "title": "Ancien mot de passe" },
                "details": { "password": "old-password-42" }
              },
              {
                "uuid": "i4",
                "favIndex": 0,
                "state": "trashed",
                "categoryUuid": "001",
                "overview": { "title": "Supprimé dans 1P" },
                "details": {}
              }
            ]
          },
          {
            "attrs": { "uuid": "v2", "name": "Infrastructure", "type": "U" },
            "items": [
              {
                "uuid": "i5",
                "favIndex": 0,
                "state": "active",
                "categoryUuid": "109",
                "overview": { "title": "Wi-Fi Bureau" },
                "details": {
                  "sections": [
                    {
                      "title": "",
                      "fields": [
                        { "id": "network_name", "title": "network name", "value": { "string": "Bureau-5G" } },
                        { "id": "wireless_password", "title": "wireless password", "value": { "concealed": "wifi-pass" } },
                        { "id": "wireless_security", "title": "security", "value": { "menu": "WPA3" } }
                      ]
                    }
                  ]
                }
              },
              {
                "uuid": "i6",
                "favIndex": 0,
                "state": "active",
                "categoryUuid": "114",
                "overview": { "title": "Clé Déploiement" },
                "details": {
                  "sections": [
                    {
                      "title": "",
                      "fields": [
                        {
                          "id": "private_key",
                          "title": "private key",
                          "value": {
                            "sshKey": {
                              "privateKey": "-----BEGIN OPENSSH PRIVATE KEY-----",
                              "metadata": {
                                "publicKey": "ssh-ed25519 AAAA",
                                "fingerprint": "SHA256:abc"
                              }
                            }
                          }
                        }
                      ]
                    }
                  ]
                }
              },
              {
                "uuid": "i7",
                "favIndex": 0,
                "state": "active",
                "categoryUuid": "006",
                "overview": { "title": "Contrat PDF" },
                "details": {
                  "documentAttributes": { "fileName": "contrat.pdf", "documentId": "doc123" }
                }
              }
            ]
          }
        ]
      }]
    }"#;

    let bytes = make_test_1pux(r#"{"version":3,"description":"1Password Unencrypted Export"}"#, export_data);

    let preview = preview_1password_1pux_bytes(&bytes).unwrap();
    assert_eq!(preview.account_name, "Compte Test");
    assert_eq!(preview.vaults.len(), 2);
    assert_eq!(preview.total_items, 6);
    assert_eq!(preview.total_archived, 1);
    assert_eq!(preview.skipped_trashed, 1);
    assert_eq!(preview.attachments_skipped, vec!["Contrat PDF"]);

    let report = store
        .import_1password_1pux_bytes(&bytes, OnePuxImportMode::PreserveVaults)
        .unwrap();
    assert_eq!(report.imported, 6);
    assert_eq!(report.archived, 1);
    assert_eq!(report.vaults_created, vec!["Infrastructure"]);
    assert_eq!(report.skipped_trashed, 1);
    assert_eq!(report.attachments_skipped, vec!["Contrat PDF"]);

    let personal_items = store.list_items(personal).unwrap();
    assert_eq!(personal_items.len(), 2);
    let login_item = personal_items.iter().find(|it| it.title == "MonApp").unwrap();
    assert_eq!(login_item.kind, ItemKind::Login);
    assert!(login_item.favorite);
    assert_eq!(login_item.username, "alice@example.com");
    assert_eq!(login_item.password.as_str(), "s3cr3t-pass");
    assert_eq!(login_item.urls, vec!["https://monapp.test/", "https://admin.monapp.test/"]);
    assert_eq!(login_item.tags, vec!["Travail", "Principal"]);
    assert!(login_item.totp_uri.as_deref().unwrap().starts_with("otpauth://totp/"));
    assert_eq!(login_item.notes.as_str(), "Note en **markdown**");
    assert!(login_item.custom_fields.iter().any(|f| f.name == "PIN" && f.kind == "password" && f.value.as_str() == "4821"));
    assert!(login_item.custom_fields.iter().any(|f| f.name == "Code secours" && f.section == "Sécurité" && f.kind == "password"));

    let card = personal_items.iter().find(|it| it.title == "Carte Pro").unwrap();
    assert_eq!(card.kind, ItemKind::Card);
    assert!(card.custom_fields.iter().any(|f| f.name == "Numéro" && f.value.as_str() == "4111 1111 1111 1111"));
    assert!(card.custom_fields.iter().any(|f| f.name == "Date d'expiration" && f.value.as_str() == "04 / 2028"));
    assert!(card.custom_fields.iter().any(|f| f.name == "N° de vérification" && f.kind == "password"));

    let archived = store.list_archived_items().unwrap();
    assert_eq!(archived.len(), 1);
    assert_eq!(archived[0].title, "Ancien mot de passe");
    assert_eq!(archived[0].password.as_str(), "old-password-42");

    let infra = store
        .list_vaults()
        .unwrap()
        .into_iter()
        .find(|v| v.name == "Infrastructure")
        .unwrap();
    let infra_items = store.list_items(infra.id).unwrap();
    assert_eq!(infra_items.len(), 3);
    let wifi = infra_items.iter().find(|it| it.title == "Wi-Fi Bureau").unwrap();
    assert_eq!(wifi.kind, ItemKind::Wifi);
    assert!(wifi.custom_fields.iter().any(|f| f.name == "Nom du réseau (SSID)" && f.value.as_str() == "Bureau-5G"));
    assert!(wifi.custom_fields.iter().any(|f| f.name == "Mot de passe Wi-Fi" && f.kind == "password"));

    let ssh = infra_items.iter().find(|it| it.title == "Clé Déploiement").unwrap();
    assert_eq!(ssh.kind, ItemKind::Ssh);
    assert!(ssh.custom_fields.iter().any(|f| f.name == "Clé publique" && f.value.as_str() == "ssh-ed25519 AAAA"));
    assert!(ssh.custom_fields.iter().any(|f| f.name == "Clé privée" && f.kind == "password"));
}

#[test]
fn import_1pux_single_vault_and_error_cases() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::create(
        &dir.path().join("single.db"),
        "mot-de-passe-long",
        &KdfParams::testing(),
    )
    .unwrap();
    let target = store.create_vault("Importé", VaultKind::Shared).unwrap();

    let export_data = r#"{
      "accounts": [{
        "vaults": [{
          "attrs": { "name": "Autre", "type": "U" },
          "items": [{
            "state": "active",
            "categoryUuid": "115",
            "overview": { "title": "Portefeuille" },
            "details": {
              "sections": [{
                "title": "Dates",
                "fields": [
                  { "id": "d1", "title": "Créé", "value": { "date": 1796774400 } }
                ]
              }]
            }
          }]
        }]
      }]
    }"#;
    let bytes = make_test_1pux(r#"{"version":3}"#, export_data);
    let report = store
        .import_1password_1pux_bytes(&bytes, OnePuxImportMode::SingleVault(target))
        .unwrap();
    assert_eq!(report.imported, 1);
    assert!(report.vaults_created.is_empty());
    let items = store.list_items(target).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].kind, ItemKind::SecureNote);
    assert_eq!(items[0].custom_fields[0].value.as_str(), "2026-12-09");

    assert_eq!(crate::import_1pux::civil_from_days(0), (1970, 1, 1));
    assert_eq!(crate::import_1pux::civil_from_days(-1), (1969, 12, 31));
    assert_eq!(crate::import_1pux::civil_from_days(11_016), (2000, 2, 29));

    let bad_version = make_test_1pux(r#"{"version":99}"#, r#"{"accounts":[]}"#);
    assert!(preview_1password_1pux_bytes(&bad_version).is_err());
    assert!(preview_1password_1pux_bytes(b"not a zip archive").is_err());
}

#[test]
fn enroll_own_device_adds_owner_to_all_owned_vaults_idempotently() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Store::create(
        &dir.path().join("mac.db"),
        "mot-de-passe-long",
        &KdfParams::testing(),
    )
    .unwrap();
    let personal = mac.ensure_personal_vault().unwrap();
    let work = mac.create_vault("Travail", VaultKind::Shared).unwrap();

    let iphone = Store::create(
        &dir.path().join("iphone.db"),
        "mot-de-passe-iphone",
        &KdfParams::testing(),
    )
    .unwrap();
    let iphone_id = iphone.identity().unwrap();

    assert_eq!(mac.enroll_own_device(&iphone_id).unwrap(), 2);
    assert_eq!(mac.enroll_own_device(&iphone_id).unwrap(), 0);

    let vaults = mac.vaults_for_member(&iphone_id.x25519).unwrap();
    assert!(vaults.contains(&personal));
    assert!(vaults.contains(&work));
}

#[test]
fn personal_vault_cannot_be_shared_externally() {
    let (_alice_dir, mut alice) = fresh("alice-personal.db");
    let (_bob_dir, bob) = fresh("bob-personal.db");
    let personal = alice.ensure_personal_vault().unwrap();
    let bob_id = bob.identity().unwrap();
    let err = alice.invite(personal, &bob_id, Role::Editor).unwrap_err();
    assert!(matches!(err, Error::Message(_)));
}

#[test]
fn autofill_role_is_non_writable_non_revealable_and_revocable() {
    let (_alice_dir, mut alice) = fresh("alice.db");
    let (_bob_dir, mut bob) = fresh("bob.db");
    let vault = alice.create_vault("Poste Équipe", VaultKind::Shared).unwrap();
    let bob_id = bob.identity().unwrap();
    alice.invite(vault, &bob_id, Role::Autofill).unwrap();
    let saved = alice
        .put_item(vault, login("Portail", "https://portal.example", "s3cr3t"))
        .unwrap();
    sync(&mut alice, &mut bob);

    let role = bob.vault_role(vault).unwrap();
    assert_eq!(role, Role::Autofill);
    assert!(!role.can_write());
    assert!(!role.can_reveal_secret());
    assert!(matches!(
        bob.put_item(vault, login("Tentative", "https://x.example", "nope"))
            .unwrap_err(),
        Error::AccessDenied
    ));

    alice.revoke(vault, &bob_id.ed25519).unwrap();
    sync(&mut alice, &mut bob);
    assert!(matches!(
        bob.get_item(saved.id).unwrap_err(),
        Error::NoVaultKey
    ));
    assert!(bob.list_vaults().unwrap().is_empty());
}

#[test]
fn attachments_roundtrip_preserve_on_edit_and_sync() {
    let (_alice_dir, mut alice) = fresh("alice-att.db");
    let (_bob_dir, mut bob) = fresh("bob-att.db");
    let vault = alice.create_vault("Équipe", VaultKind::Shared).unwrap();
    let bob_id = bob.identity().unwrap();
    alice.invite(vault, &bob_id, Role::Editor).unwrap();

    let item = alice
        .put_item(vault, login("Serveur", "https://srv.example", "pass-1"))
        .unwrap();
    let raw_bytes = b"PRIVATE-KEY-CONTENT-123456\nline2".to_vec();
    let att = crate::Attachment::from_bytes("server.pem", None, &raw_bytes).unwrap();
    assert_eq!(att.mime, "application/x-pem-file");
    let att_id = att.id;

    let with_att = alice.add_attachment(item.id, att).unwrap();
    assert_eq!(with_att.attachments.len(), 1);
    assert_eq!(with_att.attachments[0].decode_bytes().unwrap().as_slice(), raw_bytes.as_slice());

    // Updating the item without passing attachments preserves existing ones
    let mut updated_draft = login("Serveur Renommé", "https://srv.example", "pass-2");
    updated_draft.id = Some(item.id);
    let updated = alice.put_item(vault, updated_draft).unwrap();
    assert_eq!(updated.attachments.len(), 1);
    assert_eq!(updated.attachments[0].id, att_id);

    // Syncing replicates encrypted attachments to Bob
    sync(&mut alice, &mut bob);
    let bob_item = bob.get_item(item.id).unwrap();
    assert_eq!(bob_item.attachments.len(), 1);
    assert_eq!(bob_item.attachments[0].name, "server.pem");
    assert_eq!(bob_item.attachments[0].decode_bytes().unwrap().as_slice(), raw_bytes.as_slice());

    // Removing the attachment removes it cleanly
    let removed = alice.remove_attachment(item.id, att_id).unwrap();
    assert!(removed.attachments.is_empty());
}

#[test]
fn import_1pux_attachments_and_attach_only_mode() {
    use std::io::Write;

    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut cursor);
        let opts = zip::write::SimpleFileOptions::default();
        zip.start_file("export.attributes", opts).unwrap();
        zip.write_all(br#"{"version":3}"#).unwrap();

        let data_json = r#"{
          "accounts": [{
            "attrs": { "name": "Demo Account" },
            "vaults": [{
              "attrs": { "uuid": "v1", "name": "Personnel", "type": "P" },
              "items": [
                {
                  "uuid": "item-doc",
                  "state": "active",
                  "categoryUuid": "006",
                  "overview": { "title": "Certificat CI" },
                  "details": {
                    "documentAttributes": {
                      "fileName": "cert.p12",
                      "documentId": "doc42",
                      "decryptedSize": 9
                    }
                  }
                },
                {
                  "uuid": "item-login",
                  "state": "active",
                  "categoryUuid": "001",
                  "overview": { "title": "Service Backup" },
                  "details": {
                    "loginFields": [
                      { "designation": "username", "value": "ops@example.com" },
                      { "designation": "password", "value": "pw-123" }
                    ],
                    "sections": [{
                      "title": "Fichiers",
                      "fields": [{
                        "id": "f1",
                        "title": "Codes secours",
                        "value": {
                          "file": {
                            "fileName": "recovery.txt",
                            "documentId": "doc99",
                            "decryptedSize": 13
                          }
                        }
                      }]
                    }]
                  }
                }
              ]
            }]
          }]
        }"#;
        zip.start_file("export.data", opts).unwrap();
        zip.write_all(data_json.as_bytes()).unwrap();

        zip.start_file("files/doc42__cert.p12", opts).unwrap();
        zip.write_all(b"P12-BYTES").unwrap();

        zip.start_file("files/doc99__recovery.txt", opts).unwrap();
        zip.write_all(b"CODE-A\nCODE-B").unwrap();

        zip.finish().unwrap();
    }
    let bytes = cursor.into_inner();

    let preview = preview_1password_1pux_bytes(&bytes).unwrap();
    assert_eq!(preview.attachments_count, 2);
    assert!(preview.attachments_skipped.is_empty());

    // First import: normal PreserveVaults imports items + attachments
    let (_dir1, mut store1) = fresh("att-1pux-full.db");
    let personal1 = store1.ensure_personal_vault().unwrap();
    let rep1 = store1
        .import_1password_1pux_bytes(&bytes, OnePuxImportMode::PreserveVaults)
        .unwrap();
    assert_eq!(rep1.imported, 2);
    assert_eq!(rep1.attachments_imported, 2);
    let items1 = store1.list_items(personal1).unwrap();
    let cert = items1.iter().find(|it| it.title == "Certificat CI").unwrap();
    assert_eq!(cert.attachments.len(), 1);
    assert_eq!(cert.attachments[0].name, "cert.p12");
    assert_eq!(cert.attachments[0].decode_bytes().unwrap().as_slice(), b"P12-BYTES");

    // Attach-only must not leak a private attachment into a shared namesake or create a missing record.
    let (_isolated, mut scoped) = fresh("scoped-1pux.db");
    let private = scoped.ensure_personal_vault().unwrap();
    let shared = scoped.create_vault("Other", VaultKind::Shared).unwrap();
    let namesake = scoped.put_item(shared, login("Certificat CI", "", "")).unwrap();
    let skipped = scoped.import_1password_1pux_bytes(&bytes, OnePuxImportMode::AttachOnly).unwrap();
    assert_eq!(skipped.items_updated + skipped.imported, 0);
    assert!(scoped.get_item(namesake.id).unwrap().attachments.is_empty());
    assert!(scoped.list_items(private).unwrap().is_empty());

    // Second scenario: items already exist WITHOUT attachments -> AttachOnly attaches without duplicating!
    let (_dir2, mut store2) = fresh("att-1pux-only.db");
    let personal2 = store2.ensure_personal_vault().unwrap();
    store2
        .put_item(personal2, login("Certificat CI", "", ""))
        .unwrap();
    store2
        .put_item(personal2, login("Service Backup", "", "pw-123"))
        .unwrap();

    let rep2 = store2
        .import_1password_1pux_bytes(&bytes, OnePuxImportMode::AttachOnly)
        .unwrap();
    assert_eq!(rep2.imported, 0);
    assert_eq!(rep2.items_updated, 2);
    assert_eq!(rep2.attachments_imported, 2);
    let items2 = store2.list_items(personal2).unwrap();
    assert_eq!(items2.len(), 2);
    let svc = items2.iter().find(|it| it.title == "Service Backup").unwrap();
    assert_eq!(svc.attachments.len(), 1);
    assert_eq!(svc.attachments[0].name, "recovery.txt");
    assert_eq!(svc.attachments[0].decode_bytes().unwrap().as_slice(), b"CODE-A\nCODE-B");

    // Running AttachOnly a second time is idempotent (no duplicate attachments)
    let rep3 = store2
        .import_1password_1pux_bytes(&bytes, OnePuxImportMode::AttachOnly)
        .unwrap();
    assert_eq!(rep3.items_updated, 0);
    assert_eq!(rep3.attachments_imported, 0);
}

#[test]
fn totp_now_handles_issuer_mismatch_lowercase_spaces_and_raw_secrets() {
    // 1. Issuer mismatch between path and query (frequent in Microsoft / 1Password exports)
    let mismatched = crate::totp_now(
        "otpauth://totp/Live:alice@example.com?secret=JBSWY3DPEHPK3PXP&issuer=Microsoft%20Account",
    )
    .unwrap();
    assert_eq!(mismatched.code.len(), 6);
    assert_eq!(mismatched.period, 30);

    // 2. Lowercase algorithm, lowercase secret with spaces & hyphens, no padding
    let messy = crate::totp_now(
        "otpauth://totp/Service Account:alice@example.com?secret=jbsw-y3dp ehpk 3pxp&algorithm=sha1&digits=6&period=30",
    )
    .unwrap();
    assert_eq!(messy.code, mismatched.code);

    // 3. Raw Base32 secret without otpauth:// scheme
    let raw = crate::totp_now("jbsw y3dp ehpk 3pxp").unwrap();
    assert_eq!(raw.code, mismatched.code);

    // 4. SHA-256 + 8 digits + 60s period
    let sha256 = crate::totp_now(
        "otpauth://totp/Demo:alice?secret=JBSWY3DPEHPK3PXP&algorithm=sha-256&digits=8&period=60",
    )
    .unwrap();
    assert_eq!(sha256.code.len(), 8);
    assert_eq!(sha256.period, 60);
}

#[test]
fn lvbk_v2_auto_backup_restores_with_master_password_and_recovery_code() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("orig.db");
    let mut store = Store::create(&db, "master-secret-99", &KdfParams::testing()).unwrap();
    let vault = store.ensure_personal_vault().unwrap();
    store
        .put_item(
            vault,
            login("MonApp", "https://app.example.com", "super-secret-value"),
        )
        .unwrap();
    let recovery_code = store.create_recovery_code().unwrap();

    let backup = store.export_auto_backup().unwrap();
    // Padded payload (256 KiB bucket) + header + AEAD tag
    assert!(backup.len() >= 256 * 1024);
    let info = Store::inspect_backup(&backup).unwrap();
    assert_eq!(info.version, 2);
    assert!(info.has_recovery_slot);

    // Wrong password must fail
    let bad_path = dir.path().join("bad.db");
    assert!(Store::restore_backup(&bad_path, "wrong-password-123", &backup).is_err());
    assert!(!bad_path.exists());

    // Restore with master password
    let restored_pw = dir.path().join("restored_pw.db");
    Store::restore_backup(&restored_pw, "master-secret-99", &backup).unwrap();
    let opened_pw = Store::open(&restored_pw, "master-secret-99").unwrap();
    let items_pw = opened_pw.list_all_items().unwrap();
    assert_eq!(items_pw.len(), 1);
    assert_eq!(items_pw[0].password.as_str(), "super-secret-value");
    assert!(opened_pw.has_recovery_code().unwrap().is_some());

    // Restore with Emergency Kit recovery code + new master password
    let restored_rec = dir.path().join("restored_rec.db");
    Store::restore_backup_with_recovery_code(
        &restored_rec,
        &recovery_code,
        "brand-new-master-42",
        &backup,
    )
    .unwrap();
    assert!(Store::open(&restored_rec, "master-secret-99").is_err());
    let opened_rec = Store::open(&restored_rec, "brand-new-master-42").unwrap();
    let items_rec = opened_rec.list_all_items().unwrap();
    assert_eq!(items_rec.len(), 1);
    assert_eq!(items_rec[0].password.as_str(), "super-secret-value");
}

#[test]
fn revoke_device_all_vaults_rotates_every_owned_vault() {
    let (_d1, mut alice) = fresh("alice.db");
    let (_d2, bob) = fresh("bob.db");
    let v1 = alice.ensure_personal_vault().unwrap();
    let v2 = alice.create_vault("Équipe", VaultKind::Shared).unwrap();
    alice.put_item(v1, login("A", "https://a.example", "p1")).unwrap();
    alice.put_item(v2, login("B", "https://b.example", "p2")).unwrap();

    let bob_id = bob.identity().unwrap();
    assert_eq!(alice.enroll_own_device(&bob_id).unwrap(), 2);
    // Cannot revoke self
    let alice_id = alice.identity().unwrap();
    assert!(alice.revoke_device_all_vaults(&alice_id.ed25519).is_err());
    // Revoke Bob across all owned vaults
    assert_eq!(alice.revoke_device_all_vaults(&bob_id.ed25519).unwrap(), 2);
    // Second call is a no-op (0 vaults rotated)
    assert_eq!(alice.revoke_device_all_vaults(&bob_id.ed25519).unwrap(), 0);
}

#[test]
fn hosts_match_handles_sibling_subdomains_equivalent_domains_and_multi_tenant_isolation() {
    use crate::model::{clean_login_url, hosts_match};

    // Sibling subdomains on the same registrable domain
    assert!(hosts_match(
        "https://business.facebook.com",
        "https://accountscenter.facebook.com/password"
    ));
    assert!(hosts_match(
        "https://www.facebook.com",
        "https://www.facebook.com/?crypted_string=abc123"
    ));
    // Equivalent SSO domain groups
    assert!(hosts_match("https://facebook.com", "https://messenger.com"));
    assert!(hosts_match("https://facebook.com", "https://meta.com/login"));
    assert!(hosts_match("https://x.com", "https://twitter.com"));
    assert!(hosts_match("https://apple.com", "https://icloud.com"));
    assert!(hosts_match("https://amazon.fr", "https://www.amazon.com"));
    // Multi-tenant hosting platforms MUST stay isolated
    assert!(!hosts_match("https://alice.github.io", "https://bob.github.io"));
    assert!(!hosts_match("https://app1.pages.dev", "https://app2.pages.dev"));
    assert!(!hosts_match("https://a.vercel.app", "https://b.vercel.app"));
    // Unrelated domains never match
    assert!(!hosts_match("https://facebook.com", "https://instagram.com"));
    assert!(!hosts_match("https://example.com", "https://example.org"));

    // Clean login URL strips volatile query tokens and fragments
    assert_eq!(
        clean_login_url("https://www.facebook.com/?crypted_string=AYhNI7IY#hash"),
        "https://www.facebook.com"
    );
}

#[test]
fn repeated_site_lookups_follow_local_and_external_changes_and_lock() {
    let (dir, mut store) = fresh("lookup.db");
    let vault = store.ensure_personal_vault().unwrap();
    let site = "https://service.example";
    assert!(store.search_by_domain(site).unwrap().is_empty());
    let first = store.put_item(vault, login("First", site, "")).unwrap();
    let lookup = || store.search_by_domain("https://www.service.example/login").unwrap();
    assert_eq!(lookup()[0].id, first.id);
    assert_eq!(lookup()[0].id, first.id);
    store.archive_item(first.id, true).unwrap();
    assert!(store.search_by_domain(site).unwrap().is_empty());

    let mut other = Store::open(&dir.path().join("lookup.db"), "correct-horse").unwrap();
    let second = other.put_item(vault, login("Second", site, "")).unwrap();
    assert_eq!(store.search_by_domain(site).unwrap()[0].id, second.id);
    let mut moved = login("Second", "https://different.test", "");
    moved.id = Some(second.id);
    other.put_item(vault, moved).unwrap();
    assert!(store.search_by_domain(site).unwrap().is_empty());
    assert_eq!(store.search_by_domain("different.test").unwrap().len(), 1);
    store.lock();
    assert!(matches!(store.search_by_domain("different.test"), Err(Error::Locked)));
}

#[test]
fn strict_host_match_limits_domain_lookup_to_exact_subdomain() {
    let (_d, mut store) = fresh("strict-host.db");
    let v = store.ensure_personal_vault().unwrap();

    let mut strict_item = login("Outil Admin", "https://admin.interne.example", "pw-admin");
    strict_item.custom_fields.push(crate::CustomField {
        name: "Correspondance stricte du sous-domaine".into(),
        value: Zeroizing::new("true".into()),
        kind: crate::model::STRICT_HOST_MATCH_KIND.into(),
        section: "Sécurité".into(),
    });
    store.put_item(v, strict_item).unwrap();
    store
        .put_item(v, login("Portail SSO", "https://sso.interne.example", "pw-sso"))
        .unwrap();

    // Visiting another sibling subdomain returns only the non-strict SSO entry
    let other = store.search_by_domain("https://crm.interne.example").unwrap();
    assert_eq!(other.len(), 1);
    assert_eq!(other[0].title, "Portail SSO");

    // Visiting the exact strict subdomain returns both
    let exact = store.search_by_domain("https://admin.interne.example/login").unwrap();
    assert_eq!(exact.len(), 2);
}

fn device_transfer(collection: &str) -> serde_json::Value {
    serde_json::json!({"exporter":"1Password","accounts":[{
        "id":"a", "collections":[{"title":collection, "items":[{"item":"sample"}]}],
        "items":[{"id":"sample","title":"Sample","scope":{"urls":["https://sample.example"]},
        "credentials":[
            {"type":"basic-auth","userName":{"value":"Sample@example"},"password":{"value":"incoming"}},
            {"type":"totp","secret":"JBSWY3DPEHPK3PXP","digits":6,"period":30},
            {"type":"passkey","rpId":"sample.example","credentialId":"sample-credential",
            "userName":"Sample@example","userHandle":"YWxpY2U","key":"YWJjZA"}
        ]}]
    }]})
}

#[test]
fn transfer_counts_a_repeated_key_across_two_source_items() {
    let (_dir, mut store) = fresh("repeated-key.db");
    store.ensure_personal_vault().unwrap();
    let mut payload = device_transfer("Personal");
    let account = &mut payload["accounts"][0];
    let mut copy = account["items"][0].clone();
    copy["id"] = serde_json::json!("copy");
    account["items"].as_array_mut().unwrap().push(copy);
    account["collections"][0]["items"].as_array_mut().unwrap().push(serde_json::json!({"item":"copy"}));
    for added in [1, 0] {
        let report = store.import_credential_exchange(&payload.to_string()).unwrap();
        assert_eq!((report.passkeys_count, report.passkeys_imported, report.passkeys_repeated), (2, added, 1));
        assert_eq!((report.passkeys_skipped, report.passkeys_deferred), (2 - added, 0));
        assert_eq!(store.list_all_items().unwrap().len(), 1);
    }
}

#[test]
fn transfer_counts_keys_independently_of_logins_and_preserves_every_outcome() {
    let (_dir, mut store) = fresh("key-counts.db");
    store.ensure_personal_vault().unwrap();
    let mut payload = device_transfer("Personal");
    let credentials = payload["accounts"][0]["items"][0]["credentials"].as_array_mut().unwrap();
    let mut second = credentials[2].clone();
    second["credentialId"] = serde_json::json!("another-id");
    credentials.push(second);
    credentials.push(credentials[2].clone());
    credentials.push(serde_json::json!({"type":"passkey"}));
    let raw = payload.to_string();
    assert_eq!(crate::preview_cxf_json(&raw).unwrap().passkeys_count, 4);
    for added in [2, 0] {
        let report = store.import_credential_exchange(&raw).unwrap();
        assert_eq!((report.passkeys_count, report.passkeys_imported, report.passkeys_repeated), (4, added, 1));
        assert_eq!((report.passkeys_skipped, report.passkeys_deferred), (3 - added, 1));
        assert_eq!(report.passkeys_count, report.passkeys_imported + report.passkeys_skipped
            + report.passkey_dates_repaired + report.passkeys_deferred);
    }
    let mut rejected = device_transfer("Unknown");
    rejected["accounts"][0]["items"][0]["credentials"] = payload["accounts"][0]["items"][0]["credentials"].clone();
    let report = store.import_credential_exchange(&rejected.to_string()).unwrap();
    assert_eq!((report.items_deferred, report.passkeys_vault_deferred, report.passkeys_deferred), (1, 2, 3));
}

#[test]
fn device_transfer_defers_archived_ambiguous_and_unknown_destinations() {
    let (_dir, mut store) = fresh("transfer-scope.db");
    let primary = store.ensure_personal_vault().unwrap();
    let other = store.create_vault("Other", VaultKind::Shared).unwrap();
    let create = || login("Sample", "https://sample.example", "");
    let other_item = store.put_item(other, create()).unwrap();
    let payload = device_transfer("Personal").to_string();
    for _ in 0..2 {
        assert_eq!(store.import_credential_exchange(&payload).unwrap().items_deferred, 1);
    }
    assert!(store.list_items(primary).unwrap().is_empty());
    assert!(store.get_item(other_item.id).unwrap().password.is_empty());
    let first = store.put_item(primary, create()).unwrap();
    store.archive_item(first.id, true).unwrap();
    assert_eq!(store.import_credential_exchange(&payload).unwrap().items_deferred, 1);
    assert_eq!(store.import_cxf_json(&payload, None).unwrap().items_created, 0);
    assert!(store.list_items(primary).unwrap().is_empty());
    assert!(store.get_item(first.id).unwrap().archived);
    store.archive_item(first.id, false).unwrap();
    store.put_item(primary, create()).unwrap();
    assert_eq!(store.import_credential_exchange(&payload).unwrap().items_deferred, 1);
    assert!(store.list_items(primary).unwrap().iter().all(|i| i.totp_uri.is_none()));
    let mut multiple = device_transfer("Other");
    multiple["accounts"][0]["collections"].as_array_mut().unwrap().push(
        serde_json::json!({"title":"Personal","items":[{"item":"sample"}]}));
    for input in [multiple, device_transfer("Unknown"), device_transfer("")] {
        assert_eq!(store.import_credential_exchange(&input.to_string()).unwrap().items_deferred, 1);
    }
    assert_eq!(store.list_vaults().unwrap().len(), 2);
    let mut accounts = device_transfer("Personal");
    accounts["accounts"].as_array_mut().unwrap().push(serde_json::json!({}));
    assert!(store.import_credential_exchange(&accounts.to_string()).is_err());
}

#[test]
fn device_transfer_separates_unassigned_entries_from_unchanged_logins() {
    let (_dir, mut store) = fresh("transfer-counts.db");
    let primary = store.ensure_personal_vault().unwrap();
    let mut payload = device_transfer("Personal");
    let account = &mut payload["accounts"][0];
    let mut entries = Vec::new();
    let mut links = Vec::new();
    for index in 0..1035 {
        let id = format!("entry-{index}");
        if index < 128 {
            links.push(serde_json::json!({"item": id}));
        }
        entries.push(serde_json::json!({
            "id": id, "title": "Sample", "scope": {"urls": ["https://example.org"]},
            "credentials": [{"type":"basic-auth","userName":{"value":format!("member{index}@example.org")},
                "password":{"value":"fixture"}}]
        }));
    }
    account["items"] = entries.into();
    account["collections"][0]["items"] = links.into();
    let payload = payload.to_string();
    assert_eq!(crate::preview_cxf_json(&payload).unwrap().passwords_count, 1035);
    let initial = store.import_credential_exchange(&payload).unwrap();
    assert_eq!((initial.items_created, initial.items_deferred), (128, 907));
    let repeat = store.import_credential_exchange(&payload).unwrap();
    assert_eq!((repeat.items_created, repeat.items_updated, repeat.items_deferred), (0, 0, 907));
    assert_eq!(repeat.deferrals.unassigned, 907);
    assert_eq!(repeat.deferrals.total(), 907);
    assert_eq!(store.list_items(primary).unwrap().len(), 128);
    let routes = store.preview_apple_destinations(&payload).unwrap();
    assert_eq!(routes[0].entries, 907);
    assert_eq!(routes[0].target, crate::AppleVaultTarget::Personal(Some(primary)));
    let fixed = store.import_apple_exchange(&payload, None).unwrap();
    assert_eq!((fixed.items_created, fixed.items_updated, fixed.items_deferred), (907, 0, 0));
    let again = store.import_apple_exchange(&payload, None).unwrap();
    assert_eq!((again.items_created, again.items_updated, again.items_deferred), (0, 0, 0));
    assert_eq!(store.list_items(primary).unwrap().len(), 1035);
}

fn apple_login(collection: &str) -> serde_json::Value {
    let mut payload = device_transfer(collection);
    payload["accounts"][0]["items"][0]["credentials"].as_array_mut().unwrap().pop();
    payload
}

#[test]
fn apple_import_preserves_distinct_logins_on_repeat() {
    check_apple_import_order(false);
    check_apple_import_order(true);
}

fn check_apple_import_order(reverse: bool) {
    let (_dir, mut store) = fresh("apple-identities.db");
    let primary = store.ensure_personal_vault().unwrap();
    let team = store.create_vault("Team", VaultKind::Shared).unwrap();
    let original = store.put_item(primary, login("Social", "https://social.example", "original")).unwrap();
    let mut local = login("Gateway", "http://127.0.0.1:8080", "local");
    local.username.clear();
    let gateway = store.put_item(team, local).unwrap();
    let mut payload = serde_json::json!({"accounts":[{
        "id":"a","collections":[{"title":"Team","items":[{"item":"blank"},{"item":"local"}]}],
        "items":[
            {"id":"blank","title":"Social","scope":{"urls":["https://social.example/login"]},
             "credentials":[{"type":"basic-auth","password":{"value":"separate"}}]},
            {"id":"personal","title":"Social","scope":{"urls":["https://social.example"]},
             "credentials":[{"type":"basic-auth","userName":{"value":"second"},"password":{"value":"personal"}}]},
            {"id":"local","title":"Gateway","scope":{"urls":["http://127.0.0.1:9090"]},
             "credentials":[{"type":"basic-auth","userName":{"value":"operator"},"password":{"value":"new"}}]}
        ]
    }]});
    if reverse {
        payload["accounts"][0]["items"].as_array_mut().unwrap().reverse();
    }
    let payload = payload.to_string();
    let routes = store.preview_apple_destinations(&payload).unwrap();
    assert!(routes.iter().any(|r| r.source.is_none() && r.target == crate::AppleVaultTarget::Personal(Some(primary))));
    let first = store.import_apple_exchange(&payload, None).unwrap();
    assert_eq!((first.items_created, first.items_updated, first.items_deferred), (3, 0, 0));
    let repeat = store.import_apple_exchange(&payload, None).unwrap();
    assert_eq!((repeat.items_created, repeat.items_updated, repeat.items_deferred), (0, 0, 0));
    let personal = store.list_items(primary).unwrap();
    let shared = store.list_items(team).unwrap();
    assert_eq!((personal.len(), shared.len()), (2, 3));
    assert!(personal.iter().any(|i| i.username == "second" && i.password.as_str() == "personal"));
    assert!(shared.iter().any(|i| i.username.is_empty() && i.password.as_str() == "separate"));
    assert!(shared.iter().any(|i| i.username == "operator" && i.password.as_str() == "new"));
    for saved in [original, gateway] {
        assert!(saved.same_linked_content(&store.get_item(saved.id).unwrap()));
    }
}

#[test]
fn apple_import_keeps_uncertain_passwords_and_same_local_service_pending() {
    let (_dir, mut store) = fresh("apple-conflicts.db");
    let primary = store.ensure_personal_vault().unwrap();
    let team = store.create_vault("Team", VaultKind::Shared).unwrap();
    store.put_item(primary, login("Sample", "https://sample.example", "incoming")).unwrap();
    let mut payload = apple_login("Team");
    let entry = &mut payload["accounts"][0]["items"][0];
    entry["credentials"] = serde_json::json!([{"type":"basic-auth","password":{"value":"incoming"}}]);
    assert_eq!(store.import_apple_exchange(&payload.to_string(), None).unwrap().items_deferred, 1);
    assert!(store.list_items(team).unwrap().is_empty());

    for (saved, incoming) in [
        ("http://localhost", "http://localhost:80/path"),
        ("http://[::1]:8080", "http://[::1]:8080/login"),
        ("https://service.example:8443", "https://service.example:9443"),
    ] {
        let mut existing = login("Gateway", saved, "existing");
        existing.username.clear();
        let original = store.put_item(team, existing).unwrap();
        let mut candidate = apple_login("Team");
        candidate["accounts"][0]["items"][0]["scope"]["urls"] = serde_json::json!([incoming]);
        let report = store.import_apple_exchange(&candidate.to_string(), None).unwrap();
        assert_eq!((report.items_created, report.items_updated, report.items_deferred), (0, 0, 1));
        assert!(original.same_linked_content(&store.get_item(original.id).unwrap()));
    }
}

#[test]
fn apple_import_recreates_vault_once_without_inviting_anyone() {
    let (_dir, mut store) = fresh("apple-create.db");
    let primary = store.ensure_personal_vault().unwrap();
    let mut payload = apple_login("Studio");
    let account = &mut payload["accounts"][0];
    let mut extra = account["items"][0].clone();
    extra["id"] = "extra".into();
    extra["credentials"][0]["userName"]["value"] = "another@example.org".into();
    account["items"].as_array_mut().unwrap().push(extra);
    account["collections"][0]["items"].as_array_mut().unwrap().push(serde_json::json!({"item":"extra"}));
    let payload = payload.to_string();
    let routes = store.preview_apple_destinations(&payload).unwrap();
    assert_eq!(routes[0].target, crate::AppleVaultTarget::Create);
    assert_eq!(routes[0].entries, 2);
    assert_eq!(store.list_vaults().unwrap().len(), 1);
    assert!(store.import_apple_exchange(&device_transfer("Studio").to_string(), None).is_err());
    assert_eq!(store.list_vaults().unwrap().len(), 1);
    assert_eq!(store.import_apple_exchange(&payload, None).unwrap().items_created, 2);
    let studio = store.list_vaults().unwrap().into_iter().find(|v| v.name == "Studio").unwrap();
    assert_eq!(studio.kind, VaultKind::Shared);
    assert_eq!(store.list_members(studio.id).unwrap().len(), 1);
    assert!(store.list_items(primary).unwrap().is_empty());
    assert_eq!(store.list_items(studio.id).unwrap().len(), 2);
    let repeat = store.import_apple_exchange(&payload, None).unwrap();
    assert_eq!((repeat.items_created, repeat.items_updated, repeat.items_deferred), (0, 0, 0));
    assert_eq!(store.list_vaults().unwrap().len(), 2);
}

#[test]
fn apple_import_preserves_existing_passwords_and_defers_cross_vault_matches() {
    let (_dir, mut store) = fresh("apple-match.db");
    let primary = store.ensure_personal_vault().unwrap();
    let other = store.create_vault("Studio", VaultKind::Shared).unwrap();
    let original = store.put_item(other, login("Sample", "https://sample.example", "existing")).unwrap();
    let mut payload = apple_login("Studio");
    let report = store.import_apple_exchange(&payload.to_string(), None).unwrap();
    assert_eq!((report.items_created, report.items_updated, report.totps_added), (0, 1, 1));
    assert_eq!(store.get_item(original.id).unwrap().password.as_str(), "existing");
    let conflict = store.import_apple_exchange(&apple_login("Other").to_string(), None).unwrap();
    assert_eq!(conflict.deferrals.unmatched_login, 1);
    assert_eq!(store.list_vaults().unwrap().len(), 2);
    payload["accounts"][0]["collections"] = serde_json::json!([]);
    let repeat = store.import_apple_exchange(&payload.to_string(), None).unwrap();
    assert_eq!(repeat.deferrals.unmatched_login, 1);
    assert!(store.list_items(primary).unwrap().is_empty());
    assert_eq!(store.list_items(other).unwrap().len(), 1);
}

#[test]
fn apple_import_does_not_treat_unconfirmed_legacy_phone_as_standalone() {
    let (_mac_dir, mut mac) = fresh("desktop.db");
    let (_phone_dir, mut phone) = fresh("phone.db");
    let personal = mac.ensure_personal_vault().unwrap();
    mac.enroll_own_device(&phone.identity().unwrap()).unwrap();
    sync(&mut mac, &mut phone);
    let payload = apple_login("Studio").to_string();
    let route = &phone.preview_apple_destinations(&payload).unwrap()[0];
    assert_eq!(route.target, crate::AppleVaultTarget::Personal(Some(personal)));
    assert_eq!(phone.import_apple_exchange(&payload, None).unwrap().items_created, 1);
    assert_eq!(phone.list_vaults().unwrap().len(), 1);
    sync(&mut phone, &mut mac);
    assert_eq!(mac.list_items(personal).unwrap().len(), 1);
}

#[test]
fn apple_import_only_enrolls_confirmed_active_devices() {
    let (_local, mut store) = fresh("local.db");
    let (_linked, linked) = fresh("linked.db");
    let (_lost, lost) = fresh("lost.db");
    let (_pending, pending) = fresh("pending.db");
    let linked = linked.identity().unwrap();
    let lost = lost.identity().unwrap();
    let pending = pending.identity().unwrap();
    store.ensure_personal_vault().unwrap();
    for device in [&linked, &lost] {
        store.mark_own_device(device, true).unwrap();
        store.enroll_own_device(device).unwrap();
    }
    store.mark_own_device(&pending, false).unwrap();
    assert_eq!(store.revoke_device_all_vaults(&lost.ed25519).unwrap(), 1);
    assert!(store.create_vault("Manual", VaultKind::Imported).is_err());
    let payload = apple_login("Studio").to_string();
    assert_eq!(store.import_apple_exchange(&payload, None).unwrap().items_created, 1);
    let studio = store.list_vaults().unwrap().into_iter().find(|v| v.name == "Studio").unwrap();
    assert_eq!(studio.kind, VaultKind::Imported);
    assert_eq!(store.list_members(studio.id).unwrap().len(), 2);
    assert!(store.vaults_for_member(&linked.x25519).unwrap().contains(&studio.id));
    for device in [&lost, &pending] {
        assert!(!store.vaults_for_member(&device.x25519).unwrap().contains(&studio.id));
    }
}

#[test]
fn apple_import_protects_missing_vaults_from_grants_on_another_device() {
    let (desktop_dir, mut desktop) = fresh("desktop.db");
    let (_b, mut phone) = fresh("phone.db");
    let (_c, guest) = fresh("guest.db");
    let personal = desktop.ensure_personal_vault().unwrap();
    desktop.create_vault("Existing", VaultKind::Shared).unwrap();
    let guest_id = guest.identity().unwrap();
    desktop.grant_full_access(&guest_id, "guest@example.org").unwrap();
    let phone_id = phone.identity().unwrap();
    desktop.mark_own_device(&phone_id, true).unwrap();
    phone.mark_own_device(&desktop.identity().unwrap(), false).unwrap();
    desktop.enroll_own_device(&phone_id).unwrap();
    sync(&mut desktop, &mut phone);
    assert!(!phone.has_full_access(&guest_id.ed25519).unwrap());
    let payload = apple_login("Studio").to_string();
    assert_eq!(phone.preview_apple_destinations(&payload).unwrap()[0].target, crate::AppleVaultTarget::Create);
    assert_eq!(phone.import_apple_exchange(&payload, None).unwrap().items_created, 1);
    let studio = phone.list_vaults().unwrap().into_iter().find(|v| v.name == "Studio").unwrap();
    assert_eq!(studio.kind, VaultKind::Imported);
    let mac_key = desktop.identity().unwrap().x25519;
    let legacy_ids = phone.vaults_for_sync(&mac_key, false).unwrap();
    assert!(!legacy_ids.contains(&studio.id));
    assert!(legacy_ids.contains(&personal));
    assert!(phone.vaults_for_sync(&mac_key, true).unwrap().contains(&studio.id));
    sync(&mut phone, &mut desktop);
    assert!(desktop.list_items(personal).unwrap().is_empty());
    assert_eq!(desktop.list_vaults().unwrap().len(), 3);
    assert_eq!(desktop.list_items(studio.id).unwrap().len(), 1);
    assert_eq!(desktop.list_members(studio.id).unwrap().len(), 2);
    assert!(desktop.has_full_access(&guest_id.ed25519).unwrap());
    assert!(!desktop.full_access_vaults().unwrap().contains(&studio.id));
    let visible = desktop.vaults_for_member(&guest_id.x25519).unwrap();
    assert!(!visible.contains(&personal));
    assert!(!visible.contains(&studio.id));
    assert_eq!(visible.len(), 1);
    drop(desktop);
    let desktop = Store::open(&desktop_dir.path().join("desktop.db"), "correct-horse").unwrap();
    assert_eq!(desktop.list_items(studio.id).unwrap().len(), 1);
    assert!(!desktop.vaults_for_member(&guest_id.x25519).unwrap().contains(&studio.id));
}

#[test]
fn apple_import_avoids_automatic_grants_and_protects_restricted_destinations() {
    let (_dir, mut store) = fresh("apple-private.db");
    let (_other, colleague) = fresh("colleague.db");
    let primary = store.ensure_personal_vault().unwrap();
    let shared = store.create_vault("Team", VaultKind::Shared).unwrap();
    store.grant_full_access(&colleague.identity().unwrap(), "member@example.org").unwrap();
    let payload = apple_login("Studio").to_string();
    assert_eq!(store.preview_apple_destinations(&payload).unwrap()[0].target, crate::AppleVaultTarget::Personal(Some(primary)));
    assert_eq!(store.import_apple_exchange(&payload, None).unwrap().items_created, 1);
    assert_eq!(store.list_items(primary).unwrap().len(), 1);
    assert_eq!(store.list_members(primary).unwrap().len(), 1);
    assert_eq!(store.list_vaults().unwrap().len(), 2);
    let mut ambiguous = apple_login("Studio");
    ambiguous["accounts"][0]["collections"].as_array_mut().unwrap().push(
        serde_json::json!({"title":"Team","items":[{"item":"sample"}]}));
    assert_eq!(store.import_apple_exchange(&ambiguous.to_string(), None).unwrap().deferrals.ambiguous_vault, 1);
    store.set_vault_access(shared, crate::VaultAccess { mobile: false, ..Default::default() }).unwrap();
    store.set_app(crate::AppKind::Mobile);
    let denied = store.import_apple_exchange(&apple_login("Team").to_string(), None).unwrap();
    assert_eq!(denied.deferrals.read_only, 1);
    assert_eq!(store.member_vaults().unwrap().len(), 2);
}

#[test]
fn device_transfer_defers_invalid_authenticators() {
    let (_dir, mut store) = fresh("invalid-otp.db");
    let primary = store.ensure_personal_vault().unwrap();
    let mut incoming = device_transfer("Personal");
    incoming["accounts"][0]["items"][0]["credentials"][1] =
        serde_json::json!({"type":"totp","secret":"otpauth://totp/demo?secret=!!!"});
    let report = store.import_credential_exchange(&incoming.to_string()).unwrap();
    assert_eq!((report.items_deferred, report.totps_added), (1, 0));
    assert!(store.list_items(primary).unwrap().is_empty());
}

#[test]
fn device_transfer_preserves_password_bytes_and_avoids_linked_copies() {
    let (_dir, mut store) = fresh("transfer-link.db");
    let primary = store.ensure_personal_vault().unwrap();
    let other = store.create_vault("Other", VaultKind::Shared).unwrap();
    let mut incoming = device_transfer("Personal");
    let credentials = incoming["accounts"][0]["items"][0]["credentials"].as_array_mut().unwrap();
    credentials[0]["password"]["value"] = serde_json::json!("  keep spaces  ");
    credentials[2]["credentialId"] = serde_json::json!("+/8=");
    let mut repeated = credentials[2].clone();
    repeated["credentialId"] = serde_json::json!("-_8");
    credentials.push(repeated);
    let report = store.import_credential_exchange(&incoming.to_string()).unwrap();
    assert_eq!(report.passkeys_imported, 1);
    assert_eq!(crate::preview_cxf_json(&incoming.to_string()).unwrap().passwords_count, 1);
    assert_eq!((report.passwords_added, report.totps_added), (1, 1));
    let saved = store.list_items(primary).unwrap().remove(0);
    assert_eq!(saved.password.as_str(), "  keep spaces  ");
    incoming["accounts"][0]["items"][0]["credentials"].as_array_mut().unwrap().remove(2);
    let repeated_report = store.import_credential_exchange(&incoming.to_string()).unwrap();
    assert_eq!(repeated_report.items_updated, 0);
    assert_eq!((repeated_report.passwords_added, repeated_report.totps_added), (0, 0));
    store.link_item_to_vaults(saved.id, &[other]).unwrap();
    assert_eq!(store.import_credential_exchange(&incoming.to_string()).unwrap().items_deferred, 1);
}

#[test]
fn apple_import_requires_proof_before_ignoring_a_related_host() {
    let (key, _) = crate::generate_passkey(&crate::PasskeyCreateRequest {
        user_verified: false,
        rp_id: "sample.example".into(),
        rp_name: "Sample".into(),
        user_name: "Sample@example".into(),
        user_display_name: "Sample".into(),
        user_handle_b64: crate::encode_b64url(b"local-user"),
        challenge_b64: crate::encode_b64url(b"registration-challenge"),
        origin: "https://sample.example".into(),
        client_data_hash_b64: None,
        exclude_credential_ids: Vec::new(),
    }).unwrap();
    for reverse in [false, true] {
        let (_dir, mut store) = fresh("related-replay.db");
        let primary = store.ensure_personal_vault().unwrap();
        let mut entries = [login("Sample", "https://sample.example", "incoming"),
            login("Sibling", "https://login.sample.example", "different")];
        if reverse { entries.reverse(); }
        for mut entry in entries {
            entry.username = "Sample@example".into();
            store.put_item(primary, entry).unwrap();
        }
        let mut payload = device_transfer("Personal");
        payload["accounts"][0]["items"][0]["credentials"][2] = serde_json::json!({
            "type":"passkey", "rpId":key.rp_id, "userName":key.user_name,
            "credentialId":key.credential_id, "userHandle":key.user_handle_b64,
            "key":key.private_key_pkcs8_b64.as_str()
        });
        let report = store.import_apple_exchange(&payload.to_string(), None).unwrap();
        assert_eq!((report.passkeys_imported, report.totps_added), (1, 1));
        assert_eq!((report.items_created, report.items_updated, report.items_deferred), (0, 1, 0));
        assert_eq!(store.import_apple_exchange(&payload.to_string(), None).unwrap().items_updated, 0);
        payload["accounts"][0]["items"][0]["credentials"][0]["password"]["value"] = serde_json::json!("different");
        let uncertain = store.import_apple_exchange(&payload.to_string(), None).unwrap();
        assert_eq!(uncertain.review, vec![("sample.example".into(), "Personal".into(), 1, "related")]);
        assert!(serde_json::to_value(&uncertain).unwrap().get("review").is_none());
        let items = store.list_items(primary).unwrap();
        assert_eq!(items.len(), 2);
        for item in items {
            assert_eq!(item.passkeys.len(), usize::from(item.title == "Sample"));
        }
    }
}

#[test]
fn device_transfer_defers_a_related_host_without_proof_of_identity() {
    let (_dir, mut store) = fresh("transfer-related.db");
    let primary = store.ensure_personal_vault().unwrap();
    let mut draft = login("Account", "https://login.sample.example", "keep");
    draft.username = "Sample@example".into();
    store.put_item(primary, draft).unwrap();
    let mut incoming = device_transfer("Personal");
    incoming["accounts"][0]["items"][0]["credentials"].as_array_mut().unwrap().pop();
    assert_eq!(store.import_credential_exchange(&incoming.to_string()).unwrap().items_deferred, 1);
    assert_eq!(store.list_items(primary).unwrap().len(), 1);
}

#[test]
fn device_transfer_detects_passkeys_in_read_only_shares() {
    let (_owner_dir, mut owner) = fresh("owner.db");
    let (_reader_dir, mut reader) = fresh("reader.db");
    let shared = owner.create_vault("Other", VaultKind::Shared).unwrap();
    let personal = reader.ensure_personal_vault().unwrap();
    let identity = reader.identity().unwrap();
    owner.invite(shared, &identity, Role::ReadOnly).unwrap();
    let bundle = owner.share_bundle(shared, &identity.ed25519).unwrap();
    reader.accept_share_bundle(&bundle).unwrap();
    let original = device_transfer("Other").to_string();
    assert_eq!(owner.import_credential_exchange(&original).unwrap().items_created, 1);
    sync(&mut owner, &mut reader);
    assert_eq!(reader.list_items(shared).unwrap()[0].passkeys.len(), 1);
    let incoming = device_transfer("Personal").to_string();
    let report = reader.import_credential_exchange(&incoming).unwrap();
    assert_eq!((report.items_created, report.items_updated, report.items_deferred), (0, 0, 1));
    assert!(reader.list_items(personal).unwrap().is_empty());
    assert_eq!(reader.import_credential_exchange(&original).unwrap().items_deferred, 1);
}

#[test]
fn device_transfer_enriches_only_the_destination_and_repeats_cleanly() {
    let (_dir, mut store) = fresh("transfer-update.db");
    let primary = store.ensure_personal_vault().unwrap();
    let other = store.create_vault("Other", VaultKind::Shared).unwrap();
    let payload = device_transfer("Other").to_string();
    assert_eq!(store.import_credential_exchange(&payload).unwrap().items_created, 1);
    assert_eq!(store.import_credential_exchange(&payload).unwrap().items_created, 0);
    let original = store.put_item(primary, login("Sample", "https://sample.example", "keep")).unwrap();
    let identical_key = device_transfer("Personal").to_string();
    assert_eq!(store.import_credential_exchange(&identical_key).unwrap().items_deferred, 1);
    assert!(store.get_item(original.id).unwrap().passkeys.is_empty());
    let mut incoming = device_transfer("Personal");
    incoming["accounts"][0]["items"][0]["credentials"][2]["credentialId"] = serde_json::json!("another-id");
    let first = store.import_credential_exchange(&incoming.to_string()).unwrap();
    assert_eq!((first.items_updated, first.passkeys_imported), (1,1));
    let second = store.import_credential_exchange(&incoming.to_string()).unwrap();
    assert_eq!((second.items_updated, second.items_created, second.passkeys_imported), (0,0,0));
    let item = store.get_item(original.id).unwrap();
    assert_eq!(item.password.as_str(), "keep");
    assert!(item.totp_uri.is_some());
    assert_eq!(item.passkeys.len(), 1);
    assert_eq!(store.list_items(other).unwrap()[0].passkeys[0].credential_id,"sample-credential");
}

#[test]
fn reimport_passkey_repairs_only_the_date_and_repeats_cleanly() {
    let (_dir, mut store) = fresh("dates.db");
    let vault = store.ensure_personal_vault().unwrap();
    let mut payload = device_transfer("Personal");
    let item = &mut payload["accounts"][0]["items"][0];
    item["creationAt"] = serde_json::json!(1_771_784_719);
    let mut original = crate::import_cxf::parse_cxf_passkey(item["credentials"][2].as_object().unwrap()).unwrap();
    original.created_at_unix = Some(1_771_784_719_000);
    original.sign_count = 47;
    let mut other = original.clone();
    other.credential_id = "another-key".into();
    other.created_at_unix = None;
    let mut draft = login("Sample", "https://sample.example", "keep");
    draft.username = "Sample@example".into();
    draft.tags.push("Imported février 22 2026 18:25:19".into());
    draft.passkeys = vec![other.clone(), original.clone()];
    let saved = store.put_item(vault, draft).unwrap();
    item["credentials"].as_array_mut().unwrap().remove(1);
    item["credentials"][1]["userDisplayName"] = serde_json::json!("Changed");
    item["credentials"][1]["key"] = serde_json::json!("YWJjZA==");
    for invalid in [serde_json::Value::Null, serde_json::json!("2026-02-31"), serde_json::json!(0),
                    serde_json::json!("2026-11-18garbage"), serde_json::json!("9999-12-01")] {
        payload["accounts"][0]["items"][0]["credentials"][1]["creationAt"] = invalid;
        let report = store.import_credential_exchange(&payload.to_string()).unwrap();
        assert_eq!((report.items_created, report.items_updated, report.items_deferred), (0, 0, 0));
    }
    payload["accounts"][0]["items"][0]["credentials"][1]["creationAt"] =
        serde_json::json!("2026-11-18T13:00:00+01:00");
    for field in ["key", "userHandle"] {
        let mut conflict = payload.clone();
        conflict["accounts"][0]["items"][0]["credentials"][1][field] = serde_json::json!("eHl6");
        assert!(store.import_credential_exchange(&conflict.to_string()).is_err());
        assert!(store.get_item(saved.id).unwrap().passkeys == saved.passkeys);
    }
    for expected in [1, 0] {
        let report = store.import_credential_exchange(&payload.to_string()).unwrap();
        assert_eq!((report.items_created, report.items_updated, report.passkeys_imported), (0, expected, 0));
        assert_eq!(report.passkeys_skipped, 1 - expected);
        assert_eq!((report.passkeys_count, report.passkey_dates_repaired, report.passkeys_deferred), (1, expected, 0));
    }
    payload["accounts"][0]["items"][0]["credentials"][1]["creationAt"] = serde_json::json!(1_700_000_000);
    assert_eq!(store.import_credential_exchange(&payload.to_string()).unwrap().items_updated, 0);
    original.created_at_unix = Some(1_795_003_200);
    let after = store.get_item(saved.id).unwrap();
    assert!(after.passkeys == [other, original]);
    assert!(after.password == saved.password);
    assert_eq!(store.list_items(vault).unwrap().len(), 1);
}

#[test]
fn reimport_passkey_archive_fills_missing_date_without_adding_a_key() {
    let (_dir, mut store) = fresh("archive-dates.db");
    let vault = store.ensure_personal_vault().unwrap();
    let mut credential = device_transfer("Personal")["accounts"][0]["items"][0]["credentials"][2].clone();
    for (date, created, updated) in [(None, 1, 0), (Some(1_795_003_200_000u64), 0, 1), (None, 0, 0),
                                     (Some(1_795_003_200_000), 0, 0)] {
        credential["creationDate"] = serde_json::json!(date);
        let source = serde_json::json!({"accounts":[{"vaults":[{"attrs":{"name":"Personal","type":"P"},
            "items":[{"categoryUuid":"001","createdAt":1_771_784_719,"overview":{"title":"Sample"},
            "details":{"sections":[{"fields":[{"value":{"passkey":credential}}]}]}}]}]}]});
        let archive = make_test_1pux(r#"{"version":3}"#, &source.to_string());
        let report = store.import_1password_1pux_bytes(&archive, OnePuxImportMode::PreserveVaults).unwrap();
        assert_eq!((report.imported, report.items_updated, report.passkeys_imported), (created, updated, created));
        let items = store.list_items(vault).unwrap();
        assert_eq!((items.len(), items[0].passkeys.len()), (1, 1));
        assert_eq!(items[0].passkeys[0].created_at_unix, (created == 0).then_some(1_795_003_200));
    }

    credential["creationDate"] = serde_json::json!(1_700_000_000);
    let conflicting = serde_json::json!({"accounts":[{"vaults":[{"attrs":{"name":"Personal","type":"P"},
        "items":[{"categoryUuid":"001","overview":{"title":"Sample","tags":["Imported November 18 2026 12:00:00"]},
        "details":{"sections":[{"fields":[{"value":{"passkey":credential}}]}]}}]}]}]});
    let archive = make_test_1pux(r#"{"version":3}"#, &conflicting.to_string());
    for _ in 0..2 {
        let report = store.import_1password_1pux_bytes(&archive, OnePuxImportMode::PreserveVaults).unwrap();
        assert_eq!((report.items_conflicting, report.items_updated, report.imported), (1, 0, 0));
        let item = store.list_items(vault).unwrap().remove(0);
        assert!(item.tags.is_empty());
        assert_eq!(item.passkeys[0].created_at_unix, Some(1_795_003_200));
    }
}

#[test]
fn cxf_import_merges_passkeys_with_creation_date_and_preserves_on_edit() {
    let (_d, mut store) = fresh("cxf-passkeys.db");
    let personal = store.ensure_personal_vault().unwrap();

    // Existing login imported earlier (e.g. from .1pux) without passkey
    let existing = store
        .put_item(
            personal,
            ItemDraft {
                id: None,
                kind: ItemKind::Login,
                title: "MonApp".into(),
                urls: vec!["https://login.monapp.example".into()],
                username: "alice@example.com".into(),
                password: Zeroizing::new("mot-de-passe-robuste-123".into()),
                totp_uri: None,
                notes: Zeroizing::new(String::new()),
                custom_fields: Vec::new(),
                tags: Vec::new(),
                favorite: false,
                attachments: Vec::new(),
                passkeys: Vec::new(),
            },
        )
        .unwrap();

    let cxf = r#"{
        "version": { "major": 1, "minor": 0 },
        "exporter": "1Password",
        "accounts": [{
            "id": "acc-1",
            "collections": [{ "id": "col-1", "title": "Personnel", "items": [{ "item": "item-1" }, { "item": "item-2" }] }],
            "items": [
                {
                    "id": "item-1",
                    "creationAt": "2026-02-22T18:25:19Z",
                    "title": "monapp.example",
                    "scope": { "urls": ["https://monapp.example"] },
                    "credentials": [
                        {
                            "type": "basic-auth",
                            "userName": { "value": "alice@example.com" },
                            "password": { "value": "autre-mot-de-passe" }
                        },
                        {
                            "type": "passkey",
                            "creationAt": "2026-08-31T14:42:40Z",
                            "credentialId": "cred-monapp-001",
                            "rpId": "monapp.example",
                            "rpName": "MonApp",
                            "userName": "alice@example.com",
                            "userDisplayName": "Alice Example",
                            "userHandle": "dXNlci1oYW5kbGUtMQ",
                            "key": "MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQg"
                        }
                    ]
                },
                {
                    "id": "item-2",
                    "creationAt": 1788187360,
                    "title": "ServiceB",
                    "scope": { "urls": ["https://serviceb.example"] },
                    "credentials": [
                        {
                            "type": "passkey",
                            "credentialId": "cred-serviceb-002",
                            "rpId": "serviceb.example",
                            "userName": "bob@example.com",
                            "userHandle": "dXNlci1oYW5kbGUtMg",
                            "key": "MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQh"
                        }
                    ]
                }
            ]
        }]
    }"#;

    let preview = crate::preview_cxf_json(cxf).unwrap();
    assert_eq!(preview.exporter, "1Password");
    assert_eq!(preview.total_items, 2);
    assert_eq!(preview.passkeys_count, 2);

    let report = store.import_cxf_json(cxf, None).unwrap();
    assert_eq!(report.items_updated, 1);
    assert_eq!(report.items_created, 1);
    assert_eq!(report.passkeys_imported, 2);
    assert_eq!(report.passkeys_skipped, 0);

    // Existing MonApp item now has the passkey with exact creation timestamp, without overwriting password
    let reloaded = store.get_item(existing.id).unwrap();
    assert_eq!(reloaded.password.as_str(), "mot-de-passe-robuste-123");
    assert_eq!(reloaded.passkeys.len(), 1);
    assert_eq!(reloaded.passkeys[0].credential_id, "cred-monapp-001");
    assert_eq!(reloaded.passkeys[0].rp_id, "monapp.example");
    assert_eq!(reloaded.passkeys[0].created_at_unix, Some(1_788_187_360));
    assert_eq!(
        reloaded.passkeys[0].private_key_pkcs8_b64.as_str(),
        "MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQg"
    );

    // A login timestamp is not evidence of when its passkey was registered.
    let undated = store.list_items(personal).unwrap().into_iter()
        .find(|item| item.passkeys.iter().any(|key| key.credential_id == "cred-serviceb-002")).unwrap();
    assert_eq!(undated.passkeys[0].created_at_unix, None);

    // Re-importing the exact same CXF skips duplicates cleanly
    let second = store.import_cxf_json(cxf, None).unwrap();
    assert_eq!(second.items_created, 0);
    assert_eq!(second.items_updated, 0);
    assert_eq!(second.passkeys_imported, 0);
    assert_eq!(second.passkeys_skipped, 2);

    // Matching credentials outside an explicitly selected destination must not swallow an import.
    let separate = store.create_vault("Separate", VaultKind::Shared).unwrap();
    let isolated = store.import_cxf_json(cxf, Some(separate)).unwrap();
    assert_eq!(isolated.items_created, 2);
    assert_eq!(isolated.items_updated, 0);
    assert_eq!(store.list_items(separate).unwrap().len(), 2);

    // Updating the item with empty draft.passkeys preserves existing passkeys
    let edited = store
        .put_item(
            personal,
            ItemDraft {
                id: Some(existing.id),
                kind: ItemKind::Login,
                title: "MonApp Pro".into(),
                urls: reloaded.urls.clone(),
                username: reloaded.username.clone(),
                password: reloaded.password.clone(),
                totp_uri: None,
                notes: Zeroizing::new("note ajoutée".into()),
                custom_fields: Vec::new(),
                tags: Vec::new(),
                favorite: true,
                attachments: Vec::new(),
                passkeys: Vec::new(),
            },
        )
        .unwrap();
    assert_eq!(edited.passkeys.len(), 1);
    assert_eq!(edited.passkeys[0].credential_id, "cred-monapp-001");

    // Removing the passkey works cleanly
    let removed = store.remove_passkey(existing.id, "cred-monapp-001").unwrap();
    assert!(removed.passkeys.is_empty());

    // Legacy Item JSON without `passkeys` field still deserializes cleanly
    let mut legacy_val = serde_json::to_value(&removed).unwrap();
    legacy_val.as_object_mut().unwrap().remove("passkeys");
    let legacy_item: crate::Item = serde_json::from_value(legacy_val).unwrap();
    assert!(legacy_item.passkeys.is_empty());
}

#[test]
fn editor_removes_only_confirmed_keys_atomically_even_when_moving() {
    let (_dir, mut store) = fresh("passkey-edit.db");
    let vault = store.ensure_personal_vault().unwrap();
    let mut draft = login("Account", "https://example.org", "synthetic");
    let mut initial = draft.clone();
    for rp in ["a.example.org", "b.example.org"] {
        initial.passkeys.push(crate::Passkey {
            credential_id: "shared-id".into(), rp_id: rp.into(), rp_name: String::new(),
            user_name: "member".into(), user_display_name: String::new(), user_handle_b64: "test".into(),
            private_key_pkcs8_b64: Zeroizing::new("synthetic".into()), created_at_unix: None, sign_count: 0,
        });
    }
    let saved = store.put_item(vault, initial).unwrap();
    draft.id = Some(saved.id);
    draft.title = "Updated".into();
    let first = ("a.example.org".into(), "shared-id".into());
    let missing = ("a.example.org".into(), "missing".into());
    assert!(store.edit_removing_passkeys(vault, draft.clone(), &[first.clone(), missing]).is_err());
    let original = store.get_item(saved.id).unwrap();
    assert_eq!(original.title, "Account");
    assert_eq!(original.passkeys.len(), 2);
    let edited = store.edit_removing_passkeys(vault, draft.clone(), &[first]).unwrap();
    assert_eq!(edited.title, "Updated");
    assert_eq!(edited.passkeys.len(), 1);
    assert_eq!(edited.passkeys[0].rp_id, "b.example.org");
    assert_eq!(store.item_history(saved.id).unwrap()[0].action, crate::ItemAction::PasskeyRemoved);
    let last = ("b.example.org".to_string(), "shared-id".to_string());
    let mut changed = draft.clone();
    changed.password = Zeroizing::new("updated".into());
    let cleared = store.edit_removing_passkeys(vault, changed, std::slice::from_ref(&last)).unwrap();
    assert!(cleared.passkeys.is_empty());
    assert_eq!(store.item_history(saved.id).unwrap()[0].action, crate::ItemAction::PasswordChanged);
    store.add_passkey(saved.id, edited.passkeys[0].clone()).unwrap();
    let other = store.create_vault("Other", VaultKind::Shared).unwrap();
    let moved = store.edit_removing_passkeys(other, draft, &[last]).unwrap();
    assert_eq!(moved.vault_id, other);
    assert!(store.get_item(moved.id).unwrap().passkeys.is_empty());
}

#[test]
fn passkey_registration_preserves_every_credential_returned_to_the_site() {
    let (_directory, mut store) = fresh("passkey-registration.db");
    let vault = store.ensure_personal_vault().unwrap();
    let request = crate::PasskeyCreateRequest {
        user_verified: false,
        rp_id: "monapp.example".into(),
        rp_name: "MonApp".into(),
        user_name: "member@monapp.example".into(),
        user_display_name: "Member".into(),
        user_handle_b64: crate::encode_b64url(b"member"),
        challenge_b64: crate::encode_b64url(b"synthetic-challenge"),
        origin: "https://accounts.monapp.example".into(),
        client_data_hash_b64: None,
        exclude_credential_ids: Vec::new(),
    };
    let (login, first, _) = store
        .create_passkey_and_save(Some(vault), None, request.clone())
        .unwrap();
    let (_, second, registration) = store
        .create_passkey_and_save(Some(vault), Some(login.id), request.clone())
        .unwrap();
    assert_ne!(first.credential_id, second.credential_id);
    assert_eq!(registration.credential_id_b64, second.credential_id);
    let stored = store.get_item(login.id).unwrap();
    assert_eq!(stored.passkeys.len(), 2);
    let (separate, _, _) = store.create_passkey_in_new_login(vault, request.clone(), None).unwrap();
    assert_ne!(separate.id, login.id);
    assert_eq!(separate.passkeys.len(), 1);
    let unrelated = store.put_item(vault, self::login("Other", "https://other.example", "")).unwrap();
    assert!(store.create_passkey_and_save(Some(vault), Some(unrelated.id), request).is_err());
    assert!(store.get_item(unrelated.id).unwrap().passkeys.is_empty());
    for credential in [first, second] {
        assert!(stored.passkeys.iter().any(|key| key.credential_id == credential.credential_id));
        assert_eq!(store.add_passkey(login.id, credential).unwrap().passkeys.len(), 2);
    }
}

#[test]
fn webauthn_passkey_create_and_verify_assertion_roundtrip() {
    use p256::ecdsa::{DerSignature, VerifyingKey, signature::Verifier as _};
    use p256::pkcs8::DecodePublicKey as _;
    use sha2::{Digest as _, Sha256};

    let (_d, mut store) = fresh("webauthn-passkey.db");
    let personal = store.ensure_personal_vault().unwrap();

    // RP ID validation rules
    assert!(crate::rp_id_matches_origin("meta.com", "https://accounts.meta.com"));
    assert!(crate::rp_id_matches_origin("accounts.meta.com", "https://accounts.meta.com"));
    assert!(crate::rp_id_matches_origin("localhost", "http://localhost:3000"));
    assert!(!crate::rp_id_matches_origin("com", "https://accounts.meta.com"));
    assert!(!crate::rp_id_matches_origin("evil.com", "https://accounts.meta.com"));
    assert!(!crate::rp_id_matches_origin("meta.com", "http://accounts.meta.com"));

    // Existing login item should automatically receive the new passkey
    let existing = store
        .put_item(
            personal,
            ItemDraft {
                id: None,
                kind: ItemKind::Login,
                title: "MonApp".into(),
                urls: vec!["https://accounts.monapp.example".into()],
                username: "alice@monapp.example".into(),
                password: Zeroizing::new("S3cret!".into()),
                totp_uri: None,
                notes: Zeroizing::new(String::new()),
                custom_fields: Vec::new(),
                tags: Vec::new(),
                favorite: false,
                attachments: Vec::new(),
                passkeys: Vec::new(),
            },
        )
        .unwrap();

    let challenge = crate::encode_b64url(b"random-server-challenge-32-bytes!");
    let user_handle = crate::encode_b64url(b"user-handle-42");

    let (saved_item, passkey, reg) = store
        .create_passkey_and_save(
            Some(personal),
            None,
            crate::PasskeyCreateRequest {
                user_verified: true,
                rp_id: "monapp.example".into(),
                rp_name: "MonApp".into(),
                user_name: "alice@monapp.example".into(),
                user_display_name: "Alice".into(),
                user_handle_b64: user_handle.clone(),
                challenge_b64: challenge.clone(),
                origin: "https://accounts.monapp.example".into(),
                client_data_hash_b64: None,
                exclude_credential_ids: Vec::new(),
            },
        )
        .unwrap();

    // Attached to existing item without wiping its password
    assert_eq!(saved_item.id, existing.id);
    assert_eq!(saved_item.password.as_str(), "S3cret!");
    assert_eq!(saved_item.passkeys.len(), 1);
    assert_eq!(reg.public_key_algorithm, crate::COSE_ALG_ES256);

    // Verify authenticatorData flags & RP ID hash in registration
    let auth_data = crate::decode_b64_flexible(&reg.authenticator_data_b64).unwrap();
    let expected_rp_hash: [u8; 32] = Sha256::digest(b"monapp.example").into();
    assert_eq!(&auth_data[..32], &expected_rp_hash);
    assert_eq!(auth_data[32], 0x5D); // UP | UV | BE | BS | AT

    // excludeCredentials blocks duplicate creation
    let dup_err = store.create_passkey_and_save(
        Some(personal),
        None,
        crate::PasskeyCreateRequest {
            user_verified: true,
            rp_id: "monapp.example".into(),
            rp_name: "MonApp".into(),
            user_name: "alice@monapp.example".into(),
            user_display_name: "Alice".into(),
            user_handle_b64: user_handle,
            challenge_b64: challenge,
            origin: "https://accounts.monapp.example".into(),
            client_data_hash_b64: None,
            exclude_credential_ids: vec![passkey.credential_id.clone()],
        },
    );
    assert!(dup_err.is_err());

    // Find passkeys for RP and sign assertion
    let found = store.find_passkeys_for_rp("monapp.example", &[]).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].0.id, existing.id);

    let assert_challenge = crate::encode_b64url(b"login-challenge-001");
    let assertion = store
        .sign_passkey_assertion(
            existing.id,
            &passkey.credential_id,
            crate::PasskeyAssertRequest {
                user_verified: true,
                rp_id: "monapp.example".into(),
                challenge_b64: assert_challenge,
                origin: "https://accounts.monapp.example".into(),
                client_data_hash_b64: None,
            },
        )
        .unwrap();

    // Cryptographically verify the ECDSA P-256 DER signature using the SPKI public key!
    let spki = crate::decode_b64_flexible(&reg.public_key_spki_b64).unwrap();
    let verifying_key = VerifyingKey::from_public_key_der(&spki).unwrap();
    let assert_auth_data = crate::decode_b64_flexible(&assertion.authenticator_data_b64).unwrap();
    assert_eq!(assert_auth_data.len(), 37);
    assert_eq!(assert_auth_data[32], 0x1D); // UP | UV | BE | BS
    let client_data_bytes =
        crate::decode_b64_flexible(assertion.client_data_json_b64.as_deref().unwrap()).unwrap();
    let client_data_hash: [u8; 32] = Sha256::digest(&client_data_bytes).into();
    let mut signed = Vec::new();
    signed.extend_from_slice(&assert_auth_data);
    signed.extend_from_slice(&client_data_hash);
    let sig_bytes = crate::decode_b64_flexible(&assertion.signature_b64).unwrap();
    let der_sig = DerSignature::from_bytes(&sig_bytes).unwrap();
    verifying_key.verify(&signed, &der_sig).unwrap();

    // Also verify Apple AuthenticationServices pre-hashed clientDataHash path!
    let raw_hash = Sha256::digest(b"apple-native-client-data");
    let native_assertion = store
        .sign_passkey_assertion(
            existing.id,
            &passkey.credential_id,
            crate::PasskeyAssertRequest {
                user_verified: true,
                rp_id: "monapp.example".into(),
                challenge_b64: String::new(),
                origin: String::new(),
                client_data_hash_b64: Some(crate::encode_b64url(&raw_hash)),
            },
        )
        .unwrap();
    assert!(native_assertion.client_data_json_b64.is_none());
    let native_auth_data =
        crate::decode_b64_flexible(&native_assertion.authenticator_data_b64).unwrap();
    let mut native_signed = Vec::new();
    native_signed.extend_from_slice(&native_auth_data);
    native_signed.extend_from_slice(&raw_hash);
    let native_sig = DerSignature::from_bytes(
        &crate::decode_b64_flexible(&native_assertion.signature_b64).unwrap(),
    )
    .unwrap();
    verifying_key.verify(&native_signed, &native_sig).unwrap();
}

#[test]
fn import_1password_totp_edge_cases_1pux_cxf_csv_and_backfill() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("vault.db");
    let mut store = Store::create(&db_path, "master-pass", &KdfParams::testing()).unwrap();
    let personal_id = store.ensure_personal_vault().unwrap();

    // 1. 1PUX: TOTP stored in concealed/string fields, legacy TOTP_ id, loginFields, and nested object
    let data = r#"{
      "accounts": [{
        "attrs": { "accountName": "MonCompte" },
        "vaults": [{
          "attrs": { "name": "Personal", "type": "P" },
          "items": [
            {
              "state": "active",
              "categoryUuid": "001",
              "overview": { "title": "MonApp Concealed", "url": "https://monapp.example" },
              "details": {
                "loginFields": [
                  { "designation": "username", "value": "alice@example.com" },
                  { "designation": "password", "value": "secret-1" }
                ],
                "sections": [{
                  "title": "Sécurité",
                  "fields": [{
                    "id": "TOTP_123456",
                    "title": "Code à usage unique",
                    "value": { "concealed": "JBSWY3DPEHPK3PXP" }
                  }]
                }]
              }
            },
            {
              "state": "active",
              "categoryUuid": "001",
              "overview": { "title": "MonApp String URI", "url": "https://monapp.example" },
              "details": {
                "loginFields": [
                  { "designation": "username", "value": "bob@example.com" },
                  { "designation": "password", "value": "secret-2" }
                ],
                "sections": [{
                  "title": "Extra",
                  "fields": [{
                    "id": "custom_2fa",
                    "title": "2FA",
                    "value": { "string": "otpauth://totp/Compte #1:bob@example.com?secret=JBSWY3DPEHPK3PXP&issuer=MonApp" }
                  }]
                }]
              }
            },
            {
              "state": "active",
              "categoryUuid": "001",
              "overview": { "title": "MonApp LoginField", "url": "https://monapp.example" },
              "details": {
                "loginFields": [
                  { "designation": "username", "value": "carol@example.com" },
                  { "designation": "password", "value": "secret-3" },
                  { "id": "TOTP_login", "fieldType": "T", "value": "otpauth://totp/MonApp:carol@example.com?secret=JBSWY3DPEHPK3PXP" }
                ]
              }
            },
            {
              "state": "active",
              "categoryUuid": "001",
              "overview": { "title": "MonApp Object TOTP", "url": "https://monapp.example" },
              "details": {
                "loginFields": [
                  { "designation": "username", "value": "dave@example.com" },
                  { "designation": "password", "value": "secret-4" }
                ],
                "sections": [{
                  "title": "",
                  "fields": [{
                    "id": "otp1",
                    "title": "OTP",
                    "value": { "other": "meta", "totp": { "secret": "JBSWY3DPEHPK3PXP" } }
                  }]
                }]
              }
            }
          ]
        }]
      }]
    }"#;
    let bytes = make_test_1pux(r#"{"version": 3}"#, data);
    let rep = store
        .import_1password_1pux_bytes(&bytes, OnePuxImportMode::PreserveVaults)
        .unwrap();
    assert_eq!(rep.imported, 4);

    let items = store.list_items(personal_id).unwrap();
    for expected in [
        "MonApp Concealed",
        "MonApp String URI",
        "MonApp LoginField",
        "MonApp Object TOTP",
    ] {
        let item = items
            .iter()
            .find(|it| it.title == expected)
            .unwrap_or_else(|| panic!("missing imported item {expected}"));
        let uri = item
            .totp_uri
            .as_deref()
            .unwrap_or_else(|| panic!("missing totp_uri for {expected}"));
        let code = crate::totp_now(uri)
            .unwrap_or_else(|e| panic!("totp_now failed for {expected}: {e}"));
        assert_eq!(code.code.len(), 6);
    }

    // 2. AttachOnly backfills missing totp_uri on an existing item without duplicating it
    let existing = store
        .put_item(
            personal_id,
            ItemDraft {
                id: None,
                kind: ItemKind::Login,
                title: "MonApp Backfill".into(),
                urls: vec!["https://monapp.example".into()],
                username: "eve@example.com".into(),
                password: Zeroizing::new("pw-eve".into()),
                totp_uri: None,
                notes: Zeroizing::new(String::new()),
                custom_fields: Vec::new(),
                tags: Vec::new(),
                favorite: false,
                attachments: Vec::new(),
                passkeys: Vec::new(),
            },
        )
        .unwrap();
    let backfill_data = r#"{
      "accounts": [{
        "vaults": [{
          "attrs": { "name": "Personal", "type": "P" },
          "items": [{
            "state": "active",
            "categoryUuid": "001",
            "overview": { "title": "MonApp Backfill", "url": "https://monapp.example" },
            "details": {
              "loginFields": [
                { "designation": "username", "value": "eve@example.com" },
                { "designation": "password", "value": "pw-eve" }
              ],
              "sections": [{
                "title": "",
                "fields": [{
                  "id": "TOTP_eve",
                  "title": "2FA",
                  "value": { "totp": "JBSWY3DPEHPK3PXP" }
                }]
              }]
            }
          }]
        }]
      }]
    }"#;
    let backfill_bytes = make_test_1pux(r#"{"version": 3}"#, backfill_data);
    let backfill_rep = store
        .import_1password_1pux_bytes(&backfill_bytes, OnePuxImportMode::AttachOnly)
        .unwrap();
    assert_eq!(backfill_rep.items_updated, 1);
    assert_eq!(backfill_rep.imported, 0);
    let refreshed = store.get_item(existing.id).unwrap();
    assert!(refreshed.totp_uri.is_some());
    assert_eq!(crate::totp_now(refreshed.totp_uri.as_deref().unwrap()).unwrap().code.len(), 6);
    // Re-running AttachOnly must be idempotent and never overwrite an existing totp_uri
    let second_backfill = store
        .import_1password_1pux_bytes(&backfill_bytes, OnePuxImportMode::AttachOnly)
        .unwrap();
    assert_eq!(second_backfill.items_updated, 0);
    assert_eq!(second_backfill.imported, 0);

    // 3. CXF: EditableField TOTP secret and custom-fields TOTP promotion
    let cxf = r#"{
      "exporter": "1Password",
      "items": [
        {
          "title": "MonApp CXF Object",
          "credentials": [
            { "type": "basic-auth", "userName": { "value": "frank@example.com" }, "password": { "value": "pw-f" } },
            { "type": "totp", "secret": { "value": "JBSWY3DPEHPK3PXP" }, "period": 30, "digits": 6 }
          ]
        },
        {
          "title": "MonApp CXF Custom",
          "credentials": [
            { "type": "basic-auth", "userName": "grace@example.com", "password": "pw-g" },
            { "type": "custom-fields", "label": "Security", "fields": [
              { "id": "TOTP_custom", "label": "One-time password", "fieldType": "totp", "value": "JBSWY3DPEHPK3PXP" }
            ]}
          ]
        }
      ]
    }"#;
    let cxf_rep = store.import_cxf_json(cxf, Some(personal_id)).unwrap();
    assert_eq!(cxf_rep.items_created, 2);
    let after_cxf = store.list_items(personal_id).unwrap();
    for title in ["MonApp CXF Object", "MonApp CXF Custom"] {
        let it = after_cxf.iter().find(|i| i.title == title).unwrap();
        assert_eq!(crate::totp_now(it.totp_uri.as_deref().unwrap()).unwrap().code.len(), 6);
    }

    // 4. CSV: 1Password 8 EN ("One-Time Password") & FR ("Mot de passe à usage unique") headers
    let csv_en = "Title,Website,Username,Password,One-Time Password\nMonApp CSV EN,https://monapp.example,heidi@example.com,pw-h,JBSWY3DPEHPK3PXP\n";
    let csv_fr = "Title,Website,Username,Password,Mot de passe à usage unique\nMonApp CSV FR,https://monapp.example,ivan@example.com,pw-i,otpauth://totp/MonApp:ivan@example.com?secret=JBSWY3DPEHPK3PXP\n";
    assert_eq!(store.import_1password_csv(personal_id, csv_en).unwrap(), 1);
    assert_eq!(store.import_1password_csv(personal_id, csv_fr).unwrap(), 1);
    let after_csv = store.list_items(personal_id).unwrap();
    for title in ["MonApp CSV EN", "MonApp CSV FR"] {
        let it = after_csv.iter().find(|i| i.title == title).unwrap();
        assert_eq!(crate::totp_now(it.totp_uri.as_deref().unwrap()).unwrap().code.len(), 6);
    }
}

#[test]
fn import_1pux_deduplicates_and_backfills_missing_fields_without_merging_distinct_accounts() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("dedup-1pux.db");
    let mut store = Store::create(&db_path, "master-pass", &KdfParams::testing()).unwrap();
    let personal_id = store.ensure_personal_vault().unwrap();

    // Seed an existing partial item (missing password and 2FA) + an already-complete item
    let partial = store
        .put_item(
            personal_id,
            ItemDraft {
                id: None,
                kind: ItemKind::Login,
                title: "Instagram".into(),
                urls: vec!["https://instagram.com".into()],
                username: "compte-a@example.com".into(),
                password: Zeroizing::new(String::new()),
                totp_uri: None,
                notes: Zeroizing::new(String::new()),
                custom_fields: Vec::new(),
                tags: Vec::new(),
                favorite: false,
                attachments: Vec::new(),
                passkeys: Vec::new(),
            },
        )
        .unwrap();
    let complete = store
        .put_item(
            personal_id,
            ItemDraft {
                id: None,
                kind: ItemKind::Login,
                title: "MonApp Complet".into(),
                urls: vec!["https://monapp.example".into()],
                username: "alice@example.com".into(),
                password: Zeroizing::new("existing-pw".into()),
                totp_uri: Some(Zeroizing::new(
                    "otpauth://totp/MonApp:alice@example.com?secret=JBSWY3DPEHPK3PXP".into(),
                )),
                notes: Zeroizing::new("note locale".into()),
                custom_fields: Vec::new(),
                tags: Vec::new(),
                favorite: false,
                attachments: Vec::new(),
                passkeys: Vec::new(),
            },
        )
        .unwrap();

    // Re-import a 1PUX containing:
    // 1. Same Instagram compte-a WITH password & 2FA -> must backfill without duplicating
    // 2. Different Instagram compte-b (same title, different username) -> must be created as new
    // 3. Same MonApp Complet with different password -> must be skipped without overwriting
    let data = r#"{
      "accounts": [{
        "vaults": [{
          "attrs": { "name": "Personal", "type": "P" },
          "items": [
            {
              "state": "active",
              "categoryUuid": "001",
              "overview": { "title": "Instagram", "url": "https://instagram.com" },
              "details": {
                "loginFields": [
                  { "designation": "username", "value": "compte-a@example.com" },
                  { "designation": "password", "value": "recovered-pw-a" }
                ],
                "sections": [{
                  "title": "",
                  "fields": [{ "id": "TOTP_a", "title": "2FA", "value": { "totp": "JBSWY3DPEHPK3PXP" } }]
                }]
              }
            },
            {
              "state": "active",
              "categoryUuid": "001",
              "overview": { "title": "Instagram", "url": "https://instagram.com" },
              "details": {
                "loginFields": [
                  { "designation": "username", "value": "compte-b@example.com" },
                  { "designation": "password", "value": "pw-b" }
                ]
              }
            },
            {
              "state": "active",
              "categoryUuid": "001",
              "overview": { "title": "MonApp Complet", "url": "https://monapp.example" },
              "details": {
                "loginFields": [
                  { "designation": "username", "value": "alice@example.com" },
                  { "designation": "password", "value": "other-pw-must-not-overwrite" }
                ]
              }
            }
          ]
        }]
      }]
    }"#;
    let bytes = make_test_1pux(r#"{"version": 3}"#, data);
    let rep = store
        .import_1password_1pux_bytes(&bytes, OnePuxImportMode::PreserveVaults)
        .unwrap();
    assert_eq!(rep.imported, 1);
    assert_eq!(rep.passwords_added, 2);
    assert_eq!(rep.items_updated, 1);
    assert_eq!(rep.items_skipped, 1);

    let all = store.list_items(personal_id).unwrap();
    assert_eq!(all.len(), 3);

    assert_eq!(rep.items_conflicting, 1);
    // compte-a got its missing password & 2FA backfilled
    let updated_a = store.get_item(partial.id).unwrap();
    assert_eq!(updated_a.password.as_str(), "recovered-pw-a");
    assert!(updated_a.totp_uri.is_some());

    // MonApp Complet kept its existing password untouched
    let untouched = store.get_item(complete.id).unwrap();
    assert_eq!(untouched.password.as_str(), "existing-pw");

    // Re-importing the exact same 1PUX a second time is 100% idempotent (0 imported, 0 updated, 3 skipped)
    let rep2 = store
        .import_1password_1pux_bytes(&bytes, OnePuxImportMode::PreserveVaults)
        .unwrap();
    assert_eq!(rep2.imported, 0);
    assert_eq!(rep2.passwords_added, 0);
    assert_eq!(rep2.items_updated, 0);
    assert_eq!(rep2.items_skipped, 3);
    assert_eq!(store.list_items(personal_id).unwrap().len(), 3);
}

#[test]
fn export_cxf_roundtrip_preserves_passkeys_passwords_totp_vaults_and_lvbk_backup() {
    let (_d1, mut store1) = fresh("export-cxf-src.db");
    let personal = store1.ensure_personal_vault().unwrap();
    let team = store1.create_vault("Équipe", VaultKind::Shared).unwrap();

    // Create a login with password, TOTP, custom field, note, and a real generated WebAuthn passkey
    let (generated_pk, _reg) = crate::generate_passkey(&crate::PasskeyCreateRequest {
        user_verified: true,
        rp_id: "monapp.example".into(),
        rp_name: "MonApp".into(),
        user_name: "alice@example.com".into(),
        user_display_name: "Alice".into(),
        user_handle_b64: crate::encode_b64url(b"alice-handle-01"),
        challenge_b64: crate::encode_b64url(b"test-challenge"),
        origin: "https://monapp.example".into(),
        client_data_hash_b64: None,
        exclude_credential_ids: Vec::new(),
    })
    .unwrap();

    store1
        .put_item(
            personal,
            ItemDraft {
                id: None,
                kind: ItemKind::Login,
                title: "MonApp Passkey".into(),
                urls: vec!["https://monapp.example".into()],
                username: "alice@example.com".into(),
                password: Zeroizing::new("super-secret-pw".into()),
                totp_uri: Some(Zeroizing::new(
                    "otpauth://totp/MonApp:alice@example.com?secret=JBSWY3DPEHPK3PXP&issuer=MonApp"
                        .into(),
                )),
                notes: Zeroizing::new("Note importante".into()),
                custom_fields: vec![crate::CustomField {
                    name: "Code client".into(),
                    value: Zeroizing::new("CLI-42".into()),
                    kind: "text".into(),
                    section: "Détails".into(),
                }],
                tags: vec!["prod".into()],
                favorite: true,
                attachments: Vec::new(),
                passkeys: vec![generated_pk.clone()],
            },
        )
        .unwrap();
    store1
        .put_item(team, login("Serveur Équipe", "https://srv.example", "pw-srv"))
        .unwrap();

    // 1. Export full FIDO CXF v1.0 JSON
    let exported = store1.export_cxf_json(None, Some("MonCompte")).unwrap();
    assert_eq!(exported.items_exported, 2);
    assert_eq!(exported.passkeys_exported, 1);
    let parsed_json: serde_json::Value = serde_json::from_str(&exported.json).unwrap();
    assert_eq!(parsed_json["version"]["major"], 1);
    assert_eq!(parsed_json["version"]["minor"], 0);
    assert_eq!(parsed_json["exporterDisplayName"], "LocalVault");

    // 2. Import that CXF into a fresh store and verify lossless passkey + 2FA + password + vault roundtrip
    let (_d2, mut store2) = fresh("export-cxf-dst.db");
    let _ = store2.ensure_personal_vault().unwrap();
    let imp = store2.import_cxf_json(&exported.json, None).unwrap();
    assert_eq!(imp.items_created, 2);
    assert_eq!(imp.passkeys_imported, 1);

    let imported_all = store2.list_all_items().unwrap();
    let roundtripped = imported_all
        .iter()
        .find(|it| it.title == "MonApp Passkey")
        .unwrap();
    assert_eq!(roundtripped.username, "alice@example.com");
    assert_eq!(roundtripped.password.as_str(), "super-secret-pw");
    assert_eq!(roundtripped.notes.as_str(), "Note importante");
    assert!(roundtripped.favorite);
    assert_eq!(roundtripped.passkeys.len(), 1);
    assert_eq!(
        roundtripped.passkeys[0].credential_id,
        generated_pk.credential_id
    );
    assert_eq!(
        roundtripped.passkeys[0].private_key_pkcs8_b64.as_str(),
        generated_pk.private_key_pkcs8_b64.as_str()
    );
    assert_eq!(
        crate::totp_now(roundtripped.totp_uri.as_deref().unwrap())
            .unwrap()
            .code
            .len(),
        6
    );

    // 3. Also verify LVBK encrypted backup preserves passkeys
    let lvbk = store1.export_backup("backup-pass-123").unwrap();
    let d3 = tempfile::tempdir().unwrap();
    let restored_path = d3.path().join("restored.db");
    Store::restore_backup(&restored_path, "backup-pass-123", &lvbk).unwrap();
    let store3 = Store::open(&restored_path, "correct-horse").unwrap();
    let restored_pk = store3
        .list_all_items()
        .unwrap()
        .into_iter()
        .find(|it| it.title == "MonApp Passkey")
        .unwrap();
    assert_eq!(restored_pk.passkeys.len(), 1);
    assert_eq!(
        restored_pk.passkeys[0].credential_id,
        generated_pk.credential_id
    );

    // 4. Verify Role::Autofill cannot export secrets via CXF
    let (_d4, mut autofill_store) = fresh("export-cxf-autofill.db");
    let autofill_id = autofill_store.identity().unwrap();
    store1.invite(team, &autofill_id, Role::Autofill).unwrap();
    sync(&mut store1, &mut autofill_store);
    let err = autofill_store.export_cxf_json(Some(team), None);
    assert!(matches!(err, Err(Error::AccessDenied)));
}

#[test]
fn signup_checks_the_code_before_creating_the_database_and_consumes_it() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("signup.db");
    let secret = crate::generate_totp_secret().unwrap();
    let create = |code: &str| Store::create_with_account_totp(
        &db, "test-password", &KdfParams::testing(), "test-device", &secret, code,
    );
    assert!(matches!(create("not a code"), Err(Error::Totp(_))));
    assert!(!db.exists());
    let code = crate::totp_now(&secret).unwrap().code.to_string();
    let mut store = create(&code).unwrap();
    assert!(store.has_account_totp().unwrap().is_some());
    assert!(!store.needs_totp_on_this_device().unwrap());
    store.set_device_id("second-device").unwrap();
    assert!(store.needs_totp_on_this_device().unwrap());
    assert!(!store.verify_account_totp(&code).unwrap());
    drop(store);
    assert!(Store::open(&db, "incorrect").is_err());
    let store = Store::open(&db, "test-password").unwrap();
    assert!(store.has_account_totp().unwrap().is_some());
}

#[test]
fn device_unlock_uses_code_arrival_before_slow_open_and_blocks_replay() {
    use crate::DeviceCode;

    let (dir, mut store) = fresh("device-time.db");
    let path = dir.path().join("device-time.db");
    let password = "correct-horse";
    let setup = 1_700_000_100;
    let arrival = setup + 59;
    let delayed = arrival + 31;
    let secret = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
    let code_at = |time| crate::totp::totp_for_base32_at(secret, time).unwrap();
    store.set_time_ms(setup * 1000);
    store.set_device_id("original").unwrap();
    store.enable_account_totp(password, secret, &code_at(setup)).unwrap();
    let personal = store.ensure_personal_vault().unwrap();
    let digits = code_at(arrival);
    store.set_time_ms(delayed * 1000);
    // Two period boundaries have passed since receipt. The former late check fails.
    assert!(!store.verify_account_totp(&digits).unwrap());
    drop(store);

    let attempt = |device, time| {
        Store::open_for_device(&path, password, device, Some(DeviceCode::at(&digits, time)))
    };
    assert!(Store::open_for_device(&path, password, "phone", None).unwrap().is_none());
    assert!(matches!(
        Store::open_for_device(&path, "wrong-password", "phone", Some(DeviceCode::at(&digits, arrival))),
        Err(Error::BadPassword)
    ));
    assert!(attempt("phone", delayed).unwrap().is_none());
    assert!(Store::open_for_device(&path, password, "phone", None).unwrap().is_none());
    let opened = attempt("phone", arrival).unwrap().unwrap();
    assert!(opened.vault_ids().unwrap().contains(&personal));
    assert!(!opened.needs_totp_on_this_device().unwrap());
    drop(opened);
    assert!(attempt("another-phone", arrival).unwrap().is_none());
    assert!(Store::open_for_device(&path, password, "phone", None).unwrap().is_some());
}

#[test]
fn failed_vault_loading_never_approves_the_phone() {
    let (dir, mut store) = fresh("device-trust.db");
    let path = dir.path().join("device-trust.db");
    let setup = 1_700_000_100;
    let secret = crate::generate_totp_secret().unwrap();
    let code_at = |time| crate::totp::totp_for_base32_at(&secret, time).unwrap();
    store.set_time_ms(setup * 1000);
    store.set_device_id("original").unwrap();
    store.enable_account_totp("correct-horse", &secret, &code_at(setup)).unwrap();
    store.ensure_personal_vault().unwrap();
    drop(store);

    let db = rusqlite::Connection::open(&path).unwrap();
    assert_eq!(db.execute("UPDATE wrapped_keys SET signature = zeroblob(64)", []).unwrap(), 1);
    let code = code_at(setup + 30);
    assert!(matches!(
        Store::open_for_device(
            &path,
            "correct-horse",
            "new-phone",
            Some(crate::DeviceCode::at(&code, setup + 30)),
        ),
        Err(Error::BadSignature)
    ));
    assert!(Store::open_for_device(&path, "correct-horse", "new-phone", None).unwrap().is_none());
}

#[test]
fn linked_phone_distinguishes_explicit_recovery_from_missing_sync() {
    let (dir, mut phone) = fresh("phone.db");
    let (_mac_dir, mac) = fresh("mac.db");
    phone.mark_own_device(&mac.identity().unwrap(), false).unwrap();
    assert!(!phone.can_start_account_totp().unwrap());
    let recovery = phone.create_recovery_code().unwrap();
    let secret = crate::generate_totp_secret().unwrap();
    let code = crate::totp_now(&secret).unwrap().code.to_string();
    phone.enable_account_totp("correct-horse", &secret, &code).unwrap();
    assert!(!phone.can_start_account_totp().unwrap());
    drop(phone);
    let restored = Store::recover_with_code(&dir.path().join("phone.db"), &recovery, "new-test-password").unwrap();
    assert_eq!(restored.other_own_device_count().unwrap(), 1);
    assert!(restored.has_account_totp().unwrap().is_none());
    assert!(restored.can_start_account_totp().unwrap());
}

#[test]
fn account_totp_guard_lifecycle_anti_replay_and_recovery_reset() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("totp-guard.db");
    let mut store = Store::create(&db_path, "correct-horse", &KdfParams::testing()).unwrap();
    let t0 = 1_700_000_100u64;
    store.set_time_ms(t0 * 1000);

    assert!(store.has_account_totp().unwrap().is_none());
    let recovery = store.create_recovery_code().unwrap();

    let secret = crate::generate_totp_secret().unwrap();
    assert_eq!(secret.len(), 32);
    let uri = crate::build_totp_otpauth_uri("LocalVault", "MonApp", &secret);
    assert!(uri.starts_with("otpauth://totp/LocalVault:MonApp?secret="));

    // Generate valid code at deterministic t0
    let valid_code_0 = crate::totp::totp_for_base32_at(&secret, t0).unwrap();

    // Wrong master password rejected
    assert!(matches!(
        store.enable_account_totp("wrong-pass", &secret, &valid_code_0),
        Err(Error::BadPassword)
    ));
    // Wrong TOTP code rejected
    let wrong_code = if valid_code_0 == "000000" { "111111" } else { "000000" };
    assert!(matches!(
        store.enable_account_totp("correct-horse", &secret, wrong_code),
        Err(Error::Totp(_))
    ));

    // Enable succeeds with valid master password + valid code
    let created = store
        .enable_account_totp("correct-horse", &secret, &valid_code_0)
        .unwrap();
    assert_eq!(created, t0 * 1000);
    assert_eq!(store.has_account_totp().unwrap(), Some(t0 * 1000));

    // Replaying the exact same step immediately is rejected (anti-replay)
    assert!(!store.verify_account_totp(&valid_code_0).unwrap());

    // Advance time by 30s (next step) -> fresh code succeeds
    store.set_time_ms((t0 + 30) * 1000);
    let next_code = crate::totp::totp_for_base32_at(&secret, t0 + 30).unwrap();
    assert_eq!(next_code.len(), 6);
    assert!(store.verify_account_totp(&next_code).unwrap());

    // Changing master password keeps the encrypted totp_guard intact
    store
        .change_master_password("correct-horse", "new-strong-pass-123")
        .unwrap();
    assert!(store.has_account_totp().unwrap().is_some());

    // Moving to another authenticator app takes the password, the current code and a code
    // from the new app; a wrong password or a replayed code changes nothing.
    let new_secret = crate::generate_totp_secret().unwrap();
    let current_code = crate::totp::totp_for_base32_at(&secret, t0 + 60).unwrap();
    let new_code = crate::totp::totp_for_base32_at(&new_secret, t0 + 60).unwrap();
    store.set_time_ms((t0 + 60) * 1000);
    assert!(matches!(
        store.replace_account_totp("wrong-pass", &current_code, &new_secret, &new_code),
        Err(Error::BadPassword)
    ));
    assert!(matches!(
        store.replace_account_totp("new-strong-pass-123", &next_code, &new_secret, &new_code),
        Err(Error::Totp(_))
    ));
    assert!(matches!(
        store.replace_account_totp("new-strong-pass-123", &current_code, &new_secret, "000000"),
        Err(Error::Totp(_))
    ));
    store
        .replace_account_totp("new-strong-pass-123", &current_code, &new_secret, &new_code)
        .unwrap();
    store.set_time_ms((t0 + 90) * 1000);
    let old_app_code = crate::totp::totp_for_base32_at(&secret, t0 + 90).unwrap();
    let new_app_code = crate::totp::totp_for_base32_at(&new_secret, t0 + 90).unwrap();
    assert!(!store.verify_account_totp(&old_app_code).unwrap());
    assert!(store.verify_account_totp(&new_app_code).unwrap());
    assert!(store.has_account_totp().unwrap().is_some());

    drop(store);
    let recovered = Store::recover_with_code(&db_path, &recovery, "recovered-pass-999").unwrap();
    assert!(recovered.has_account_totp().unwrap().is_none());
}

#[test]
fn tfa_directory_lookup_bundled_subdomains_aliases_and_overlay() {
    assert!(crate::bundled_domain_count() > 1500);

    let gh = crate::lookup_tfa_support("https://github.com/login", None).unwrap();
    assert_eq!(gh.domain, "github.com");
    assert!(gh.documentation_url.is_some());

    let sub = crate::lookup_tfa_support("https://dashboard.stripe.com/settings", None).unwrap();
    assert_eq!(sub.domain, "stripe.com");

    let google = crate::lookup_tfa_support("https://accounts.google.com/signin", None).unwrap();
    assert_eq!(google.domain, "gmail.com");

    let ovh = crate::lookup_tfa_support("https://www.ovhcloud.com/fr/", None).unwrap();
    assert_eq!(ovh.domain, "ovh.com");

    assert!(crate::lookup_tfa_support("http://localhost:3000", None).is_none());
    assert!(crate::lookup_tfa_support("https://nonexistent-example-12345.invalid", None).is_none());

    let parsed = crate::parse_tfa_directory_v4_totp_json(
        r#"{
            "custom-app.example": {
                "methods": ["totp"],
                "documentation": "https://custom-app.example/help/2fa"
            },
            "sms-only.example": {
                "methods": ["sms"]
            }
        }"#,
    )
    .unwrap();
    assert_eq!(parsed.len(), 1);
    let hit = crate::lookup_tfa_support("https://app.custom-app.example", Some(&parsed)).unwrap();
    assert_eq!(hit.domain, "custom-app.example");
    assert_eq!(
        hit.documentation_url.as_deref(),
        Some("https://custom-app.example/help/2fa")
    );
}

#[test]
fn security_audit_hibp_and_encrypted_activity_log() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("vault.db");
    let mut store =
        Store::create(&db_path, "master-strong-pass-123!", &KdfParams::testing()).unwrap();
    let vault = store.ensure_personal_vault().unwrap();

    // 1. Weak + HTTP + 2FA-capable site
    let d1 = login("GitHub", "http://github.com/login", "123456");
    let item1 = store.put_item(vault, d1).unwrap();

    // 2. Reused password on Stripe + 2FA-capable
    let d2 = login("Stripe", "https://dashboard.stripe.com", "SharedPass!2026#Strong");
    let item2 = store.put_item(vault, d2).unwrap();

    // 3. Reused password on local dev server (HTTP localhost must NOT trigger insecure_http)
    let d3 = login("Local Dev", "http://localhost:8080", "SharedPass!2026#Strong");
    let _item3 = store.put_item(vault, d3).unwrap();

    // 4. Strong + TOTP already enabled -> zero alerts
    let mut d4 = login("Cloudflare", "https://dash.cloudflare.com", "X9!mK#2qL$8vR@5nZ&3p");
    d4.totp_uri = Some(Zeroizing::new(
        "otpauth://totp/Cloudflare:me?secret=JBSWY3DPEHPK3PXP".into(),
    ));
    let item4 = store.put_item(vault, d4).unwrap();

    let items = store.list_all_items().unwrap();
    let mut breached = std::collections::HashMap::new();
    breached.insert(item1.id, 42_000u64);

    let report = crate::audit_items(&items, &breached, None, &std::collections::HashSet::new());
    assert_eq!(report.total_logins, 4);
    assert_eq!(report.breached_ids, vec![item1.id.to_string()]);
    assert_eq!(report.weak_ids, vec![item1.id.to_string()]);
    assert_eq!(report.insecure_http_ids, vec![item1.id.to_string()]);
    assert_eq!(report.reused_ids.len(), 2);
    assert!(report.two_fa_available_ids.contains(&item1.id.to_string()));
    assert!(report.two_fa_available_ids.contains(&item2.id.to_string()));
    assert!(!report.two_fa_available_ids.contains(&item4.id.to_string()));
    assert_eq!(
        report.item_severities.get(&item1.id.to_string()),
        Some(&crate::AlertSeverity::Critical)
    );
    assert_eq!(
        report.item_severities.get(&item2.id.to_string()),
        Some(&crate::AlertSeverity::Warning)
    );
    assert!(!report.item_severities.contains_key(&item4.id.to_string()));

    // HIBP k-anonymity range check (SHA-1("password") = 5BAA61E4C9B93F3F0682250B6CF8331B7EE68FD8)
    let (prefix, suffix) = crate::hibp_prefix_and_suffix("password");
    assert_eq!(prefix, "5BAA6");
    assert_eq!(suffix, "1E4C9B93F3F0682250B6CF8331B7EE68FD8");
    let body = "00000000000000000000000000000000000:0\r\n1E4C9B93F3F0682250B6CF8331B7EE68FD8:9876543\r\n";
    assert_eq!(crate::parse_hibp_range_response(body, &suffix), Some(9_876_543));
    assert_eq!(
        crate::parse_hibp_range_response(body, "00000000000000000000000000000000000"),
        None
    );

    // Dismiss alert persists and hides it from subsequent audits
    let tfa_key = crate::SecurityAlertKind::TwoFaAvailable.alert_key(&item2.id.to_string());
    store.dismiss_alert(&tfa_key).unwrap();
    let dismissed: std::collections::HashSet<String> =
        store.list_dismissed_alerts().unwrap().into_iter().collect();
    assert!(dismissed.contains(&tfa_key));
    let report_after = crate::audit_items(&items, &breached, None, &dismissed);
    assert_eq!(report_after.dismissed_count, 1);
    assert!(!report_after.alerts.iter().any(|a| a.key == tfa_key));

    store.restore_alert(&tfa_key).unwrap();
    assert!(store.list_dismissed_alerts().unwrap().is_empty());

    // Encrypted local activity log
    store
        .record_activity("unlock", "Coffre déverrouillé", "Touch ID", None, Some(vault))
        .unwrap();
    store
        .record_activity(
            "breach_check",
            "Vérification des fuites",
            "1 mot de passe compromis",
            Some(item1.id),
            Some(vault),
        )
        .unwrap();
    let events = store.list_activity(20).unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].kind, "breach_check");
    assert_eq!(events[1].kind, "unlock");

    // Verify activity payload is encrypted at rest on disk (plaintext string not present)
    let raw_bytes = std::fs::read(&db_path).unwrap();
    assert!(
        !raw_bytes
            .windows("Vérification des fuites".len())
            .any(|w| w == "Vérification des fuites".as_bytes())
    );

    store.clear_activity().unwrap();
    assert!(store.list_activity(20).unwrap().is_empty());
}

fn push_proto_varint(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let mut b = (v & 0x7f) as u8;
        v >>= 7;
        if v != 0 {
            b |= 0x80;
        }
        out.push(b);
        if v == 0 {
            break;
        }
    }
}

fn push_proto_bytes(out: &mut Vec<u8>, field_num: u64, data: &[u8]) {
    push_proto_varint(out, (field_num << 3) | 2);
    push_proto_varint(out, data.len() as u64);
    out.extend_from_slice(data);
}

fn push_proto_uint(out: &mut Vec<u8>, field_num: u64, val: u64) {
    push_proto_varint(out, field_num << 3);
    push_proto_varint(out, val);
}

fn build_gauth_otp(
    secret: &[u8],
    name: &str,
    issuer: &str,
    algo: u64,
    digits: u64,
    otp_type: u64,
) -> Vec<u8> {
    let mut msg = Vec::new();
    push_proto_bytes(&mut msg, 1, secret);
    push_proto_bytes(&mut msg, 2, name.as_bytes());
    if !issuer.is_empty() {
        push_proto_bytes(&mut msg, 3, issuer.as_bytes());
    }
    push_proto_uint(&mut msg, 4, algo);
    push_proto_uint(&mut msg, 5, digits);
    push_proto_uint(&mut msg, 6, otp_type);
    msg
}

#[test]
fn google_auth_migration_parse_match_import_and_move_totp() {
    use base64::Engine as _;

    let mut payload = Vec::new();
    // 1. GitHub matching existing login without TOTP
    push_proto_bytes(
        &mut payload,
        1,
        &build_gauth_otp(b"1234567890", "GitHub:alice@example.com", "GitHub", 1, 1, 2),
    );
    // 2. Stripe with same email (must NOT attach to GitHub or Amazon — must create new)
    push_proto_bytes(
        &mut payload,
        1,
        &build_gauth_otp(b"abcdefghij", "alice@example.com", "Stripe", 2, 2, 2),
    );
    // 3. Legacy HOTP counter entry (must be flagged unsupported_hotp)
    push_proto_bytes(
        &mut payload,
        1,
        &build_gauth_otp(b"hotpsecret", "OldToken:bob", "OldToken", 1, 1, 1),
    );
    push_proto_uint(&mut payload, 2, 1); // version
    push_proto_uint(&mut payload, 3, 2); // batch_size
    push_proto_uint(&mut payload, 4, 0); // batch_index
    push_proto_uint(&mut payload, 5, 42); // batch_id

    let encoded = base64::engine::general_purpose::STANDARD.encode(&payload);
    let url_encoded = encoded.replace('+', "%2B").replace('/', "%2F").replace('=', "%3D");
    let qr = format!("otpauth-migration://offline?data={url_encoded}");

    let batch = crate::parse_google_auth_qr(&qr).unwrap();
    assert_eq!(batch.batch_size, 2);
    assert_eq!(batch.batch_index, 0);
    assert_eq!(batch.batch_id, 42);
    assert_eq!(batch.entries.len(), 3);
    assert_eq!(batch.entries[0].issuer, "GitHub");
    assert_eq!(batch.entries[0].account, "alice@example.com");
    assert!(!batch.entries[0].is_hotp);
    assert_eq!(batch.entries[1].algorithm, "SHA256");
    assert_eq!(batch.entries[1].digits, 8);
    assert!(batch.entries[2].is_hotp);

    // Multi-entry migration QR rejected by single-item scanner helper
    let single_err = crate::normalize_single_totp_qr(&qr).unwrap_err();
    assert!(single_err.to_string().contains("Google Authenticator"));

    // Single standard otpauth URI accepted
    assert!(
        crate::normalize_single_totp_qr(&batch.entries[0].totp_uri)
            .unwrap()
            .starts_with("otpauth://totp/")
    );

    let (_dir, mut store) = fresh("gauth.db");
    let vault = store.ensure_personal_vault().unwrap();

    let mut gh_draft = login("GitHub", "https://github.com", "secret-gh");
    gh_draft.username = "alice@example.com".into();
    let gh_item = store.put_item(vault, gh_draft).unwrap();

    let mut amz_draft = login("Amazon", "https://amazon.fr", "secret-amz");
    amz_draft.username = "alice@example.com".into();
    let amz_item = store.put_item(vault, amz_draft).unwrap();

    let preview = store.preview_google_auth_entries(&batch.entries).unwrap();
    assert_eq!(preview.len(), 3);
    assert_eq!(preview[0].suggested_action, "attach");
    assert_eq!(preview[0].matched_item_id.as_deref(), Some(gh_item.id.to_string().as_str()));
    // Stripe shares alice@example.com with Amazon/GitHub, must create new instead of cross-attaching
    assert_eq!(preview[1].suggested_action, "create");
    assert!(preview[1].matched_item_id.is_none());
    assert_eq!(preview[2].suggested_action, "unsupported_hotp");

    let decisions: Vec<crate::GoogleAuthDecision> = preview
        .iter()
        .map(|m| crate::GoogleAuthDecision {
            action: match m.suggested_action.as_str() {
                "attach" => "attach".into(),
                "create" => "create".into(),
                _ => "skip".into(),
            },
            target_item_id: m.matched_item_id.clone(),
            vault_id: None,
            title: m.issuer.clone(),
            username: m.account.clone(),
            totp_uri: m.totp_uri.clone(),
        })
        .collect();

    let report = store.apply_google_auth_import(decisions, vault).unwrap();
    assert_eq!(report.attached, 1);
    assert_eq!(report.created, 1);
    assert_eq!(report.skipped, 1);

    let gh_after = store.get_item(gh_item.id).unwrap();
    assert!(gh_after.totp_uri.is_some());
    assert!(totp_now(gh_after.totp_uri.as_deref().unwrap()).is_ok());

    // Re-previewing the same batch detects duplicates cleanly
    let preview_again = store.preview_google_auth_entries(&batch.entries).unwrap();
    assert_eq!(preview_again[0].suggested_action, "skip_duplicate");
    assert_eq!(preview_again[1].suggested_action, "skip_duplicate");

    // Add recovery codes to GitHub then move 2FA + recovery codes to Amazon
    let mut gh_with_rec = store.get_item(gh_item.id).unwrap();
    gh_with_rec.custom_fields.push(crate::CustomField {
        name: "Codes de secours 2FA".into(),
        value: Zeroizing::new("ABCD-1234\nEFGH-5678".into()),
        kind: "recovery_codes".into(),
        section: String::new(),
    });
    store.commit_updated_item(gh_with_rec).unwrap();

    let move_report = store.move_totp(gh_item.id, amz_item.id, true, false).unwrap();
    assert!(move_report.moved_recovery_codes);

    let gh_final = store.get_item(gh_item.id).unwrap();
    let amz_final = store.get_item(amz_item.id).unwrap();
    assert!(gh_final.totp_uri.is_none());
    assert!(gh_final.custom_fields.is_empty());
    assert!(amz_final.totp_uri.is_some());
    assert_eq!(amz_final.custom_fields.len(), 1);
}

#[test]
fn universal_csv_imports_browsers_and_deduplicates_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::create(&dir.path().join("v.db"), "master-pass-1234", &KdfParams::testing()).unwrap();
    let vault = store.ensure_personal_vault().unwrap();

    // 1. Firefox CSV (no title column! Must derive clean titles from URL)
    let firefox_csv = "\
\"url\",\"username\",\"password\",\"httpRealm\",\"formActionOrigin\",\"guid\",\"timeCreated\",\"timeLastUsed\",\"timePasswordChanged\"
\"https://accounts.google.com/signin\",\"alice@example.com\",\"secret-1\",\"\",\"https://accounts.google.com\",\"{1}\",\"1700000000000\",\"1700000000000\",\"1700000000000\"
\"https://github.com/login\",\"alice-dev\",\"secret-2\",\"\",\"https://github.com\",\"{2}\",\"1700000000000\",\"1700000000000\",\"1700000000000\"
";
    let ff_preview = crate::preview_csv_text(firefox_csv).unwrap();
    assert_eq!(ff_preview.source_id, "firefox");
    assert_eq!(ff_preview.total_items, 2);
    assert_eq!(ff_preview.sample_titles, vec!["Google", "Github"]);

    let ff_rep = store.import_csv_smart(vault, firefox_csv).unwrap();
    assert_eq!(ff_rep.source_id, "firefox");
    assert_eq!(ff_rep.imported, 2);
    assert_eq!(ff_rep.items_skipped, 0);

    // 2. Re-importing the exact same Firefox CSV skips duplicates
    let ff_rep_again = store.import_csv_smart(vault, firefox_csv).unwrap();
    assert_eq!(ff_rep_again.imported, 0);
    assert_eq!(ff_rep_again.items_updated, 0);
    assert_eq!(ff_rep_again.items_skipped, 2);

    // 3. Safari / Apple Passwords CSV enriches the existing GitHub login with TOTP + note
    let apple_csv = "\
Title,URL,Username,Password,Notes,OTPAuth
Github,https://github.com/login,alice-dev,secret-2,Compte principal,otpauth://totp/GitHub:alice-dev?secret=JBSWY3DPEHPK3PXP&issuer=GitHub
Apple,https://account.apple.com,alice@icloud.com,apple-secret,,
";
    let apple_prev = crate::preview_csv_text(apple_csv).unwrap();
    assert_eq!(apple_prev.source_id, "apple");
    assert_eq!(apple_prev.with_totp, 1);

    let apple_rep = store.import_csv_smart(vault, apple_csv).unwrap();
    assert_eq!(apple_rep.imported, 1); // Apple
    assert_eq!(apple_rep.items_updated, 1); // GitHub enriched with TOTP + note
    assert_eq!(apple_rep.with_totp, 1);

    // 4. Chrome CSV
    let chrome_csv = "\
name,url,username,password,note
Stripe,https://dashboard.stripe.com,billing@example.com,stripe-secret,Facturation
";
    let chrome_prev = crate::preview_csv_text(chrome_csv).unwrap();
    assert_eq!(chrome_prev.source_id, "chrome");
    let chrome_rep = store.import_csv_smart(vault, chrome_csv).unwrap();
    assert_eq!(chrome_rep.imported, 1);

    // 5. Bitwarden CSV (folder -> tag, favorite -> true, login_totp -> totp_uri)
    let bitwarden_csv = "\
folder,favorite,type,name,notes,fields,reprompt,login_uri,login_username,login_password,login_totp
Travail,1,login,Cloudflare,DNS prod,,0,https://dash.cloudflare.com,ops@example.com,cf-secret,JBSWY3DPEHPK3PXP
";
    let bw_prev = crate::preview_csv_text(bitwarden_csv).unwrap();
    assert_eq!(bw_prev.source_id, "bitwarden");
    assert_eq!(bw_prev.favorites_count, 1);
    assert_eq!(bw_prev.with_totp, 1);
    let bw_rep = store.import_csv_smart(vault, bitwarden_csv).unwrap();
    assert_eq!(bw_rep.imported, 1);

    // 6. Semicolon European CSV
    let semi_csv = "Titre;URL;Nom d'utilisateur;Mot de passe;Notes\nImpots;https://impots.gouv.fr;123456;gouv-pass;Fiscal\n";
    let semi_rep = store.import_csv_smart(vault, semi_csv).unwrap();
    assert_eq!(semi_rep.imported, 1);

    // 7. Random non-password CSV (e.g. bank statement) must be rejected cleanly
    let bank_csv = "Date,Montant,Libelle\n2026-12-01,-42.50,Boulangerie\n";
    assert!(crate::preview_csv_text(bank_csv).is_err());
}






#[test]
fn vault_details_reach_every_member_and_only_managers_change_them() {
    let (_alice_dir, mut alice) = fresh("alice.db");
    let (_bob_dir, mut bob) = fresh("bob.db");
    let vault = alice.create_vault("Cuisine", VaultKind::Shared).unwrap();
    let bob_id = bob.identity().unwrap();
    alice.invite(vault, &bob_id, Role::Editor).unwrap();
    alice
        .set_vault_details(vault, "  Kitchen  ", "fluent:chef", "Suppliers and tablets")
        .unwrap();
    let bundle = alice.share_bundle(vault, &bob_id.ed25519).unwrap();
    bob.accept_share_bundle(&bundle).unwrap();
    let seen = bob.list_vaults().unwrap().into_iter().find(|v| v.id == vault).unwrap();
    assert_eq!(seen.name, "Kitchen");
    assert_eq!(seen.icon, "fluent:chef");
    assert_eq!(seen.description, "Suppliers and tablets");

    // An editor may not rename the vault.
    assert!(matches!(
        bob.set_vault_details(vault, "Mine", "", "").unwrap_err(),
        Error::AccessDenied
    ));

    // A later change wins on the other device too.
    alice.set_vault_details(vault, "Kitchen 2", "", "").unwrap();
    sync(&mut alice, &mut bob);
    let seen = bob.list_vaults().unwrap().into_iter().find(|v| v.id == vault).unwrap();
    assert_eq!(seen.name, "Kitchen 2");
    assert_eq!(seen.icon, "");
    assert_eq!(seen.description, "");
}

#[test]
fn vault_details_refuse_bad_values_and_forged_records() {
    let (_alice_dir, mut alice) = fresh("alice.db");
    let (_bob_dir, mut bob) = fresh("bob.db");
    let vault = alice.create_vault("Cuisine", VaultKind::Shared).unwrap();
    for (name, icon) in [
        ("", ""),
        ("x".repeat(81).as_str(), ""),
        ("Ok", "https://tracker.example/pixel.png"),
        ("Ok", "fluent:../etc"),
        ("Ok", "data:image/svg+xml;base64,PHN2Zz4="),
    ] {
        assert!(matches!(
            alice.set_vault_details(vault, name, icon, "").unwrap_err(),
            Error::Message(_)
        ));
    }
    let big_picture = format!("data:image/webp;base64,{}", "A".repeat(crate::VAULT_ICON_MAX_BYTES));
    assert!(alice.set_vault_details(vault, "Ok", &big_picture, "").is_err());
    alice
        .set_vault_details(vault, "Ok", "data:image/webp;base64,UklGRg==", "")
        .unwrap();

    let bob_id = bob.identity().unwrap();
    alice.invite(vault, &bob_id, Role::Editor).unwrap();
    let mut bundle = alice.share_bundle(vault, &bob_id.ed25519).unwrap();
    // A changed name no longer matches its signature: the record is left out, the rest applies.
    bundle.vault_details[0].name = "Forged".into();
    bob.accept_share_bundle(&bundle).unwrap();
    let seen = bob.list_vaults().unwrap().into_iter().find(|v| v.id == vault).unwrap();
    assert_eq!(seen.name, "Cuisine");
}

#[test]
fn vault_details_survive_a_backup() {
    let (dir, mut alice) = fresh("alice.db");
    let vault = alice.create_vault("Cuisine", VaultKind::Shared).unwrap();
    alice.set_vault_details(vault, "Kitchen", "fluent:chef", "Notes").unwrap();
    let backup = alice.export_backup("backup-phrase").unwrap();
    let restored_path = dir.path().join("restored.db");
    Store::restore_backup(&restored_path, "backup-phrase", &backup).unwrap();
    let restored = Store::open(&restored_path, "correct-horse").unwrap();
    let seen = restored.list_vaults().unwrap().into_iter().find(|v| v.id == vault).unwrap();
    assert_eq!(seen.name, "Kitchen");
    assert_eq!(seen.icon, "fluent:chef");
    assert_eq!(seen.description, "Notes");
}

#[test]
fn a_vault_closed_to_an_app_stays_locked_there_but_not_for_its_managers_on_desktop() {
    use crate::{AgentAccess, AppKind, VaultAccess};
    let (_alice_dir, mut alice) = fresh("alice.db");
    let (_bob_dir, mut bob) = fresh("bob.db");
    let vault = alice.create_vault("Direction", VaultKind::Shared).unwrap();
    let open = alice.create_vault("Restaurant", VaultKind::Shared).unwrap();
    let bob_id = bob.identity().unwrap();
    for id in [vault, open] {
        alice.invite(id, &bob_id, Role::Editor).unwrap();
        let bundle = alice.share_bundle(id, &bob_id.ed25519).unwrap();
        bob.accept_share_bundle(&bundle).unwrap();
    }
    let secret = alice
        .put_item(vault, login("Banque", "https://banque.example", "s3cret"))
        .unwrap();
    let closed = VaultAccess {
        desktop: false,
        mobile: false,
        browser: false,
        cli: true,
        agents: AgentAccess::None,
    };
    assert!(matches!(
        bob.set_vault_access(vault, closed).unwrap_err(),
        Error::AccessDenied
    ));
    alice.set_vault_access(vault, closed).unwrap();
    sync(&mut alice, &mut bob);

    // On Bob's phone the vault and its items are gone; the other vault still works.
    bob.set_app(AppKind::Mobile);
    let names: Vec<String> = bob.list_vaults().unwrap().into_iter().map(|v| v.name).collect();
    assert_eq!(names, vec!["Restaurant".to_string()]);
    assert!(bob.get_item(secret.id).is_err());
    assert!(bob.list_all_items().unwrap().iter().all(|item| item.vault_id != vault));
    assert!(bob.put_item(vault, login("X", "https://x.example", "x")).is_err());
    bob.put_item(open, login("Y", "https://y.example", "y")).unwrap();

    // Closing a vault never stops it from syncing.
    alice.set_vault_access(vault, VaultAccess::default()).unwrap();
    sync(&mut alice, &mut bob);
    assert_eq!(bob.get_item(secret.id).unwrap().password.as_str(), "s3cret");

    // The command line stays open, agents follow the rule, and a manager keeps desktop access.
    alice.set_vault_access(vault, closed).unwrap();
    assert!(alice.vault_open_to(vault, AppKind::Cli).unwrap());
    assert!(!alice.vault_open_to(vault, AppKind::Browser).unwrap());
    assert_eq!(alice.agent_access(vault).unwrap(), AgentAccess::None);
    alice.set_app(AppKind::Desktop);
    assert_eq!(alice.get_item(secret.id).unwrap().password.as_str(), "s3cret");
    sync(&mut alice, &mut bob);
    bob.set_app(AppKind::Desktop);
    assert!(bob.get_item(secret.id).is_err());

    // Renaming keeps the access rule.
    alice.set_vault_details(vault, "Direction 2", "", "").unwrap();
    let info = alice.list_vaults().unwrap().into_iter().find(|v| v.id == vault).unwrap();
    assert_eq!(info.access, closed);
}

#[test]
fn a_phone_still_rotates_keys_and_keeps_one_personal_vault_when_vaults_are_closed_to_it() {
    use crate::{AgentAccess, AppKind, VaultAccess};
    let (_alice_dir, mut alice) = fresh("alice.db");
    let (_bob_dir, mut bob) = fresh("bob.db");
    let personal = alice.ensure_personal_vault().unwrap();
    let vault = alice.create_vault("Direction", VaultKind::Shared).unwrap();
    let bob_id = bob.identity().unwrap();
    alice.invite(vault, &bob_id, Role::Editor).unwrap();
    let bundle = alice.share_bundle(vault, &bob_id.ed25519).unwrap();
    bob.accept_share_bundle(&bundle).unwrap();
    alice
        .put_item(vault, login("Banque", "https://banque.example", "s3cret"))
        .unwrap();
    let closed = VaultAccess {
        mobile: false,
        agents: AgentAccess::None,
        ..VaultAccess::default()
    };
    alice.set_vault_access(vault, closed).unwrap();
    alice.set_vault_access(personal, closed).unwrap();

    alice.set_app(AppKind::Mobile);
    // The Personal vault is still known, so no second one appears.
    assert_eq!(alice.ensure_personal_vault().unwrap(), personal);
    // Removing someone changes the vault key even though the phone cannot open the vault.
    alice.revoke(vault, &bob_id.ed25519).unwrap();
}

#[test]
fn editing_a_linked_copy_here_updates_the_other_copies() {
    let (_dir, mut store) = fresh("linked.db");
    let personal = store.ensure_personal_vault().unwrap();
    let agents = store.create_vault("Agents", VaultKind::Shared).unwrap();
    let original = store
        .put_item(personal, login("Site", "https://site.example", "first"))
        .unwrap();
    let copies = store.link_item_to_vaults(original.id, &[agents, agents]).unwrap();
    assert_eq!(copies.len(), 1);
    let copy = &copies[0];
    assert_eq!(copy.vault_id, agents);
    assert!(copy.link_id.is_some());
    assert!(store.link_item_to_vaults(original.id, &[agents]).unwrap().is_empty());

    let mut draft = login("Site", "https://site.example", "second");
    draft.id = Some(original.id);
    store.put_item(personal, draft).unwrap();
    assert_eq!(store.get_item(copy.id).unwrap().password.as_str(), "second");

    let mut from_copy = login("Site renamed", "https://site.example", "third");
    from_copy.id = Some(copy.id);
    store.put_item(agents, from_copy).unwrap();
    let back = store.get_item(original.id).unwrap();
    assert_eq!(back.password.as_str(), "third");
    assert_eq!(back.title, "Site renamed");

    store.delete_item(copy.id).unwrap();
    assert!(store.get_item(original.id).is_ok());
    assert!(store.linked_copies(original.id).unwrap().is_empty());
}

#[test]
fn someone_elses_edit_to_a_linked_copy_waits_until_it_is_chosen() {
    let (_alice_dir, mut alice) = fresh("alice.db");
    let (_bob_dir, mut bob) = fresh("bob.db");
    let personal = alice.ensure_personal_vault().unwrap();
    let family = alice.create_vault("Famille", VaultKind::Shared).unwrap();
    let original = alice
        .put_item(personal, login("Box", "https://box.example", "alice"))
        .unwrap();
    let copy = alice.link_item_to_vaults(original.id, &[family]).unwrap().remove(0);
    alice.invite(family, &bob.identity().unwrap(), Role::Editor).unwrap();
    sync(&mut alice, &mut bob);

    let mut edit = login("Box", "https://box.example", "bob");
    edit.id = Some(copy.id);
    bob.put_item(family, edit).unwrap();
    sync(&mut alice, &mut bob);

    assert_eq!(alice.get_item(copy.id).unwrap().password.as_str(), "bob");
    assert_eq!(alice.get_item(original.id).unwrap().password.as_str(), "alice");
    let others = alice.linked_copies(original.id).unwrap();
    assert!(!others[0].same_linked_content(&alice.get_item(original.id).unwrap()));

    // Alice's own edit of her copy leaves Bob's version alone, and so does an edit of Bob's copy.
    let mut mine = login("Box", "https://box.example", "alice-2");
    mine.id = Some(original.id);
    alice.put_item(personal, mine).unwrap();
    assert_eq!(alice.get_item(copy.id).unwrap().password.as_str(), "bob");
    let mut theirs = login("Box", "https://box.example", "bob");
    theirs.id = Some(copy.id);
    theirs.notes = Zeroizing::new("note".into());
    alice.put_item(family, theirs).unwrap();
    assert_eq!(alice.get_item(original.id).unwrap().password.as_str(), "alice-2");

    assert_eq!(alice.use_linked_version(copy.id).unwrap(), 1);
    assert_eq!(alice.get_item(original.id).unwrap().password.as_str(), "bob");

    let unlinked = alice.unlink_item(original.id).unwrap();
    assert!(unlinked.link_id.is_none());
    let mut later = login("Box", "https://box.example", "solo");
    later.id = Some(original.id);
    alice.put_item(personal, later).unwrap();
    assert_eq!(alice.get_item(copy.id).unwrap().password.as_str(), "bob");
}

#[test]
fn an_agent_vault_stays_readable_with_its_own_keys_once_locked() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agents.db");
    let mut store = Store::create(&path, "correct-horse", &KdfParams::testing()).unwrap();
    store.ensure_personal_vault().unwrap();
    let agents = store.create_vault("Agents", VaultKind::Shared).unwrap();
    let personal = store.ensure_personal_vault().unwrap();
    let login_item = store
        .put_item(agents, login("Admin", "https://admin.example", "agent-secret"))
        .unwrap();
    store
        .put_item(personal, login("Bank", "https://bank.example", "private"))
        .unwrap();
    let saved = store.agent_vault_keys(agents).unwrap().to_secret_string();
    store.lock();
    drop(store);

    let keys = crate::AgentVaultKeys::from_secret_string(agents, &saved).unwrap();
    let reader = crate::AgentVaultReader::open(&path, keys).unwrap();
    let items = reader.list_items().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].password.as_str(), "agent-secret");
    assert_eq!(reader.get_item(login_item.id).unwrap().title, "Admin");

    let wrong = crate::AgentVaultKeys::from_secret_string(personal, &saved).unwrap();
    let other = crate::AgentVaultReader::open(&path, wrong).unwrap();
    assert!(other.list_items().unwrap().is_empty());
    assert!(crate::AgentVaultKeys::from_secret_string(agents, "1:zz").is_err());
}

#[test]
fn cloud_envelope_hides_names_and_rejects_tampering_and_unrelated_devices() {
    let (_home, mut owner) = fresh("owner.db");
    let (_away, other) = fresh("other.db");
    let vault = owner.ensure_personal_vault().unwrap();
    let data = b"private folder name";
    let mut bytes = owner.seal_folder_delta(vault, data).unwrap();
    assert!(!bytes.windows(data.len()).any(|window| window == data));
    assert_eq!(&**owner.open_folder_delta(&bytes).unwrap(), data);
    assert!(other.open_folder_delta(&bytes).is_err());
    for end in 0..bytes.len() {
        assert!(owner.open_folder_delta(&bytes[..end]).is_err());
    }
    *bytes.last_mut().unwrap() ^= 1;
    assert!(owner.open_folder_delta(&bytes).is_err());
}

#[test]
fn recovery_does_not_change_the_password_until_the_existing_authenticator_is_verified() {
    let (dir, mut store) = fresh("recovery-atomic.db");
    let path = dir.path().join("recovery-atomic.db");
    let code = store.create_recovery_code().unwrap();
    let secret = crate::generate_totp_secret().unwrap();
    let past = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() - 90;
    store.set_time_ms(past * 1000);
    let initial = crate::totp::totp_for_base32_at(&secret, past).unwrap();
    store.enable_account_totp("correct-horse", &secret, &initial).unwrap();
    drop(store);
    let next = "new-password-recovery";
    assert!(Store::recover_with_authenticator(&path, &code, next, Some(("new", "x"))).is_err());
    assert!(Store::open(&path, next).is_err());
    let otp = crate::totp_now(&secret).unwrap().code;
    let mut store = Store::recover_with_authenticator(&path, &code, next, Some(("new", &otp))).unwrap();
    assert!(store.has_account_totp().unwrap().is_some());
    assert!(!store.needs_totp_on_this_device().unwrap());
    store.set_device_id("another-device").unwrap();
    assert!(store.needs_totp_on_this_device().unwrap());
}

#[test]
fn failed_kit_write_preserves_the_previous_recovery_slot() {
    let (dir, mut store) = fresh("kit.db");
    let old = store.create_recovery_code().unwrap();
    assert!(store.save_recovery_code(|_| Err(Error::Corrupt)).is_err());
    drop(store);
    assert!(Store::recover_with_code(&dir.path().join("kit.db"), &old, "after-recovery").is_ok());
}

#[test]
fn desktop_archive_then_apple_passkeys_sync_without_duplicate_logins() {
    use p256::ecdsa::{DerSignature, VerifyingKey, signature::Verifier as _};
    use p256::pkcs8::DecodePublicKey as _;
    use sha2::{Digest as _, Sha256};

    let (_mac_dir, mut mac) = fresh("desktop.db");
    let (_phone_dir, mut phone) = fresh("mobile.db");
    let vault = mac.create_vault("Team", VaultKind::Shared).unwrap();
    mac.invite(vault, &phone.identity().unwrap(), Role::Editor).unwrap();
    let archive = make_test_1pux(r#"{"version":3}"#, r#"{
      "accounts":[{"vaults":[{"attrs":{"name":"Team","type":"U"},"items":[{
        "categoryUuid":"001","overview":{"title":"Package registry","url":"https://www.registry.example",
        "watchtowerExclusions":{"passkeyAvailable":true}},
        "details":{"loginFields":[{"designation":"username","value":"demo"},
          {"designation":"password","value":"original"}]}
      }]}]}]}"#);
    let preview = preview_1password_1pux_bytes(&archive).unwrap();
    assert_eq!((preview.logins_without_passkeys, preview.passkeys_count), (1, 0));
    for expected in [1, 0] {
        let report = mac.import_1password_1pux_bytes(&archive, OnePuxImportMode::PreserveVaults).unwrap();
        assert_eq!((report.imported, report.items_updated), (expected, 0));
    }
    let id = mac.list_items(vault).unwrap()[0].id;
    sync(&mut mac, &mut phone);
    for expected_count in 1..=2 {
        let (key, registration) = crate::generate_passkey(&crate::PasskeyCreateRequest {
            user_verified: false,
            rp_id: "registry.example".into(),
            rp_name: "Registry".into(),
            user_name: "demo".into(),
            user_display_name: "Demo".into(),
            user_handle_b64: crate::encode_b64url(b"local-user"),
            challenge_b64: crate::encode_b64url(b"registration-challenge"),
            origin: "https://registry.example".into(),
            client_data_hash_b64: None,
            exclude_credential_ids: Vec::new(),
        }).unwrap();
        let credential = serde_json::json!({
            "type":"passkey", "rpId":key.rp_id, "userName":key.user_name,
            "credentialId":key.credential_id, "userHandle":key.user_handle_b64,
            "key":key.private_key_pkcs8_b64.as_str()
        });
        let exchange = serde_json::json!({
            "exporter":"1Password", "accounts":[{"items":[{
                "title":"registry.example", "credentials":[credential, credential]
            }]}]
        }).to_string();
        let projection = serde_json::json!({
            "exporter":"Credential Exchange", "selectedVaultId":vault,
            "items":[{"title":"registry.example","credentials":[credential]}]
        }).to_string();
        let other_vault = phone.ensure_personal_vault().unwrap();
        let refused = phone.import_apple_exchange(&projection, Some(other_vault)).unwrap();
        assert_eq!((refused.items_created, refused.items_updated, refused.items_deferred), (0, 0, 1));
        assert_eq!((refused.passkeys_count, refused.passkeys_deferred, refused.passkeys_unmatched), (1, 1, 1));
        assert!(phone.list_items(other_vault).unwrap().is_empty());
        for added in [1, 0] {
            let report = phone.import_apple_exchange(&exchange, Some(vault)).unwrap();
            assert_eq!(report.items_created, 0);
            assert_eq!(report.passkeys_imported, added);
            assert_eq!(report.passkeys_skipped, 2 - added);
            assert_eq!((report.passkeys_count, report.passkeys_repeated, report.passkeys_deferred), (2, 1, 0));
            assert_eq!(report.items_updated, added);
            sync(&mut phone, &mut mac);
        }
        let again = phone.import_apple_exchange(&projection, Some(vault)).unwrap();
        assert_eq!((again.items_created, again.items_updated, again.passkeys_skipped), (0, 0, 1));
        let entries = mac.list_items(vault).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, id);
        assert_eq!(entries[0].password.as_str(), "original");
        assert_eq!(entries[0].passkeys.len(), expected_count);
        let assertion = mac.sign_passkey_assertion(id, &key.credential_id, crate::PasskeyAssertRequest {
            user_verified: false,
            rp_id: "registry.example".into(),
            challenge_b64: crate::encode_b64url(b"verification-challenge"),
            origin: "https://registry.example".into(),
            client_data_hash_b64: None,
        }).unwrap();
        let public = crate::decode_b64_flexible(&registration.public_key_spki_b64).unwrap();
        let client = crate::decode_b64_flexible(assertion.client_data_json_b64.as_deref().unwrap()).unwrap();
        let mut signed = crate::decode_b64_flexible(&assertion.authenticator_data_b64).unwrap();
        signed.extend_from_slice(&Sha256::digest(client));
        let signature = crate::decode_b64_flexible(&assertion.signature_b64).unwrap();
        VerifyingKey::from_public_key_der(&public).unwrap()
            .verify(&signed, &DerSignature::from_bytes(&signature).unwrap()).unwrap();
        sync(&mut mac, &mut phone);
    }
    let replay = mac.import_1password_1pux_bytes(&archive, OnePuxImportMode::PreserveVaults).unwrap();
    assert_eq!((replay.imported, replay.items_updated), (0, 0));
    assert_eq!(mac.get_item(id).unwrap().passkeys.len(), 2);
}

#[test]
fn transfer_respects_vaults_archives_and_conflicting_accounts() {
    let (_dir, mut store) = fresh("matches.db");
    let personal = store.ensure_personal_vault().unwrap();
    let team = store.create_vault("Team", VaultKind::Shared).unwrap();
    let draft = login("Source", "https://registry.example", "original");
    let other = store.put_item(personal, draft.clone()).unwrap();
    let target = store.put_item(team, draft.clone()).unwrap();
    store.archive_item(target.id, true).unwrap();
    let payload = r#"{"accounts":[{
      "collections":[{"title":"Team","items":[{"item":"a"}]}],
      "items":[{"id":"a","title":"Renamed","credentials":[{"type":"passkey","rpId":"registry.example",
      "userName":"Source@example","credentialId":"AAA","userHandle":"Ym9i","key":"a2V5"}]}]}]}"#;
    assert!(store.import_apple_exchange(payload, None).is_err());
    assert!(store.get_item(target.id).unwrap().passkeys.is_empty());
    let report = store.import_cxf_json(payload, None).unwrap();
    assert_eq!((report.items_created, report.items_updated), (0, 1));
    assert!(store.get_item(other.id).unwrap().passkeys.is_empty());
    assert!(store.get_item(target.id).unwrap().archived);
    assert_eq!(store.get_item(target.id).unwrap().passkeys.len(), 1);
    let unscoped = payload.replace("\"item\":\"a\"", "\"item\":\"b\"").replace("AAA", "BBB");
    assert!(store.import_cxf_json(&unscoped, None).is_err());
    let missing_vault = payload.replace("\"item\":\"a\"", "\"item\":\"b\"");
    assert!(matches!(store.import_cxf_json(&missing_vault, None), Err(Error::AmbiguousImport)));
    let conflict = payload.replace("a2V5", "YQ");
    assert!(store.import_cxf_json(&conflict, Some(team)).is_err());
    let incomplete = payload.replace("a2V5", "");
    assert!(store.import_cxf_json(&incomplete, Some(team)).is_err());
    assert!(store.list_items(team).unwrap().is_empty());
    assert_eq!(store.list_archived_items().unwrap().len(), 1);
    assert_eq!(store.list_items(personal).unwrap().len(), 1);
}

#[test]
fn item_history_survives_activity_eviction_and_backup_without_exposing_values() {
    use crate::{AppKind, ItemAction, ItemOrigin};
    let (dir, mut store) = fresh("timeline.db");
    store.set_app(AppKind::Desktop);
    let vault = store.ensure_personal_vault().unwrap();
    let item = store.with_origin(ItemOrigin::Agent, |store| {
        store.put_item(vault, login("PrivateTitle", "https://sample.example", "old-value"))
    }).unwrap();
    store.record_activity("created", "test", "", Some(item.id), Some(vault)).unwrap();
    let mut next = login("PrivateTitle", "https://sample.example", "new-value");
    next.id = Some(item.id);
    store.put_item(vault, next).unwrap();
    store.with_origin(ItemOrigin::Browser, |s| s.archive_item(item.id, true)).unwrap();
    for _ in 0..501 {
        store.record_activity("unrelated", "test", "", None, None).unwrap();
    }
    assert!(store.list_activity(500).unwrap().iter().all(|e| e.item_id.is_none()));
    let backup = store.export_backup("backup-phrase").unwrap();
    let path = dir.path().join("restored.db");
    Store::restore_backup(&path, "backup-phrase", &backup).unwrap();
    let mut copy = Store::open(&path, "correct-horse").unwrap();
    let history = copy.item_history(item.id).unwrap();
    assert_eq!(history.len(), 3);
    assert_eq!((history[2].action, history[2].origin), (ItemAction::Created, ItemOrigin::Agent));
    assert_eq!(history[2].timestamp_ms, item.updated.ts);
    assert_eq!((history[1].action, history[1].origin), (ItemAction::PasswordChanged, ItemOrigin::Desktop));
    assert_eq!((history[0].action, history[0].origin), (ItemAction::Archived, ItemOrigin::Browser));
    assert!(history.iter().all(|e| e.own_account));
    let json = serde_json::to_string(&history).unwrap();
    for value in ["old-value", "new-value", "PrivateTitle", "sample.example"] {
        assert!(!json.contains(value));
    }
    copy.delete_item(item.id).unwrap();
    assert_eq!(copy.item_history(item.id).unwrap()[0].action, ItemAction::Deleted);
    copy.purge_item(item.id).unwrap();
    assert!(copy.item_history(item.id).is_err());
    store.lock();
    assert!(store.item_history(item.id).is_err());
}

#[test]
fn item_history_follows_the_signer_across_sync() {
    let (_a, mut alice) = fresh("sender.db");
    let (_b, mut bob) = fresh("recipient.db");
    let vault = alice.create_vault("Shared", VaultKind::Shared).unwrap();
    let identity = bob.identity().unwrap();
    alice.invite(vault, &identity, Role::ReadOnly).unwrap();
    bob.accept_share_bundle(&alice.share_bundle(vault, &identity.ed25519).unwrap()).unwrap();
    let item = alice.with_origin(crate::ItemOrigin::Mobile, |s| {
        s.put_item(vault, login("Example", "https://example.com", "sample"))
    }).unwrap();
    sync(&mut alice, &mut bob);
    let events = bob.item_history(item.id).unwrap();
    assert_eq!(events[0].origin, crate::ItemOrigin::Mobile);
    assert!(!events[0].own_account);
    alice.revoke(vault, &identity.ed25519).unwrap();
    sync(&mut alice, &mut bob);
    assert!(bob.item_history(item.id).is_err());
}

#[test]
fn six_calendar_months_retain_more_than_five_hundred_events_and_expire_on_read() {
    let (_dir, mut store) = fresh("activity.db");
    // 31 August 2024 minus six months clamps to 29 February, preserving milliseconds.
    let now = 1_725_062_400_123;
    let cutoff = 1_709_164_800_123;
    store.set_time_ms(cutoff - 1);
    store.record_activity("unlock", "old", "", None, None).unwrap();
    store.set_time_ms(cutoff);
    store.record_activity("unlock", "boundary", "", None, None).unwrap();
    store.set_time_ms(now);
    let at_boundary = store.list_activity(100).unwrap();
    assert!(at_boundary.iter().any(|e| e.title == "boundary"));
    assert!(!at_boundary.iter().any(|e| e.title == "old"));
    for _ in 0..505 {
        store.record_activity("unlock", "recent", "", None, None).unwrap();
    }
    assert!(store.list_activity(1000).unwrap().iter().any(|e| e.title == "boundary"));
    store.set_time_ms(now+1);
    assert!(!store.list_activity(1000).unwrap().iter().any(|e| e.title == "boundary"));
}

#[test]
fn usage_ignores_agent_edits_and_is_scoped_to_the_item_and_vault() {
    let (_dir, mut store) = fresh("activity.db");
    let vault = store.ensure_personal_vault().unwrap();
    let item = store.put_item(vault, login("Example", "https://example.com", "sample")).unwrap();
    for detail in ["created by an agent","item read by an agent","two-factor code read by an agent while locked"] {
        store.record_activity("agent", "Item", detail, Some(item.id), Some(vault)).unwrap();
    }
    store.record_activity("agent", "Other", "item read by an agent", Some(item.id), Some(uuid::Uuid::new_v4())).unwrap();
    let events = store.item_activity(item.id).unwrap();
    assert_eq!(events.len(),3);
    assert_eq!(events.iter().filter(|e|e.is_usage()).count(),2);
    store.clear_activity().unwrap();
    assert!(store.list_activity(1).unwrap().is_empty());
}

#[test]
fn encrypted_activity_footprint_with_synthetic_events() {
    let (dir, store) = fresh("usage.db");
    let db = rusqlite::Connection::open(dir.path().join("usage.db")).unwrap();
    let size = || db.query_row("SELECT page_count * page_size FROM pragma_page_count, pragma_page_size", [], |row| row.get::<_,i64>(0)).unwrap();
    let vault = uuid::Uuid::new_v4();
    let before = size();
    for index in 0..1000 {
        let (kind, detail) = match index % 4 {
            0 => ("agent", "two-factor code read by an agent"),
            1 => ("browser_fill", ""),
            2 => ("field_view", ""),
            _ => ("field_copy", ""),
        };
        store.record_activity(kind, "Example application", detail, Some(uuid::Uuid::new_v4()), Some(vault)).unwrap();
    }
    let bytes = size() - before;
    eprintln!("synthetic log growth (1000 events): {bytes} bytes");
    assert_eq!(store.list_activity(1000).unwrap().len(), 1000);
}

#[test]
fn short_activity_retention_purges_on_change_and_on_the_next_read() {
    let (_dir, mut store) = fresh("expiry.db");
    let now = 1_800_000_000_000;
    store.set_time_ms(now);
    for days in [7, 8, 14, 15] {
        store.record_activity_at(now - days * 86_400_000, "unlock", "Example", "", None, None).unwrap();
    }
    assert!(store.set_activity_retention(1).is_err());
    store.set_activity_retention(14).unwrap();
    assert_eq!(store.list_activity(20).unwrap().len(),3);
    store.set_activity_retention(7).unwrap();
    assert_eq!(store.list_activity(20).unwrap().len(),1);
    store.set_time_ms(now+1);
    assert!(store.list_activity(20).unwrap().is_empty());
}

#[test]
fn moving_an_edit_is_atomic_and_preserves_attachments() {
    let (dir, mut store) = fresh("move.db");
    let origin = store.ensure_personal_vault().unwrap();
    let destination = store.create_vault("Other", VaultKind::Shared).unwrap();
    let item = store.put_item(origin, login("Original", "https://example.test", "demo")).unwrap();
    let attachment = crate::Attachment::from_bytes("example.txt", None, b"example").unwrap();
    let original = store.add_attachment(item.id, attachment).unwrap();
    let mut edit = login("Revised", "https://example.test", "updated");
    edit.id = Some(item.id);
    let db = rusqlite::Connection::open(dir.path().join("move.db")).unwrap();
    db.execute_batch("CREATE TRIGGER reject_purge BEFORE INSERT ON ops_log
        WHEN NEW.deleted = 1 BEGIN SELECT RAISE(ABORT, 'test interrupted move'); END;").unwrap();
    let before = store.watermarks().unwrap();
    assert!(store.move_edited_item(destination, edit.clone()).is_err());
    assert_eq!(store.watermarks().unwrap(), before);
    assert_eq!(store.list_all_items().unwrap().len(), 1);
    assert_eq!(store.get_item(item.id).unwrap().title, "Original");
    db.execute_batch("DROP TRIGGER reject_purge").unwrap();
    let moved = store.move_edited_item(destination, edit).unwrap();
    assert_eq!(moved.vault_id, destination);
    assert_eq!(moved.title, "Revised");
    assert!(moved.password.as_str() == "updated");
    assert!(moved.attachments == original.attachments);
    assert!(store.get_item(item.id).is_err());
    assert_eq!(store.list_all_items().unwrap().len(), 1);
}

#[test]
fn moving_an_edit_rejects_a_read_only_destination() {
    let (_owner_dir, mut owner) = fresh("owner.db");
    let (_member_dir, mut member) = fresh("member.db");
    let origin = member.ensure_personal_vault().unwrap();
    let destination = owner.create_vault("Read only", VaultKind::Shared).unwrap();
    owner.invite(destination, &member.identity().unwrap(), Role::ReadOnly).unwrap();
    sync(&mut owner, &mut member);
    let mut edit = login("Original", "https://example.test", "demo");
    let item = member.put_item(origin, edit.clone()).unwrap();
    edit.id = Some(item.id);
    edit.title = "Revised".into();
    assert!(matches!(member.move_edited_item(destination, edit), Err(Error::AccessDenied)));
    assert_eq!(member.get_item(item.id).unwrap().title, "Original");
}

#[test]
fn autofill_cannot_duplicate_a_secret_into_a_writable_vault() {
    let (_owner_dir, mut owner) = fresh("owner.db");
    let (_member_dir, mut member) = fresh("member.db");
    let personal = member.ensure_personal_vault().unwrap();
    let shared = owner.create_vault("Shared", VaultKind::Shared).unwrap();
    owner.invite(shared, &member.identity().unwrap(), Role::Autofill).unwrap();
    let item = owner.put_item(shared, login("Sample", "https://example.test", "demo")).unwrap();
    sync(&mut owner, &mut member);
    assert_eq!(member.vault_role(shared).unwrap(), Role::Autofill);
    assert!(matches!(member.duplicate_item(item.id, Some(personal)), Err(Error::AccessDenied)));
    assert!(member.list_items(personal).unwrap().is_empty());
}
