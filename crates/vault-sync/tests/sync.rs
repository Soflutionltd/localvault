use std::path::Path;

use vault_core::{Item, ItemDraft, ItemKind, KdfParams, Role, Store, VaultKind};
use vault_sync::{Node, NodeOptions};
use zeroize::Zeroizing;

const PASSWORD: &str = "correct-horse";
const TOTP: &str =
    "otpauth://totp/Bank:bob@example?secret=JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP&issuer=Bank";

#[tokio::test]
async fn blank_computer_receives_phone_authorization_then_syncs_both_ways() {
    let phone_dir = tempfile::tempdir().unwrap();
    let mac_dir = tempfile::tempdir().unwrap();
    let phone = bind_node(phone_dir.path(), "phone.db", "Phone").await;
    let mac = bind_node(mac_dir.path(), "mac.db", "Mac").await;
    let personal = {
        let mut store = phone.store().lock().unwrap();
        let id = store.ensure_personal_vault().unwrap();
        store.put_item(id, login("Phone", "https://one.example", "fixture")).unwrap();
        id
    };
    let listener = vault_sync::LinkListener::bind("Mac".into()).await.unwrap();
    let (qr, display) = listener.display().unwrap();
    let request = vault_sync::LinkRequest::parse(&qr).unwrap();
    assert_eq!(request.code(), display);
    assert!(vault_sync::parse_pairing_payload(&qr).is_err());
    let mut invalid: serde_json::Value = serde_json::from_str(&qr).unwrap();
    invalid["expires"] = 0.into();
    assert!(vault_sync::LinkRequest::parse(&invalid.to_string()).is_err());
    let token = phone.pairing_payload().unwrap();
    assert!(vault_sync::LinkRequest::parse(&token).is_err());
    assert!(request.reply(&mac, &token).await.is_err());
    assert!(phone.trusted_peers().unwrap().is_empty());
    let (received, sent) = tokio::join!(listener.receive(), request.reply(&phone, &token));
    sent.unwrap();
    let received = received.unwrap();
    assert!(mac.trusted_peers().unwrap().is_empty());
    mac.connect_with_pairing(&received).await.unwrap();
    assert_eq!(titles(&mac, personal), vec!["Phone".to_owned()]);
    mac.store().lock().unwrap().put_item(personal, login("Mac", "https://two.example", "fixture")).unwrap();
    mac.sync_with(phone.endpoint_addr()).await.unwrap();
    assert!(titles(&phone, personal).contains(&"Mac".to_string()));
    assert_eq!(titles(&phone, personal).len(), 2);
    mac.shutdown().await;
    phone.shutdown().await;
}

#[tokio::test]
async fn apple_import_creates_vaults_on_the_phone_and_syncs_them_to_the_paired_mac() {
    let phone_dir = tempfile::tempdir().unwrap();
    let mac_dir = tempfile::tempdir().unwrap();
    let tablet_dir = tempfile::tempdir().unwrap();
    let tablet = bind_node(tablet_dir.path(), "tablet.db", "Tablet").await;
    let guest_dir = tempfile::tempdir().unwrap();
    let phone = bind_node(phone_dir.path(), "phone.db", "Phone").await;
    let mac = bind_node(mac_dir.path(), "mac.db", "Mac").await;
    let guest = bind_node(guest_dir.path(), "guest.db", "Guest").await;
    let guest_id = guest.store().lock().unwrap().identity().unwrap();
    let (personal, office) = {
        let mut store = mac.store().lock().unwrap();
        let personal = store.ensure_personal_vault().unwrap();
        let office = store.create_vault("Office", VaultKind::Shared).unwrap();
        store.grant_full_access(&guest_id, "guest@example.org").unwrap();
        (personal, office)
    };
    phone.connect_with_pairing(&mac.pairing_payload().unwrap()).await.unwrap();
    tablet.connect_with_pairing(&mac.pairing_payload().unwrap()).await.unwrap();
    let payload = serde_json::json!({"accounts":[{
        "collections":[
            {"title":"Studio","items":[{"item":"sample"}]},
            {"title":"Travel","items":[{"item":"trip"}]}
        ],
        "items":[
            {"id":"sample","title":"Sample","scope":{"urls":["https://sample.example"]},
                "credentials":[{"type":"basic-auth","userName":{"value":"user@example.org"},"password":{"value":"fixture"}}]},
            {"id":"trip","title":"Trip","scope":{"urls":["https://trip.example"]},
                "credentials":[{"type":"basic-auth","userName":{"value":"user@example.org"},"password":{"value":"fixture"}}]}
        ]
    }]}).to_string();
    let studio = {
        let mut store = phone.store().lock().unwrap();
        let report = store.import_apple_exchange(&payload, None).unwrap();
        assert_eq!((report.items_created, report.items_deferred), (2, 0));
        store.list_vaults().unwrap().into_iter().find(|v| v.name == "Studio").unwrap().id
    };
    phone.notify_local_change();
    phone.sync_with(mac.endpoint_addr()).await.unwrap();
    assert_eq!(titles(&mac, studio), vec!["Sample"]);
    assert!(titles(&mac, personal).is_empty());
    {
        let mut store = mac.store().lock().unwrap();
        let vaults = store.list_vaults().unwrap();
        assert_eq!(vaults.len(), 4);
        let travel = vaults.iter().find(|v| v.name == "Travel").unwrap();
        assert_eq!(store.list_items(travel.id).unwrap().len(), 1);
        assert_eq!(store.vaults_for_member(&guest_id.x25519).unwrap(), vec![office]);
        let mut draft = draft_of(&store.list_items(studio).unwrap()[0]);
        draft.notes = Zeroizing::new("Updated on desktop".into());
        store.put_item(studio, draft).unwrap();
    }
    tablet.sync_with(mac.endpoint_addr()).await.unwrap();
    assert_eq!(titles(&tablet, studio), vec!["Sample"]);
    assert_eq!(tablet.store().lock().unwrap().list_vaults().unwrap().len(), 4);
    mac.sync_with(phone.endpoint_addr()).await.unwrap();
    {
        let mut store = phone.store().lock().unwrap();
        assert_eq!(store.list_items(studio).unwrap()[0].notes.as_str(), "Updated on desktop");
        let repeat = store.import_apple_exchange(&payload, None).unwrap();
        assert_eq!((repeat.items_created, repeat.items_updated, repeat.items_deferred), (0, 0, 0));
        assert_eq!(store.list_vaults().unwrap().len(), 4);
    }
    phone.sync_with(mac.endpoint_addr()).await.unwrap();
    assert_eq!(mac.store().lock().unwrap().vaults_for_member(&guest_id.x25519).unwrap(), vec![office]);
    let tablet_id = tablet.store().lock().unwrap().identity().unwrap();
    mac.store().lock().unwrap().revoke(studio, &tablet_id.ed25519).unwrap();
    phone.sync_with(mac.endpoint_addr()).await.unwrap();
    tablet.sync_with(mac.endpoint_addr()).await.unwrap();
    assert!(!tablet.store().lock().unwrap().list_vaults().unwrap().iter().any(|v| v.id == studio));
    tablet.shutdown().await;
    phone.shutdown().await;
    mac.shutdown().await;
    guest.shutdown().await;
}

#[tokio::test]
async fn two_nodes_pair_sync_and_converge() {
    let alice_dir = tempfile::tempdir().unwrap();
    let bob_dir = tempfile::tempdir().unwrap();
    let alice = bind_node(alice_dir.path(), "alice.db", "Alice").await;
    let bob = bind_node(bob_dir.path(), "bob.db", "Bob").await;

    let qr = alice.pairing_payload().unwrap();
    bob.accept_pairing(&qr).unwrap();

    let bob_id = {
        let guard = bob.store().lock().unwrap();
        guard.identity().unwrap()
    };
    let vault_id = {
        let mut guard = alice.store().lock().unwrap();
        let vault_id = guard.create_vault("Famille", VaultKind::Shared).unwrap();
        guard.invite(vault_id, &bob_id, Role::Editor).unwrap();
        let mut mail = login("Mail", "https://mail.example", "mail-secret");
        mail.urls = vec!["https://mail.example/login".into()];
        guard.put_item(vault_id, mail).unwrap();
        let mut bank = login("Bank", "https://bank.example", "bank-secret");
        bank.totp_uri = Some(Zeroizing::new(TOTP.into()));
        guard.put_item(vault_id, bank).unwrap();
        vault_id
    };

    alice.sync_with(bob.endpoint_addr()).await.unwrap();
    assert_eq!(
        titles(&bob, vault_id),
        vec!["Bank".to_string(), "Mail".to_string()]
    );
    assert!(
        items(&bob, vault_id)
            .iter()
            .any(|item| item.totp_uri.is_some())
    );
    assert_eq!(alice.trusted_peers().unwrap().len(), 1);

    let mail = items(&alice, vault_id)
        .into_iter()
        .find(|item| item.title == "Mail")
        .unwrap();
    let mut mail_draft = draft_of(&mail);
    mail_draft.title = "Mail Alice".into();
    {
        let mut guard = alice.store().lock().unwrap();
        guard.set_time_ms(9_000_000_000_000);
        guard.put_item(vault_id, mail_draft).unwrap();
    }
    let current = items(&bob, vault_id);
    let mail = current.iter().find(|item| item.title == "Mail").unwrap();
    let mut mail_draft = draft_of(mail);
    mail_draft.title = "Mail Bob".into();
    let bank = current.iter().find(|item| item.title == "Bank").unwrap();
    let mut bank_draft = draft_of(bank);
    bank_draft.title = "Bank Bob".into();
    {
        let mut guard = bob.store().lock().unwrap();
        guard.set_time_ms(9_000_000_000_100);
        guard.put_item(vault_id, mail_draft).unwrap();
        guard.set_time_ms(9_000_000_000_200);
        guard.put_item(vault_id, bank_draft).unwrap();
    }

    alice.sync_with(bob.endpoint_addr()).await.unwrap();
    let alice_titles = titles(&alice, vault_id);
    let bob_titles = titles(&bob, vault_id);
    assert_eq!(alice_titles, bob_titles);
    assert_eq!(
        alice_titles,
        vec!["Bank Bob".to_string(), "Mail Bob".to_string()]
    );

    alice.shutdown().await;
    bob.shutdown().await;
}

#[tokio::test]
async fn file_invite_trusts_without_pairing_token() {
    let alice_dir = tempfile::tempdir().unwrap();
    let bob_dir = tempfile::tempdir().unwrap();
    let alice = bind_node(alice_dir.path(), "alice.db", "Alice").await;
    let bob = bind_node(bob_dir.path(), "bob.db", "Bob").await;
    let card = bob.identity_card().unwrap();
    let vault_id = {
        let mut guard = alice.store().lock().unwrap();
        guard.create_vault("Cliente", VaultKind::Shared).unwrap()
    };
    let invite = alice
        .share_invite(vault_id, &card, "cliente@example.com", Role::ReadOnly)
        .unwrap();
    let mut tampered: serde_json::Value = serde_json::from_str(&invite).unwrap();
    tampered["owner_endpoint_id"] = serde_json::json!("autre-appareil");
    let altered = bob.accept_share(&tampered.to_string()).unwrap_err();
    assert!(altered.to_string().contains("altérée"), "{altered}");
    let rejected = alice
        .share_invite(vault_id, &card, "pas un email", Role::ReadOnly)
        .unwrap_err();
    assert!(rejected.to_string().contains("email"), "{rejected}");
    bob.accept_share(&invite).unwrap();
    {
        let mut guard = alice.store().lock().unwrap();
        guard
            .put_item(
                vault_id,
                login("Portail", "https://portail.example", "secret"),
            )
            .unwrap();
    }
    alice.sync_with(bob.endpoint_addr()).await.unwrap();
    assert_eq!(titles(&bob, vault_id), vec!["Portail".to_string()]);
    let ed25519 = bob.store().lock().unwrap().identity().unwrap().ed25519;
    alice
        .store()
        .lock()
        .unwrap()
        .revoke(vault_id, &ed25519)
        .unwrap();
    bob.sync_with(alice.endpoint_addr()).await.unwrap();
    assert!(
        bob.store()
            .lock()
            .unwrap()
            .list_vaults()
            .unwrap()
            .is_empty()
    );
    alice.shutdown().await;
    bob.shutdown().await;
}

#[tokio::test]
async fn unknown_endpoint_is_refused() {
    let alice_dir = tempfile::tempdir().unwrap();
    let carol_dir = tempfile::tempdir().unwrap();
    let alice = bind_node(alice_dir.path(), "alice.db", "Alice").await;
    let carol = bind_node(carol_dir.path(), "carol.db", "Carol").await;
    let err = carol.sync_with(alice.endpoint_addr()).await.unwrap_err();
    let message = err.to_string();
    assert!(
        message.contains("inconnu") || message.contains("jeton") || message.contains("réseau"),
        "{message}"
    );
    alice.shutdown().await;
    carol.shutdown().await;
}

#[tokio::test]
async fn regular_sync_recovers_a_legacy_phone_once_then_unlocks_offline() {
    let mac_dir = tempfile::tempdir().unwrap();
    let phone_dir = tempfile::tempdir().unwrap();
    let mac = bind_node(mac_dir.path(), "mac.db", "Mac").await;
    let phone = bind_node(phone_dir.path(), "phone.db", "Phone").await;
    let path = phone_dir.path().join("phone.db");
    mac.store().lock().unwrap().ensure_personal_vault().unwrap();
    phone.connect_with_pairing(&mac.pairing_payload().unwrap()).await.unwrap();
    let fixture = rusqlite::Connection::open(&path).unwrap();
    fixture.execute("DELETE FROM own_device", []).unwrap();
    drop(fixture);
    phone.store().lock().unwrap().set_device_id("phone").unwrap();
    let secret = vault_core::generate_totp_secret().unwrap();
    let code = vault_core::totp_now(&secret).unwrap().code.to_string();
    mac.store().lock().unwrap().enable_account_totp(PASSWORD, &secret, &code).unwrap();
    phone.sync_with(mac.endpoint_addr()).await.unwrap();
    mac.shutdown().await;
    let (source, sealed) = phone.linked_guard().await.unwrap();
    {
        let mut store = phone.store().lock().unwrap();
        assert!(store.has_account_totp().unwrap().is_none());
        assert!(!store.recover_legacy_guard(&source, &sealed, "invalid").unwrap());
        assert!(!store.can_start_account_totp().unwrap());
        assert!(store.recover_legacy_guard(&source, &sealed, &code).unwrap());
    }
    assert!(phone.linked_guard().await.is_err());
    phone.shutdown().await;
    drop(phone);
    let reopened = Store::open_for_device(&path, PASSWORD, "phone", None).unwrap().unwrap();
    assert!(reopened.has_account_totp().unwrap().is_some());
    assert!(!reopened.needs_totp_on_this_device().unwrap());
    assert!(Store::open_for_device(&path, PASSWORD, "new-phone", None).unwrap().is_none());
}

#[tokio::test]
async fn legacy_guard_requires_known_mac_signed_personal_membership_and_live_code() {
    let mac_dir = tempfile::tempdir().unwrap();
    let phone_dir = tempfile::tempdir().unwrap();
    let mac = bind_node(mac_dir.path(), "mac.db", "Mac").await;
    let phone = bind_node(phone_dir.path(), "phone.db", "Phone").await;
    let secret = vault_core::generate_totp_secret().unwrap();
    let code = vault_core::totp_now(&secret).unwrap().code.to_string();
    {
        let mut store = mac.store().lock().unwrap();
        store.ensure_personal_vault().unwrap();
        store.create_vault("Shared", VaultKind::Shared).unwrap();
    }
    let initial = mac.pairing_payload().unwrap();
    assert!(phone.legacy_guard(&initial).await.is_err());
    assert!(phone.linked_guard().await.is_err());
    assert!(phone.store().lock().unwrap().can_start_account_totp().unwrap());
    phone.connect_with_pairing(&initial).await.unwrap();
    assert!(!phone.store().lock().unwrap().can_start_account_totp().unwrap());
    // Model an old client that kept its peers and signed vault memberships
    // but predates the own_device table. Only edit the isolated fixture.
    let db = rusqlite::Connection::open(phone_dir.path().join("phone.db")).unwrap();
    db.execute("DELETE FROM own_device", []).unwrap();
    assert!(!phone.store().lock().unwrap().can_start_account_totp().unwrap());
    mac.store().lock().unwrap().enable_account_totp(PASSWORD, &secret, &code).unwrap();
    phone.sync_now().await.unwrap();
    let qr = mac.pairing_payload().unwrap();
    let mut tampered: serde_json::Value = serde_json::from_str(&qr).unwrap();
    tampered["ed25519"] = tampered["x25519"].clone();
    assert!(phone.legacy_guard(&tampered.to_string()).await.is_err());
    phone.store().lock().unwrap().set_device_id("test-device").unwrap();
    let (scanned, manual) = phone.legacy_guard(&qr).await.unwrap();
    let (source, sealed) = phone.linked_guard().await.unwrap();
    assert_eq!(source.ed25519, scanned.ed25519);
    assert_eq!(sealed.recipient_x25519, manual.recipient_x25519);
    {
        let mut store = phone.store().lock().unwrap();
        assert_eq!(store.other_own_device_count().unwrap(), 0);
        assert!(store.has_account_totp().unwrap().is_none());
        let mut altered = sealed.clone();
        altered.signature[0] ^= 1;
        assert!(store.validate_legacy_guard(&source, &altered).is_err());
        assert!(store.recover_legacy_guard(&source, &altered, &code).is_err());
        assert!(!store.recover_legacy_guard(&source, &sealed, "invalid").unwrap());
        assert_eq!(store.other_own_device_count().unwrap(), 0);
        assert!(store.has_account_totp().unwrap().is_none());
        assert!(store.recover_legacy_guard(&source, &sealed, &code).unwrap());
        assert!(!store.needs_totp_on_this_device().unwrap());
        assert!(!store.verify_account_totp(&code).unwrap());
        assert_eq!(store.other_own_device_count().unwrap(), 1);
        assert_eq!(store.list_vaults().unwrap().len(), 2);
        assert!(store.recover_legacy_guard(&source, &sealed, &code).is_err());
    }
    assert!(phone.linked_guard().await.is_err());
    mac.shutdown().await;
    phone.shutdown().await;
}

#[tokio::test]
async fn new_device_links_via_pairing_qr_and_receives_all_vaults() {
    let mac_dir = tempfile::tempdir().unwrap();
    let iphone_dir = tempfile::tempdir().unwrap();
    let mac = bind_node(mac_dir.path(), "mac.db", "MacBook Pro").await;
    let iphone = bind_node(iphone_dir.path(), "iphone.db", "iPhone").await;

    let (personal_id, work_id) = {
        let mut guard = mac.store().lock().unwrap();
        let personal = guard.ensure_personal_vault().unwrap();
        let work = guard.create_vault("Travail", VaultKind::Shared).unwrap();
        guard
            .put_item(personal, login("Banque", "https://banque.test", "secret-1"))
            .unwrap();
        guard
            .put_item(work, login("GitHub", "https://github.com", "secret-2"))
            .unwrap();
        (personal, work)
    };

    // Mac displays its pairing QR code; blank iPhone scans it and connects directly.
    let qr = mac.pairing_payload().unwrap();
    let parsed = vault_sync::parse_pairing_payload(&qr).unwrap();
    assert_eq!(parsed.device_name, "MacBook Pro");
    assert!(!parsed.addrs.is_empty());

    let report = iphone.connect_with_pairing(&qr).await.unwrap();
    assert!(report.applied_ops >= 2);

    let iphone_vaults = iphone.store().lock().unwrap().list_vaults().unwrap();
    assert_eq!(iphone_vaults.len(), 2);
    assert_eq!(titles(&iphone, personal_id), vec!["Banque".to_string()]);
    assert_eq!(titles(&iphone, work_id), vec!["GitHub".to_string()]);

    // iPhone is enrolled as Owner and can write changes back to Mac.
    {
        let mut guard = iphone.store().lock().unwrap();
        guard
            .put_item(personal_id, login("Mail", "https://mail.test", "secret-3"))
            .unwrap();
    }
    iphone.sync_now().await.unwrap();
    assert_eq!(
        titles(&mac, personal_id),
        vec!["Banque".to_string(), "Mail".to_string()]
    );

    mac.shutdown().await;
    iphone.shutdown().await;
}

#[tokio::test]
async fn folder_sync_works_when_devices_are_never_online_together() {
    let mac_dir = tempfile::tempdir().unwrap();
    let iphone_dir = tempfile::tempdir().unwrap();
    let cloud_dir = tempfile::tempdir().unwrap();

    // Prepare iPhone identity up front (as after initial QR enrollment), then shut iPhone down.
    let iphone_identity = {
        let store = Store::create(
            &iphone_dir.path().join("iphone.db"),
            PASSWORD,
            &KdfParams::testing(),
        )
        .unwrap();
        store.identity().unwrap()
    };

    // 1. Mac is online alone: creates vault + password, pushes encrypted delta to cloud folder,
    //    then shuts down completely.
    let vault_id = {
        let mut store = Store::create(
            &mac_dir.path().join("mac.db"),
            PASSWORD,
            &KdfParams::testing(),
        )
        .unwrap();
        let personal = store.ensure_personal_vault().unwrap();
        store.enroll_own_device(&iphone_identity).unwrap();
        store
            .put_item(personal, login("Banque", "https://bank.test", "secret-1"))
            .unwrap();

        let mut opts = NodeOptions::new("MacBook", mac_dir.path().join("peers.db"));
        opts.auto_sync = false;
        opts.sync_folder = Some(cloud_dir.path().to_path_buf());
        let mac = Node::bind(store, opts).await.unwrap();
        mac.sync_now().await.unwrap();
        mac.shutdown().await;
        personal
    };

    let files = std::fs::read_dir(cloud_dir.path().join("deltas")).unwrap();
    let mut found = false;
    for file in files {
        let bytes = std::fs::read(file.unwrap().path()).unwrap();
        assert!(bytes.starts_with(b"LVD2"));
        assert!(!bytes.windows(6).any(|s| s == b"vaults" || s == b"Banque"));
        found = true;
    }
    assert!(found);

    // 2. Mac is OFF. iPhone wakes up later, pulls from cloud folder, sees "Banque",
    //    adds "Mail", pushes delta, then shuts down completely.
    {
        let store = Store::open(&iphone_dir.path().join("iphone.db"), PASSWORD).unwrap();
        let mut opts = NodeOptions::new("iPhone", iphone_dir.path().join("peers.db"));
        opts.auto_sync = false;
        opts.sync_folder = Some(cloud_dir.path().to_path_buf());
        let iphone = Node::bind(store, opts).await.unwrap();
        let reports = iphone.sync_now().await.unwrap();
        assert!(reports.iter().any(|r| r.applied_ops >= 1));
        assert_eq!(titles(&iphone, vault_id), vec!["Banque".to_string()]);

        {
            let mut guard = iphone.store().lock().unwrap();
            guard
                .put_item(vault_id, login("Mail", "https://mail.test", "secret-2"))
                .unwrap();
        }
        iphone.sync_now().await.unwrap();
        iphone.shutdown().await;
    }

    // 3. iPhone is OFF. Mac reopens later, pulls from cloud folder, and immediately sees "Mail".
    {
        let store = Store::open(&mac_dir.path().join("mac.db"), PASSWORD).unwrap();
        let mut opts = NodeOptions::new("MacBook", mac_dir.path().join("peers.db"));
        opts.auto_sync = false;
        opts.sync_folder = Some(cloud_dir.path().to_path_buf());
        let mac = Node::bind(store, opts).await.unwrap();
        let reports = mac.sync_now().await.unwrap();
        assert!(reports.iter().any(|r| r.applied_ops >= 1));
        assert_eq!(
            titles(&mac, vault_id),
            vec!["Banque".to_string(), "Mail".to_string()]
        );
        mac.shutdown().await;
    }
}

#[tokio::test]
async fn folder_sync_converges_concurrent_offline_edits() {
    let a_dir = tempfile::tempdir().unwrap();
    let b_dir = tempfile::tempdir().unwrap();
    let cloud_dir = tempfile::tempdir().unwrap();

    let mut store_a = Store::create(&a_dir.path().join("a.db"), PASSWORD, &KdfParams::testing()).unwrap();
    let store_b = Store::create(&b_dir.path().join("b.db"), PASSWORD, &KdfParams::testing()).unwrap();
    let id_b = store_b.identity().unwrap();

    let personal = store_a.ensure_personal_vault().unwrap();
    store_a.enroll_own_device(&id_b).unwrap();

    let mut opts_a = NodeOptions::new("Mac", a_dir.path().join("peers.db"));
    opts_a.auto_sync = false;
    opts_a.sync_folder = Some(cloud_dir.path().to_path_buf());
    let node_a = Node::bind(store_a, opts_a).await.unwrap();
    node_a.sync_now().await.unwrap();

    let mut opts_b = NodeOptions::new("iPhone", b_dir.path().join("peers.db"));
    opts_b.auto_sync = false;
    opts_b.sync_folder = Some(cloud_dir.path().to_path_buf());
    let node_b = Node::bind(store_b, opts_b).await.unwrap();
    node_b.sync_now().await.unwrap();

    // Both edit offline without syncing in between.
    {
        node_a
            .store()
            .lock()
            .unwrap()
            .put_item(personal, login("GitHub", "https://github.com", "pw-a"))
            .unwrap();
        node_b
            .store()
            .lock()
            .unwrap()
            .put_item(personal, login("Stripe", "https://stripe.com", "pw-b"))
            .unwrap();
    }

    node_a.sync_now().await.unwrap();
    node_b.sync_now().await.unwrap();
    node_a.sync_now().await.unwrap();

    let expected = vec!["GitHub".to_string(), "Stripe".to_string()];
    assert_eq!(titles(&node_a, personal), expected);
    assert_eq!(titles(&node_b, personal), expected);

    node_a.shutdown().await;
    node_b.shutdown().await;
}

#[tokio::test]
async fn three_nodes_star_gossip_discovers_and_relays() {
    let hub_dir = tempfile::tempdir().unwrap();
    let bob_dir = tempfile::tempdir().unwrap();
    let carol_dir = tempfile::tempdir().unwrap();

    // Hub runs auto_sync so receiving ops from Bob immediately relays to Carol via poke.
    let hub = {
        let store =
            Store::create(&hub_dir.path().join("hub.db"), PASSWORD, &KdfParams::testing()).unwrap();
        let mut opts = NodeOptions::new("Hub", hub_dir.path().join("peers.db"));
        opts.auto_sync = true;
        Node::bind(store, opts).await.unwrap()
    };
    let bob = bind_node(bob_dir.path(), "bob.db", "Bob").await;
    let carol = bind_node(carol_dir.path(), "carol.db", "Carol").await;

    let vault_id = {
        let mut guard = hub.store().lock().unwrap();
        let personal = guard.ensure_personal_vault().unwrap();
        guard
            .put_item(personal, login("Initial", "https://init.test", "pw-0"))
            .unwrap();
        personal
    };

    // Bob and Carol both pair ONLY with Hub (never directly with each other).
    let qr_bob = hub.pairing_payload().unwrap();
    bob.connect_with_pairing(&qr_bob).await.unwrap();

    let qr_carol = hub.pairing_payload().unwrap();
    carol.connect_with_pairing(&qr_carol).await.unwrap();

    // Carol should automatically discover Bob via cryptographically verified gossip from Hub!
    assert!(
        carol
            .trusted_peers()
            .unwrap()
            .contains(&bob.endpoint_id()),
        "Carol should discover Bob through verified gossip"
    );

    // Bob creates a new item and pushes ONLY to Hub.
    {
        let mut guard = bob.store().lock().unwrap();
        guard
            .put_item(vault_id, login("Relayed", "https://relayed.test", "pw-bob"))
            .unwrap();
    }
    bob.sync_with(hub.endpoint_addr()).await.unwrap();

    // Hub's apply_bundle pokes auto-sync, relaying "Relayed" to Carol without Carol pulling.
    let mut carol_rx = carol.subscribe_changes();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(6);
    loop {
        if titles(&carol, vault_id).contains(&"Relayed".to_string()) {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "Hub did not relay Bob's item to Carol in time; Carol titles: {:?}",
            titles(&carol, vault_id)
        );
        let _ = tokio::time::timeout(std::time::Duration::from_millis(250), carol_rx.changed())
            .await;
    }

    // Carol can also sync directly with Bob now (without going through Hub).
    {
        let mut guard = carol.store().lock().unwrap();
        guard
            .put_item(vault_id, login("Direct", "https://direct.test", "pw-carol"))
            .unwrap();
    }
    carol.sync_with(bob.endpoint_addr()).await.unwrap();
    assert!(titles(&bob, vault_id).contains(&"Direct".to_string()));

    hub.shutdown().await;
    bob.shutdown().await;
    carol.shutdown().await;
}

#[tokio::test]
async fn offline_peer_triggers_backoff_while_online_peer_syncs_in_parallel() {
    let hub_dir = tempfile::tempdir().unwrap();
    let online_dir = tempfile::tempdir().unwrap();
    let offline_dir = tempfile::tempdir().unwrap();

    let hub = bind_node(hub_dir.path(), "hub.db", "Hub").await;
    let online = bind_node(online_dir.path(), "online.db", "Online").await;
    let offline = bind_node(offline_dir.path(), "offline.db", "Offline").await;

    let vault_id = {
        let mut guard = hub.store().lock().unwrap();
        guard.ensure_personal_vault().unwrap()
    };

    let qr1 = hub.pairing_payload().unwrap();
    online.connect_with_pairing(&qr1).await.unwrap();
    let qr2 = hub.pairing_payload().unwrap();
    offline.connect_with_pairing(&qr2).await.unwrap();

    let online_id = online.endpoint_id();
    let offline_id = offline.endpoint_id();
    // Shut down the offline peer completely.
    offline.shutdown().await;

    {
        let mut guard = hub.store().lock().unwrap();
        guard
            .put_item(vault_id, login("Parallel", "https://par.test", "pw-par"))
            .unwrap();
    }

    hub.sync_now().await.unwrap();
    assert_eq!(titles(&online, vault_id), vec!["Parallel".to_string()]);
    assert!(
        !hub.peer_backoff_active(&online_id),
        "Online peer must not be in backoff"
    );
    assert!(
        hub.peer_backoff_active(&offline_id),
        "Offline peer must enter exponential backoff after failure"
    );

    hub.shutdown().await;
    online.shutdown().await;
}

#[tokio::test]
async fn large_vault_initial_pairing_sync_transfers_1200_items_quickly() {
    let mac_dir = tempfile::tempdir().unwrap();
    let iphone_dir = tempfile::tempdir().unwrap();
    let mac = bind_node(mac_dir.path(), "mac.db", "MacBook Pro").await;
    let iphone = bind_node(iphone_dir.path(), "iphone.db", "iPhone").await;

    let note_padding = "x".repeat(420);
    {
        let mut guard = mac.store().lock().unwrap();
        let mut vault_ids = vec![guard.ensure_personal_vault().unwrap()];
        for idx in 1..7 {
            vault_ids.push(
                guard
                    .create_vault(&format!("Coffre {idx}"), VaultKind::Shared)
                    .unwrap(),
            );
        }
        for i in 0..1200 {
            let vid = vault_ids[i % vault_ids.len()];
            let mut draft = login(
                &format!("Service {i}"),
                &format!("https://service-{i}.example.test"),
                &format!("secret-password-{i}"),
            );
            draft.notes = Zeroizing::new(note_padding.clone());
            guard.put_item(vid, draft).unwrap();
        }
    }

    let qr = mac.pairing_payload().unwrap();
    let started = std::time::Instant::now();
    let report = iphone.connect_with_pairing(&qr).await.unwrap();
    let elapsed = started.elapsed();

    assert_eq!(report.applied_ops, 1200);
    let iphone_vaults = iphone.store().lock().unwrap().list_vaults().unwrap();
    assert_eq!(iphone_vaults.len(), 7);
    let total_items = iphone.store().lock().unwrap().list_all_items().unwrap().len();
    assert_eq!(total_items, 1200);
    assert!(
        elapsed.as_secs() < 15,
        "Expected 1200-item initial pairing sync to finish well under 15s, took {elapsed:?}"
    );

    mac.shutdown().await;
    iphone.shutdown().await;
}

async fn bind_node(dir: &Path, file: &str, name: &str) -> Node {
    let store = Store::create(&dir.join(file), PASSWORD, &KdfParams::testing()).unwrap();
    let mut opts = NodeOptions::new(name, dir.join("peers.db"));
    opts.auto_sync = false;
    Node::bind(store, opts).await.unwrap()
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

fn items(node: &Node, vault_id: uuid::Uuid) -> Vec<Item> {
    node.store().lock().unwrap().list_items(vault_id).unwrap()
}

fn titles(node: &Node, vault_id: uuid::Uuid) -> Vec<String> {
    let mut titles: Vec<_> = items(node, vault_id)
        .into_iter()
        .map(|item| item.title)
        .collect();
    titles.sort();
    titles
}

fn draft_of(item: &Item) -> ItemDraft {
    ItemDraft {
        id: Some(item.id),
        kind: item.kind,
        title: item.title.clone(),
        urls: item.urls.clone(),
        username: item.username.clone(),
        password: item.password.clone(),
        totp_uri: item.totp_uri.clone(),
        notes: item.notes.clone(),
        custom_fields: item.custom_fields.clone(),
        tags: item.tags.clone(),
        favorite: item.favorite,
        attachments: item.attachments.clone(),
        passkeys: item.passkeys.clone(),
    }
}

#[tokio::test]
async fn auto_backup_folder_writes_and_rotates_five_lvbk_v2_snapshots() {
    let dir = tempfile::tempdir().unwrap();
    let sync_root = dir.path().join("cloud-drive");
    let store = Store::create(
        &dir.path().join("alice.db"),
        "alice-master-pass",
        &KdfParams::testing(),
    )
    .unwrap();
    let mut opts = NodeOptions::new("Mac Alice", dir.path().join("peers.db"));
    opts.auto_sync = false;
    opts.sync_folder = Some(sync_root.clone());
    opts.auto_backup = true;
    let node = Node::bind(store, opts).await.unwrap();

    let (vault_id, recovery_code) = {
        let mut s = node.store().lock().unwrap();
        let v = s.ensure_personal_vault().unwrap();
        s.put_item(v, login("MonApp", "https://app.example", "pass-1"))
            .unwrap();
        let code = s.create_recovery_code().unwrap();
        (v, code)
    };

    // Write 7 snapshots back-to-back; rotation must keep only the 5 latest
    for idx in 2..=8 {
        {
            let mut s = node.store().lock().unwrap();
            s.put_item(
                vault_id,
                login(&format!("Item {idx}"), "https://example.com", &format!("p-{idx}")),
            )
            .unwrap();
        }
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        node.backup_folder_now().unwrap().unwrap();
    }

    let backups = node.list_folder_backups();
    assert_eq!(backups.len(), 5);

    // Restore the latest snapshot onto a brand-new device path using recovery code
    let latest_bytes = std::fs::read(&backups[0].path).unwrap();
    let restored_db = dir.path().join("stolen-replacement.db");
    Store::restore_backup_with_recovery_code(
        &restored_db,
        &recovery_code,
        "new-master-password-99",
        &latest_bytes,
    )
    .unwrap();
    let reopened = Store::open(&restored_db, "new-master-password-99").unwrap();
    assert_eq!(reopened.list_all_items().unwrap().len(), 8);

    node.shutdown().await;
}

#[tokio::test]
async fn local_backup_without_folder_sync_can_restore_edits() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::create(&dir.path().join("vault.db"), "test-password", &KdfParams::testing()).unwrap();
    let vault = store.ensure_personal_vault().unwrap();
    let rescue = store.create_recovery_code().unwrap();
    let mut options = NodeOptions::new("Test Mac", dir.path().join("peers.db"));
    options.auto_sync = false;
    options.local_backup_dir = Some(dir.path().join("local"));
    let node = Node::bind(store, options).await.unwrap();
    assert!(node.sync_folder().is_none());
    node.store().lock().unwrap().put_item(vault, login("MonApp", "https://app.example", "synthetic")).unwrap();
    node.notify_local_change();
    tokio::time::timeout(std::time::Duration::from_secs(12), async {
        while node.list_folder_backups().is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    }).await.unwrap();
    let bytes = std::fs::read(&node.list_folder_backups()[0].path).unwrap();
    let dest = dir.path().join("restored.db");
    Store::restore_backup_with_recovery_code(&dest, &rescue, "restored-pass", &bytes).unwrap();
    assert_eq!(Store::open(&dest, "restored-pass").unwrap().list_all_items().unwrap().len(), 1);
    node.shutdown().await;
}

#[tokio::test]
async fn revoke_peer_removes_device_and_rotates_vault_keys() {
    let dir_a = tempfile::tempdir().unwrap();
    let dir_b = tempfile::tempdir().unwrap();
    let alice = bind_node(dir_a.path(), "alice.db", "Mac Alice").await;
    let bob = bind_node(dir_b.path(), "bob.db", "iPhone Bob").await;

    let vault_id = {
        let mut s = alice.store().lock().unwrap();
        let v = s.ensure_personal_vault().unwrap();
        s.put_item(v, login("Avant", "https://a.example", "secret-1"))
            .unwrap();
        v
    };

    let qr = alice.pairing_payload().unwrap();
    bob.connect_with_pairing(&qr).await.unwrap();
    assert_eq!(alice.trusted_peer_summaries().unwrap().len(), 1);
    assert_eq!(titles(&bob, vault_id), vec!["Avant"]);

    // Alice loses Bob's device and revokes it
    let rotated = alice.revoke_peer(&bob.endpoint_id()).unwrap();
    assert_eq!(rotated, 1);
    assert!(alice.trusted_peer_summaries().unwrap().is_empty());

    alice.shutdown().await;
    bob.shutdown().await;
}

#[tokio::test]
async fn guardian_p2p_store_restore_and_revoke_end_to_end() {
    let dir_a = tempfile::tempdir().unwrap();
    let dir_b = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let alice = bind_node(dir_a.path(), "alice.db", "Mac Alice").await;
    let bob = bind_node(dir_b.path(), "bob.db", "Mac Bob").await;

    let recovery_code = {
        let mut s = alice.store().lock().unwrap();
        let v = s.ensure_personal_vault().unwrap();
        s.put_item(v, login("Coffre Vital", "https://vital.example", "mega-secret"))
            .unwrap();
        s.create_recovery_code().unwrap()
    };

    // Alice enrolls Bob as her trusted P2P guardian using Bob's identity card
    let bob_card = bob.identity_card().unwrap();
    let enrolled = alice.enroll_guardian(&bob_card, "Proche Bob").unwrap();
    assert_eq!(enrolled.label, "Proche Bob");

    // Alice pushes her encrypted padded LVBK v2 backup to Bob
    let push_results = alice.push_to_guardians().await.unwrap();
    assert_eq!(push_results.len(), 1);
    assert!(push_results[0].ok, "guardian push error: {:?}", push_results[0].error);
    assert!(push_results[0].bytes.unwrap() >= 256 * 1024);

    // Bob sees Alice in guarded vaults (metadata only, opaque encrypted file)
    let guarded = bob.list_guarded_vaults().unwrap();
    assert_eq!(guarded.len(), 1);
    let owner_hex = guarded[0].owner_ed25519_hex.clone();

    // Alice loses all her devices -> Bob generates a one-time restore QR
    let restore_qr = bob.create_guardian_restore_qr(&owner_hex).unwrap();

    // Brand-new device with NO local vault fetches the encrypted blob from Bob
    let fetched = vault_sync::fetch_backup_from_guardian(&restore_qr, vault_sync::SyncMode::LocalOnly)
        .await
        .unwrap();

    // Second fetch with same one-time QR must fail
    assert!(
        vault_sync::fetch_backup_from_guardian(&restore_qr, vault_sync::SyncMode::LocalOnly)
            .await
            .is_err()
    );

    // Restore on brand-new device with master password
    let restored_pw = dir.path().join("alice-new-pw.db");
    Store::restore_backup(&restored_pw, "correct-horse", &fetched).unwrap();
    let opened_pw = Store::open(&restored_pw, "correct-horse").unwrap();
    assert_eq!(opened_pw.list_all_items().unwrap()[0].password.as_str(), "mega-secret");

    // Restore on brand-new device with printed recovery code
    let restored_rec = dir.path().join("alice-new-rec.db");
    Store::restore_backup_with_recovery_code(
        &restored_rec,
        &recovery_code,
        "nouveau-mot-de-passe",
        &fetched,
    )
    .unwrap();
    let opened_rec = Store::open(&restored_rec, "nouveau-mot-de-passe").unwrap();
    assert_eq!(opened_rec.list_all_items().unwrap()[0].password.as_str(), "mega-secret");

    // Alice revokes Bob -> signed DeleteBlob wipes Alice's blob on Bob
    alice.revoke_guardian(&bob.endpoint_id()).await.unwrap();
    assert!(alice.list_guardians().unwrap().is_empty());
    assert!(bob.list_guarded_vaults().unwrap().is_empty());

    alice.shutdown().await;
    bob.shutdown().await;
}

#[test]
fn start_auto_sync_works_from_non_tokio_thread() {
    let dir = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let store = Store::create(
        &dir.path().join("v.db"),
        "correct-horse",
        &KdfParams::testing(),
    )
    .unwrap();
    let mut opts = NodeOptions::new("iPhone", dir.path().join("peers.db"));
    opts.auto_sync = false;
    let node = rt.block_on(Node::bind(store, opts)).unwrap();

    // Must not panic even when called outside any Tokio runtime context (e.g. mobile FFI thread).
    node.start_auto_sync();
    node.notify_local_change();

    rt.block_on(node.shutdown());
}

#[tokio::test]
async fn an_invitation_file_lets_someone_in_only_once_the_inviter_accepts() {
    let alice_dir = tempfile::tempdir().unwrap();
    let bob_dir = tempfile::tempdir().unwrap();
    let carol_dir = tempfile::tempdir().unwrap();
    let alice = bind_node(alice_dir.path(), "alice.db", "Alice").await;
    let bob = bind_node(bob_dir.path(), "bob.db", "Bob").await;
    let carol = bind_node(carol_dir.path(), "carol.db", "Carol").await;
    let vault_id = {
        let mut guard = alice.store().lock().unwrap();
        let vault_id = guard.create_vault("Famille", VaultKind::Shared).unwrap();
        guard
            .put_item(vault_id, login("Portail", "https://portail.example", "secret"))
            .unwrap();
        vault_id
    };
    let file = alice
        .create_invitation(vault_id, "bob@example.com", Role::Editor, "alice@example.com")
        .unwrap();
    // The owner role is never handed out by a file, and a changed file is refused.
    assert!(
        alice
            .create_invitation(vault_id, "bob@example.com", Role::Admin, "alice@example.com")
            .is_err()
    );
    let mut tampered: serde_json::Value = serde_json::from_str(&file).unwrap();
    tampered["role"] = serde_json::json!("manager");
    assert!(bob.join_invitation(&tampered.to_string()).is_err());

    let opened = bob.join_invitation(&file).unwrap();
    assert_eq!(opened.vault_name, "Famille");
    // Until the inviter accepts, the invited device gets nothing.
    assert!(bob.sync_with(alice.endpoint_addr()).await.is_err());
    assert!(!knows_vault(&bob, vault_id));
    assert_eq!(bob.joined_invitations().unwrap().len(), 1);
    let sent = alice.sent_invitations().unwrap();
    let request = sent[0].requested.clone().expect("Bob's request");
    assert_eq!(request.email, "bob@example.com");
    assert_eq!(request.device_name, "Bob");
    // Both sides show the same code, to compare before letting Bob in.
    assert_eq!(request.code, bob.joined_invitations().unwrap()[0].code);
    assert_eq!(request.code.len(), 15);

    alice.accept_invitation(&request.token).unwrap();
    bob.sync_with(alice.endpoint_addr()).await.unwrap();
    assert_eq!(titles(&bob, vault_id), vec!["Portail".to_string()]);
    assert!(bob.joined_invitations().unwrap().is_empty());
    assert!(alice.sent_invitations().unwrap().is_empty());
    // A late "give up" once let in keeps the inviter's device: Bob still syncs with Alice.
    bob.cancel_joined_invitation(vault_id).unwrap();
    bob.sync_with(alice.endpoint_addr()).await.unwrap();

    // The same file opened elsewhere later lets nobody else in.
    carol.join_invitation(&file).unwrap();
    assert!(carol.sync_with(alice.endpoint_addr()).await.is_err());
    assert!(alice.sent_invitations().unwrap().is_empty());
    assert!(!knows_vault(&carol, vault_id));
    // Carol gives up: she stops waiting and forgets the inviter's device.
    carol.cancel_joined_invitation(vault_id).unwrap();
    assert!(carol.joined_invitations().unwrap().is_empty());
    alice.shutdown().await;
    bob.shutdown().await;
    carol.shutdown().await;
}

fn owner_factor(node: &Node) -> String {
    let now = 1_900_000_000;
    let secret = vault_core::generate_totp_secret().unwrap();
    let code = vault_core::totp_for_base32_at(&secret, now).unwrap();
    let mut store = node.store().lock().unwrap();
    store.set_time_ms(now * 1000);
    store.enable_account_totp(PASSWORD, &secret, &code).unwrap();
    store.set_time_ms((now + 30) * 1000);
    vault_core::totp_for_base32_at(&secret, now + 30).unwrap()
}

#[tokio::test]
async fn company_owners_use_independent_factors_and_share_only_business_vaults() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let c = tempfile::tempdir().unwrap();
    let alice = bind_node(a.path(), "a.db", "Alice").await;
    let bob = bind_node(b.path(), "b.db", "Bob").await;
    let carol = bind_node(c.path(), "c.db", "Carol").await;
    let first = alice
        .store()
        .lock()
        .unwrap()
        .create_vault("Office", VaultKind::Shared)
        .unwrap();
    let other = alice
        .store()
        .lock()
        .unwrap()
        .create_vault("Shop", VaultKind::Shared)
        .unwrap();
    let private = alice
        .store()
        .lock()
        .unwrap()
        .ensure_personal_vault()
        .unwrap();
    let personal = bob.store().lock().unwrap().ensure_personal_vault().unwrap();
    let invite =
        |id| alice.create_shared_invitation(id, "b@example.com", Role::CoOwner, "a@example.com");
    assert!(invite(first).is_err());
    let alice_code = owner_factor(&alice);
    assert!(invite(private).is_err());
    assert!(
        alice
            .create_invitation(first, "b@example.com", Role::CoOwner, "a@example.com")
            .is_err()
    );
    let file = invite(first).unwrap();
    assert!(bob.join_invitation(&file).is_err());
    assert!(bob.join_company_invitation(&file, "000000").is_err());
    let bob_code = owner_factor(&bob);
    assert!(bob.join_company_invitation(&file, "invalid").is_err());
    bob.join_company_invitation(&file, &bob_code).unwrap();
    assert!(
        !bob.store()
            .lock()
            .unwrap()
            .verify_account_totp(&bob_code)
            .unwrap()
    );
    assert!(bob.sync_with(alice.endpoint_addr()).await.is_err());
    assert!(!knows_vault(&bob, first));
    let token = alice.sent_invitations().unwrap()[0].token.clone();
    assert!(alice.accept_invitation(&token).is_err());
    assert!(
        alice
            .store()
            .lock()
            .unwrap()
            .verify_account_totp(&alice_code)
            .unwrap()
    );
    alice
        .accept_company_invitation(&token, "a@example.com")
        .unwrap();
    assert!(
        alice
            .accept_company_invitation(&token, "a@example.com")
            .is_err()
    );
    bob.sync_with(alice.endpoint_addr()).await.unwrap();
    let alice_id = alice.store().lock().unwrap().identity().unwrap();
    let bob_id = bob.store().lock().unwrap().identity().unwrap();
    for (node, peer) in [(&alice, &bob_id), (&bob, &alice_id)] {
        let mut store = node.store().lock().unwrap();
        assert!(!store.is_own_device(&peer.ed25519).unwrap());
        assert!(store.account_guards_for_own_devices().unwrap().is_empty());
        for id in [first, other] {
            assert!(store.can_manage(id).unwrap());
            assert_eq!(
                store
                    .list_members(id)
                    .unwrap()
                    .iter()
                    .filter(|m| m.role == Role::CoOwner)
                    .count(),
                2
            );
            assert!(store.revoke(id, &peer.ed25519).is_err());
            assert!(
                store
                    .set_member_role(id, &peer.ed25519, Role::Manager)
                    .is_err()
            );
        }
    }
    let from_b = bob
        .store()
        .lock()
        .unwrap()
        .create_vault("Warehouse", VaultKind::Shared)
        .unwrap();
    let from_a = alice
        .store()
        .lock()
        .unwrap()
        .create_vault("Store", VaultKind::Shared)
        .unwrap();
    bob.sync_with(alice.endpoint_addr()).await.unwrap();
    assert!(knows_vault(&alice, from_b));
    assert!(knows_vault(&bob, from_a));
    assert!(!knows_vault(&alice, personal));
    assert!(!knows_vault(&bob, private));
    let third = bob
        .create_shared_invitation(other, "c@example.com", Role::CoOwner, "b@example.com")
        .unwrap();
    let code = owner_factor(&carol);
    carol.join_company_invitation(&third, &code).unwrap();
    assert!(carol.sync_with(bob.endpoint_addr()).await.is_err());
    let token = bob.sent_invitations().unwrap()[0].token.clone();
    bob.accept_company_invitation(&token, "b@example.com")
        .unwrap();
    carol.sync_with(bob.endpoint_addr()).await.unwrap();
    for id in [first, other, from_a, from_b] {
        assert!(knows_vault(&carol, id));
    }
    assert!(!knows_vault(&carol, private));
    assert!(!knows_vault(&carol, personal));
    alice.shutdown().await;
    bob.shutdown().await;
    carol.shutdown().await;
}

#[tokio::test]
async fn a_full_access_invitation_hands_over_every_shared_vault_and_the_next_ones() {
    let alice_dir = tempfile::tempdir().unwrap();
    let bob_dir = tempfile::tempdir().unwrap();
    let alice = bind_node(alice_dir.path(), "alice.db", "Alice").await;
    let bob = bind_node(bob_dir.path(), "bob.db", "Bob").await;
    let (personal, family, shop) = {
        let mut guard = alice.store().lock().unwrap();
        let personal = guard.ensure_personal_vault().unwrap();
        let family = guard.create_vault("Famille", VaultKind::Shared).unwrap();
        let shop = guard.create_vault("Boutique", VaultKind::Shared).unwrap();
        guard
            .put_item(shop, login("Caisse", "https://caisse.example", "secret"))
            .unwrap();
        (personal, family, shop)
    };
    // The Personal vault is never the way in.
    assert!(
        alice
            .create_full_access_invitation(personal, "bob@example.com", "alice@example.com")
            .is_err()
    );
    let file = alice
        .create_full_access_invitation(family, "bob@example.com", "alice@example.com")
        .unwrap();
    let sent = alice.sent_invitations().unwrap();
    assert!(sent[0].full_access);
    assert_eq!(sent[0].role, Role::Manager);

    bob.join_invitation(&file).unwrap();
    assert!(bob.sync_with(alice.endpoint_addr()).await.is_err());
    let token = alice.sent_invitations().unwrap()[0].token.clone();
    alice.accept_invitation(&token).unwrap();
    bob.sync_with(alice.endpoint_addr()).await.unwrap();
    assert!(knows_vault(&bob, family));
    assert_eq!(titles(&bob, shop), vec!["Caisse".to_string()]);
    assert!(!knows_vault(&bob, personal));
    assert!(bob.store().lock().unwrap().can_manage(shop).unwrap());

    // A vault Alice makes afterwards reaches Bob with no new invitation.
    let later = alice
        .store()
        .lock()
        .unwrap()
        .create_vault("Atelier", VaultKind::Shared)
        .unwrap();
    bob.sync_with(alice.endpoint_addr()).await.unwrap();
    assert!(knows_vault(&bob, later));
    alice.shutdown().await;
    bob.shutdown().await;
}

#[tokio::test]
async fn a_limited_invitation_grants_only_the_current_shared_vaults() {
    let alice_dir = tempfile::tempdir().unwrap();
    let bob_dir = tempfile::tempdir().unwrap();
    let alice = bind_node(alice_dir.path(), "alice.db", "Alice").await;
    let bob = bind_node(bob_dir.path(), "bob.db", "Bob").await;
    let (personal, family, shop) = {
        let mut guard = alice.store().lock().unwrap();
        let personal = guard.ensure_personal_vault().unwrap();
        let family = guard.create_vault("Famille", VaultKind::Shared).unwrap();
        let shop = guard.create_vault("Boutique", VaultKind::Shared).unwrap();
        guard
            .put_item(shop, login("Caisse", "https://caisse.example", "secret"))
            .unwrap();
        (personal, family, shop)
    };
    // The Personal vault is never the way in.
    assert!(
        alice
            .create_shared_invitation(personal, "bob@example.com", Role::ReadOnly, "alice@example.com")
            .is_err()
    );
    let file = alice
        .create_shared_invitation(family, "bob@example.com", Role::ReadOnly, "alice@example.com")
        .unwrap();
    let sent = alice.sent_invitations().unwrap();
    assert!(sent[0].full_access);
    assert_eq!(sent[0].role, Role::ReadOnly);

    let retry = alice.reopen_invitation(family, &sent[0].token, "alice@example.com").unwrap();
    let first = vault_sync::parse_invitation(&file).unwrap();
    let second = vault_sync::parse_invitation(&retry).unwrap();
    assert!(first.token == second.token);
    assert_eq!(second.expires_unix, first.expires_unix);
    assert_eq!(second.email, first.email);
    assert_eq!(second.role, first.role);
    assert_eq!(second.vault_name, first.vault_name);
    assert_eq!(alice.sent_invitations().unwrap().len(), 1);
    assert!(alice.reopen_invitation(shop, &sent[0].token, "alice@example.com").is_err());
    assert!(alice.reopen_invitation(family, "invalid", "alice@example.com").is_err());
    bob.join_invitation(&file).unwrap();
    assert!(bob.sync_with(alice.endpoint_addr()).await.is_err());
    let token = alice.sent_invitations().unwrap()[0].token.clone();
    assert!(alice.reopen_invitation(family, &token, "alice@example.com").is_err());
    alice.accept_invitation(&token).unwrap();
    bob.sync_with(alice.endpoint_addr()).await.unwrap();
    assert!(knows_vault(&bob, family));
    assert_eq!(titles(&bob, shop), vec!["Caisse".to_string()]);
    assert!(!knows_vault(&bob, personal));
    assert!(!bob.store().lock().unwrap().can_manage(shop).unwrap());

    // Later vaults are outside the approved selection.
    let later = alice
        .store()
        .lock()
        .unwrap()
        .create_vault("Atelier", VaultKind::Shared)
        .unwrap();
    bob.sync_with(alice.endpoint_addr()).await.unwrap();
    assert!(!knows_vault(&bob, later));
    alice.shutdown().await;
    bob.shutdown().await;
}

fn knows_vault(node: &Node, vault_id: uuid::Uuid) -> bool {
    node.store()
        .lock()
        .unwrap()
        .member_vaults()
        .unwrap()
        .iter()
        .any(|vault| vault.id == vault_id)
}
