use crate::{
    Error, ItemDraft, ItemKind, KdfParams, PasswordOptions, Role, Store, VaultKind,
    generate_password, totp_now,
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
