//! Principal administrators and vault hand-overs, checked across several simulated devices.

use crate::model::{TransferRecord, member_message, transfer_message};
use crate::{
    Error, IdentityPublic, ItemDraft, ItemKind, KdfParams, Role, Store, SyncBundle,
    TRANSFER_DELAY_MS, TransferState, VaultKind,
};
use zeroize::Zeroizing;

const START_MS: u64 = 1_900_000_000_000;

fn fresh(name: &str) -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::create(
        &dir.path().join(name),
        "correct-horse",
        &KdfParams::testing(),
    )
    .unwrap();
    store.set_time_ms(START_MS);
    (dir, store)
}

fn sync(left: &mut Store, right: &mut Store) {
    let mut ids = left.vault_ids().unwrap();
    for id in right.vault_ids().unwrap() {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    let from_left = left
        .export_ops_since(&ids, &right.watermarks().unwrap())
        .unwrap();
    let from_right = right
        .export_ops_since(&ids, &left.watermarks().unwrap())
        .unwrap();
    left.apply_remote_ops(&from_right).unwrap();
    right.apply_remote_ops(&from_left).unwrap();
}

/// What a device sends about one vault it still holds, even after leaving it.
fn push(from: &Store, vault: uuid::Uuid, to: &mut Store) {
    let bundle = from.export_ops_since(&[vault], &[]).unwrap();
    to.apply_remote_ops(&bundle).unwrap();
}

fn share(admin: &mut Store, vault: uuid::Uuid, guest: &mut Store, role: Role) -> IdentityPublic {
    let id = guest.identity().unwrap();
    admin.invite(vault, &id, role).unwrap();
    admin
        .set_member_label(vault, &id.ed25519, "membre@example.com")
        .unwrap();
    let bundle = admin.share_bundle(vault, &id.ed25519).unwrap();
    guest.accept_share_bundle(&bundle).unwrap();
    id
}

fn role_in(store: &Store, vault: uuid::Uuid, who: &[u8; 32]) -> Option<(Role, bool)> {
    store
        .list_members(vault)
        .unwrap()
        .into_iter()
        .find(|member| &member.ed25519 == who)
        .map(|member| (member.role, member.removed))
}

fn secret_login() -> ItemDraft {
    ItemDraft {
        id: None,
        kind: ItemKind::Login,
        title: "Console".into(),
        urls: vec!["https://console.example".into()],
        username: "admin@example".into(),
        password: Zeroizing::new("s3cret-value".into()),
        totp_uri: Some(Zeroizing::new(
            "otpauth://totp/Console?secret=JBSWY3DPEHPK3PXP".into(),
        )),
        notes: Zeroizing::new(String::new()),
        custom_fields: Vec::new(),
        tags: Vec::new(),
        favorite: false,
        attachments: Vec::new(),
        passkeys: Vec::new(),
    }
}

#[test]
fn only_an_administrator_manages_a_protected_vault() {
    let (_a, mut alice) = fresh("alice.db");
    let (_b, mut bob) = fresh("bob.db");
    let (_c, carol) = fresh("carol.db");
    let vault = alice.create_vault("Hôtel", VaultKind::Shared).unwrap();
    let alice_id = alice.identity().unwrap();
    assert!(alice.is_protected(vault).unwrap());
    assert_eq!(alice.vault_role(vault).unwrap(), Role::Admin);
    assert!(matches!(
        alice.invite(vault, &carol.identity().unwrap(), Role::Owner),
        Err(Error::Message(_))
    ));
    share(&mut alice, vault, &mut bob, Role::Editor);

    assert!(!bob.can_manage(vault).unwrap());
    assert!(matches!(
        bob.revoke(vault, &alice_id.ed25519),
        Err(Error::AccessDenied)
    ));
    assert!(matches!(
        bob.invite(vault, &carol.identity().unwrap(), Role::ReadOnly),
        Err(Error::AccessDenied)
    ));
    assert!(matches!(
        bob.set_member_role(vault, &alice_id.ed25519, Role::ReadOnly),
        Err(Error::AccessDenied)
    ));
    assert!(bob.offer_vault_transfer(vault, &alice_id.ed25519).is_err());
    assert!(matches!(bob.delete_vault(vault), Err(Error::AccessDenied)));

    // The last administrator keeps its role.
    assert!(
        alice
            .set_member_role(vault, &alice_id.ed25519, Role::Editor)
            .is_err()
    );
    assert!(alice.revoke(vault, &alice_id.ed25519).is_err());
}

#[test]
fn only_an_administrator_of_a_protected_vault_needs_proof_to_pair() {
    let (_a, mut alice) = fresh("alice.db");
    let (_b, mut bob) = fresh("bob.db");
    assert!(!alice.administers_protected_vault().unwrap());
    let vault = alice.create_vault("Hôtel", VaultKind::Shared).unwrap();
    assert!(alice.administers_protected_vault().unwrap());
    share(&mut alice, vault, &mut bob, Role::Editor);
    assert!(!bob.administers_protected_vault().unwrap());
}

#[test]
fn forged_changes_from_a_member_are_ignored_on_every_device() {
    let (_a, mut alice) = fresh("alice.db");
    let (_b, mut bob) = fresh("bob.db");
    let (_c, mut carol) = fresh("carol.db");
    let vault = alice.create_vault("Hôtel", VaultKind::Shared).unwrap();
    let alice_id = alice.identity().unwrap();
    let bob_id = share(&mut alice, vault, &mut bob, Role::Editor);
    share(&mut alice, vault, &mut carol, Role::Editor);
    sync(&mut alice, &mut bob);
    sync(&mut alice, &mut carol);

    // Bob signs, with his own key, the removal of the administrator and his own promotion.
    let full = bob.export_ops_since(&[vault], &[]).unwrap();
    let mut evict = full
        .members
        .iter()
        .find(|member| member.ed25519 == alice_id.ed25519)
        .unwrap()
        .clone();
    evict.removed = true;
    evict.removal_ts = START_MS + 10;
    evict.signer_ed25519 = bob_id.ed25519;
    evict.signature = bob.sign_message(&member_message(&evict)).unwrap();
    let mut promote = full
        .members
        .iter()
        .find(|member| member.ed25519 == bob_id.ed25519)
        .unwrap()
        .clone();
    promote.role = Role::Admin;
    promote.signer_ed25519 = bob_id.ed25519;
    promote.signature = bob.sign_message(&member_message(&promote)).unwrap();
    let forged = SyncBundle {
        members: vec![evict, promote],
        ..SyncBundle::default()
    };
    for device in [&mut alice, &mut carol] {
        device.apply_remote_ops(&forged).unwrap();
        assert_eq!(
            role_in(device, vault, &alice_id.ed25519),
            Some((Role::Admin, false))
        );
        assert_eq!(
            role_in(device, vault, &bob_id.ed25519),
            Some((Role::Editor, false))
        );
    }
    // Bob's ordinary edits still sync.
    let item = bob.put_item(vault, secret_login()).unwrap();
    sync(&mut bob, &mut carol);
    assert_eq!(carol.get_item(item.id).unwrap().title, "Console");
}

#[test]
fn transfer_waits_for_acceptance_and_the_delay_then_hands_everything_over() {
    let (_m, mut mac) = fresh("mac.db");
    let (_p, mut phone) = fresh("phone.db");
    let (_l, mut client) = fresh("client.db");
    let (_n, mut newcomer) = fresh("newcomer.db");
    mac.ensure_personal_vault().unwrap();
    let vault = mac.create_vault("Mission", VaultKind::Shared).unwrap();
    let phone_id = phone.identity().unwrap();
    mac.enroll_own_device(&phone_id).unwrap();
    sync(&mut mac, &mut phone);
    assert_eq!(phone.vault_role(vault).unwrap(), Role::Admin);
    let item = mac.put_item(vault, secret_login()).unwrap();
    let client_id = share(&mut mac, vault, &mut client, Role::Manager);
    sync(&mut mac, &mut client);

    // Not to oneself, not to a stranger, one at a time.
    assert!(mac.offer_vault_transfer(vault, &phone_id.ed25519).is_err());
    assert!(
        mac.offer_vault_transfer(vault, &newcomer.identity().unwrap().ed25519)
            .is_err()
    );
    let offer = mac.offer_vault_transfer(vault, &client_id.ed25519).unwrap();
    assert_eq!(offer.due_at, START_MS + TRANSFER_DELAY_MS);
    assert!(mac.offer_vault_transfer(vault, &client_id.ed25519).is_err());
    // Only the recipient answers.
    assert!(matches!(
        mac.answer_vault_transfer(offer.transfer_id, true),
        Err(Error::AccessDenied)
    ));

    sync(&mut mac, &mut client);
    let seen = client.list_vault_transfers().unwrap();
    assert_eq!(seen[0].state, TransferState::Offered);
    client
        .answer_vault_transfer(offer.transfer_id, true)
        .unwrap();
    sync(&mut mac, &mut client);

    // Accepted, but the sender keeps the vault until the delay has passed.
    mac.set_time_ms(START_MS + TRANSFER_DELAY_MS - 1);
    assert_eq!(mac.finalize_due_transfers().unwrap(), 0);
    // Only the device that made the offer hands the vault over.
    phone.set_time_ms(START_MS + TRANSFER_DELAY_MS);
    sync(&mut mac, &mut phone);
    assert_eq!(phone.finalize_due_transfers().unwrap(), 0);
    mac.set_time_ms(START_MS + TRANSFER_DELAY_MS);
    assert_eq!(mac.finalize_due_transfers().unwrap(), 1);
    assert!(!mac.vault_ids().unwrap().contains(&vault));

    push(&mac, vault, &mut client);
    assert_eq!(client.vault_role(vault).unwrap(), Role::Admin);
    let mac_id = mac.identity().unwrap();
    assert_eq!(
        role_in(&client, vault, &mac_id.ed25519),
        Some((Role::Admin, true))
    );
    assert_eq!(
        role_in(&client, vault, &phone_id.ed25519),
        Some((Role::Admin, true))
    );
    let kept = client.get_item(item.id).unwrap();
    assert_eq!(kept.password.as_str(), "s3cret-value");
    assert!(kept.totp_uri.is_some());
    assert_eq!(
        client.list_vault_transfers().unwrap()[0].state,
        TransferState::Done
    );

    // The sender's other devices lose the vault too.
    push(&client, vault, &mut phone);
    assert!(!phone.vault_ids().unwrap().contains(&vault));
    assert!(phone.get_item(item.id).is_err());

    // The new administrator runs the vault on its own, for people who never knew the sender.
    share(&mut client, vault, &mut newcomer, Role::ReadOnly);
    sync(&mut client, &mut newcomer);
    assert_eq!(
        newcomer.get_item(item.id).unwrap().password.as_str(),
        "s3cret-value"
    );
    // What the former administrator still sends changes nothing.
    let late = mac.export_ops_since(&[vault], &[]).unwrap();
    newcomer.apply_remote_ops(&late).unwrap();
    client.apply_remote_ops(&late).unwrap();
    assert_eq!(client.vault_role(vault).unwrap(), Role::Admin);
    assert!(client.can_manage(vault).unwrap());
}

#[test]
fn transfer_can_be_declined_or_cancelled_and_its_delay_cannot_be_shortened() {
    let (_a, mut alice) = fresh("alice.db");
    let (_b, mut bob) = fresh("bob.db");
    let vault = alice.create_vault("Mission", VaultKind::Shared).unwrap();
    let bob_id = share(&mut alice, vault, &mut bob, Role::Manager);
    let after_delay = START_MS + TRANSFER_DELAY_MS + 1;

    let declined = alice.offer_vault_transfer(vault, &bob_id.ed25519).unwrap();
    sync(&mut alice, &mut bob);
    bob.answer_vault_transfer(declined.transfer_id, false)
        .unwrap();
    sync(&mut alice, &mut bob);
    alice.set_time_ms(after_delay);
    assert_eq!(alice.finalize_due_transfers().unwrap(), 0);
    assert_eq!(alice.vault_role(vault).unwrap(), Role::Admin);

    alice.set_time_ms(START_MS);
    let cancelled = alice.offer_vault_transfer(vault, &bob_id.ed25519).unwrap();
    sync(&mut alice, &mut bob);
    bob.answer_vault_transfer(cancelled.transfer_id, true)
        .unwrap();
    sync(&mut alice, &mut bob);
    alice.cancel_vault_transfer(cancelled.transfer_id).unwrap();
    alice.set_time_ms(after_delay);
    assert_eq!(alice.finalize_due_transfers().unwrap(), 0);
    sync(&mut alice, &mut bob);
    let states: Vec<TransferState> = bob
        .list_vault_transfers()
        .unwrap()
        .into_iter()
        .map(|transfer| transfer.state)
        .collect();
    assert!(states.iter().all(|state| *state != TransferState::Offered));
    assert!(
        bob.answer_vault_transfer(cancelled.transfer_id, true)
            .is_err()
    );

    // The recipient backdates its acceptance to skip the wait: the sender keeps its own date.
    alice.set_time_ms(START_MS);
    let offer = alice.offer_vault_transfer(vault, &bob_id.ed25519).unwrap();
    let backdated = TransferRecord {
        transfer_id: offer.transfer_id,
        vault_id: vault,
        from_ed25519: offer.from_ed25519,
        to_ed25519: bob_id.ed25519,
        offered_at: START_MS - TRANSFER_DELAY_MS,
        state: TransferState::Accepted,
        signer_ed25519: bob_id.ed25519,
        signature: [0; 64],
    };
    let signature = bob.sign_message(&transfer_message(&backdated)).unwrap();
    let forged = SyncBundle {
        transfers: vec![TransferRecord {
            signature,
            ..backdated
        }],
        ..SyncBundle::default()
    };
    alice.apply_remote_ops(&forged).unwrap();
    alice.set_time_ms(START_MS + 1);
    assert_eq!(alice.finalize_due_transfers().unwrap(), 0);
    let kept = alice
        .list_vault_transfers()
        .unwrap()
        .into_iter()
        .find(|transfer| transfer.transfer_id == offer.transfer_id)
        .unwrap();
    assert_eq!(kept.state, TransferState::Offered);
    assert_eq!(kept.offered_at, START_MS);
}

#[test]
fn vaults_made_by_older_builds_get_their_creator_as_administrator() {
    let (_m, mut mac) = fresh("mac.db");
    let (_p, mut phone) = fresh("phone.db");
    let (_b, mut bob) = fresh("bob.db");
    mac.ensure_personal_vault().unwrap();
    let vault = mac.create_vault("Ancien", VaultKind::Shared).unwrap();
    mac.testing_unprotect(vault).unwrap();
    let phone_id = phone.identity().unwrap();
    mac.enroll_own_device(&phone_id).unwrap();
    sync(&mut mac, &mut phone);
    let bob_id = share(&mut mac, vault, &mut bob, Role::Owner);
    sync(&mut mac, &mut bob);
    assert!(!bob.is_protected(vault).unwrap());

    // An owner other than the creator cannot make itself administrator.
    let mut grab = bob
        .export_ops_since(&[vault], &[])
        .unwrap()
        .members
        .into_iter()
        .find(|member| member.ed25519 == bob_id.ed25519)
        .unwrap();
    grab.role = Role::Admin;
    grab.signer_ed25519 = bob_id.ed25519;
    grab.signature = bob.sign_message(&member_message(&grab)).unwrap();
    mac.apply_remote_ops(&SyncBundle {
        members: vec![grab],
        ..SyncBundle::default()
    })
    .unwrap();
    assert!(!mac.is_protected(vault).unwrap());

    // The creator's device protects it at unlock, for itself and its other devices.
    assert_eq!(mac.protect_created_vaults().unwrap(), 1);
    assert_eq!(mac.protect_created_vaults().unwrap(), 0);
    sync(&mut mac, &mut bob);
    sync(&mut mac, &mut phone);
    let mac_id = mac.identity().unwrap();
    for device in [&bob, &phone] {
        assert!(device.is_protected(vault).unwrap());
        assert_eq!(
            role_in(device, vault, &mac_id.ed25519),
            Some((Role::Admin, false))
        );
        assert_eq!(
            role_in(device, vault, &phone_id.ed25519),
            Some((Role::Admin, false))
        );
        assert_eq!(
            role_in(device, vault, &bob_id.ed25519),
            Some((Role::Owner, false))
        );
    }
    assert!(!bob.can_manage(vault).unwrap());
    assert!(matches!(
        bob.revoke(vault, &mac_id.ed25519),
        Err(Error::AccessDenied)
    ));
}

#[test]
fn a_replayed_older_role_never_comes_back() {
    let (_a, mut alice) = fresh("alice.db");
    let (_b, mut bob) = fresh("bob.db");
    let (_c, mut carol) = fresh("carol.db");
    let vault = alice.create_vault("Hôtel", VaultKind::Shared).unwrap();
    let bob_id = share(&mut alice, vault, &mut bob, Role::Manager);
    share(&mut alice, vault, &mut carol, Role::Editor);
    sync(&mut alice, &mut bob);
    sync(&mut alice, &mut carol);
    let old_appointment = alice
        .export_ops_since(&[vault], &[])
        .unwrap()
        .members
        .into_iter()
        .find(|member| member.ed25519 == bob_id.ed25519)
        .unwrap();
    assert_eq!(old_appointment.role, Role::Manager);

    alice.set_time_ms(START_MS + 1_000);
    alice
        .set_member_role(vault, &bob_id.ed25519, Role::Editor)
        .unwrap();
    sync(&mut alice, &mut carol);
    sync(&mut alice, &mut bob);

    // Bob keeps the record the administrator once signed and sends it again.
    let replay = SyncBundle {
        members: vec![old_appointment],
        ..SyncBundle::default()
    };
    for device in [&mut alice, &mut carol, &mut bob] {
        device.apply_remote_ops(&replay).unwrap();
        assert_eq!(
            role_in(device, vault, &bob_id.ed25519),
            Some((Role::Editor, false))
        );
    }
    assert!(!bob.can_manage(vault).unwrap());
}

#[test]
fn a_change_wins_over_an_earlier_one_from_a_computer_whose_clock_runs_ahead() {
    let (_a, mut alice) = fresh("alice.db");
    let (_b, mut bob) = fresh("bob.db");
    let (_c, mut carol) = fresh("carol.db");
    let vault = alice.create_vault("Hôtel", VaultKind::Shared).unwrap();
    share(&mut alice, vault, &mut bob, Role::Manager);
    let carol_id = share(&mut alice, vault, &mut carol, Role::Editor);
    sync(&mut alice, &mut bob);
    sync(&mut alice, &mut carol);

    // Alice's computer runs an hour ahead when she makes Carol read-only.
    alice.set_time_ms(START_MS + 3_600_000);
    alice
        .set_member_role(vault, &carol_id.ed25519, Role::ReadOnly)
        .unwrap();
    sync(&mut alice, &mut bob);

    // Ten minutes later by the right time, Bob, an administrator, gives edit back.
    bob.set_time_ms(START_MS + 600_000);
    bob.set_member_role(vault, &carol_id.ed25519, Role::Editor)
        .unwrap();
    sync(&mut alice, &mut bob);
    sync(&mut alice, &mut carol);
    sync(&mut alice, &mut bob);

    for device in [&alice, &bob, &carol] {
        assert_eq!(
            role_in(device, vault, &carol_id.ed25519),
            Some((Role::Editor, false))
        );
    }
}

#[test]
fn the_account_two_factor_code_follows_the_person_to_their_paired_devices_only() {
    let (_m, mut mac) = fresh("mac.db");
    let (_p, mut phone) = fresh("phone.db");
    let (_b, mut bob) = fresh("bob.db");
    let mac_id = mac.identity().unwrap();
    let phone_id = phone.identity().unwrap();
    let bob_id = bob.identity().unwrap();
    // The phone scanned the Mac's pairing code.
    mac.mark_own_device(&phone_id, true).unwrap();
    phone.mark_own_device(&mac_id, false).unwrap();

    let t0 = START_MS / 1000;
    let secret = crate::generate_totp_secret().unwrap();
    let first = crate::totp::totp_for_base32_at(&secret, t0).unwrap();
    mac.enable_account_totp("correct-horse", &secret, &first).unwrap();

    // Only the phone gets it, sealed for itself.
    assert!(mac.account_guard_for(&bob_id.x25519).unwrap().is_none());
    let guard = mac.account_guard_for(&phone_id.x25519).unwrap().unwrap();
    assert!(!bob.apply_account_guard(&guard).unwrap());
    assert!(bob.has_account_totp().unwrap().is_none());
    assert!(phone.apply_account_guard(&guard).unwrap());
    phone.set_time_ms(START_MS + 30_000);
    let next = crate::totp::totp_for_base32_at(&secret, t0 + 30).unwrap();
    assert!(phone.verify_account_totp(&next).unwrap());
    // The same state again changes nothing; the phone passes it on to the Mac too, which
    // already has it.
    assert!(!phone.apply_account_guard(&guard).unwrap());
    let back = phone.account_guard_for(&mac_id.x25519).unwrap().unwrap();
    assert!(!mac.apply_account_guard(&back).unwrap());
    assert_eq!(phone.account_guards_for_own_devices().unwrap().len(), 1);

    // A tampered record is refused.
    let mut forged = mac.account_guard_for(&phone_id.x25519).unwrap().unwrap();
    forged.updated_at += 1;
    assert!(phone.apply_account_guard(&forged).is_err());
    // Bob cannot push his own secret onto the phone.
    let (_x, mut bob_mac) = fresh("bob-mac.db");
    bob_mac.mark_own_device(&phone_id, true).unwrap();
    let bob_secret = crate::generate_totp_secret().unwrap();
    bob_mac.set_time_ms(START_MS + 60_000);
    let bob_code = crate::totp::totp_for_base32_at(&bob_secret, t0 + 60).unwrap();
    bob_mac.enable_account_totp("correct-horse", &bob_secret, &bob_code).unwrap();
    let pushed = bob_mac.account_guard_for(&phone_id.x25519).unwrap().unwrap();
    assert!(!phone.apply_account_guard(&pushed).unwrap());

    // Moving to another authenticator app on the Mac moves the phone too.
    mac.set_time_ms(START_MS + 90_000);
    phone.set_time_ms(START_MS + 90_000);
    let new_secret = crate::generate_totp_secret().unwrap();
    let current_code = crate::totp::totp_for_base32_at(&secret, t0 + 90).unwrap();
    let new_code = crate::totp::totp_for_base32_at(&new_secret, t0 + 90).unwrap();
    mac.replace_account_totp("correct-horse", &current_code, &new_secret, &new_code)
        .unwrap();
    let moved = mac.account_guard_for(&phone_id.x25519).unwrap().unwrap();
    assert!(phone.apply_account_guard(&moved).unwrap());
    phone.set_time_ms(START_MS + 120_000);
    let phone_code = crate::totp::totp_for_base32_at(&new_secret, t0 + 120).unwrap();
    assert!(phone.verify_account_totp(&phone_code).unwrap());
}

#[test]
fn a_vault_opened_on_a_device_that_never_saw_the_two_factor_code_asks_for_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.db");
    let mut mac = Store::create(&path, "correct-horse", &KdfParams::testing()).unwrap();
    mac.set_time_ms(START_MS);
    mac.set_device_id("mac-hardware-id").unwrap();
    // No code yet: nothing to ask.
    assert!(!mac.needs_totp_on_this_device().unwrap());
    let t0 = START_MS / 1000;
    let secret = crate::generate_totp_secret().unwrap();
    let code = crate::totp::totp_for_base32_at(&secret, t0).unwrap();
    mac.enable_account_totp("correct-horse", &secret, &code).unwrap();
    // The device that set the code up already holds it.
    assert!(!mac.needs_totp_on_this_device().unwrap());
    drop(mac);

    // The very same file opened on another computer asks for the code once.
    let mut other = Store::open(&path, "correct-horse").unwrap();
    other.set_time_ms(START_MS + 30_000);
    other.set_device_id("other-hardware-id").unwrap();
    assert!(other.needs_totp_on_this_device().unwrap());
    assert!(!other.confirm_device_with_totp("000000").unwrap());
    assert!(other.needs_totp_on_this_device().unwrap());
    let next = crate::totp::totp_for_base32_at(&secret, t0 + 30).unwrap();
    assert!(other.confirm_device_with_totp(&next).unwrap());
    drop(other);

    // Each device is remembered on its own; an unnamed device always counts as new.
    let mut reopened = Store::open(&path, "correct-horse").unwrap();
    assert!(reopened.needs_totp_on_this_device().unwrap());
    reopened.set_device_id("other-hardware-id").unwrap();
    assert!(!reopened.needs_totp_on_this_device().unwrap());
    reopened.set_device_id("mac-hardware-id").unwrap();
    assert!(!reopened.needs_totp_on_this_device().unwrap());
    // A backup keeps the code: restored with the master password, it still asks for it.
    let backup = reopened.export_backup("correct-horse").unwrap();
    drop(reopened);
    let restored_path = dir.path().join("restored.db");
    Store::restore_backup(&restored_path, "correct-horse", &backup).unwrap();
    let mut restored = Store::open(&restored_path, "correct-horse").unwrap();
    restored.set_device_id("stolen-laptop").unwrap();
    assert!(restored.has_account_totp().unwrap().is_some());
    assert!(restored.needs_totp_on_this_device().unwrap());
}

#[test]
fn a_vault_co_member_never_counts_as_one_of_my_devices() {
    let (_a, mut alice) = fresh("alice.db");
    let (_b, mut bob) = fresh("bob.db");
    let vault = bob.create_vault("Hôtel", VaultKind::Shared).unwrap();
    share(&mut bob, vault, &mut alice, Role::Editor);
    let bob_id = bob.identity().unwrap();

    let t0 = START_MS / 1000;
    let secret = crate::generate_totp_secret().unwrap();
    let code = crate::totp::totp_for_base32_at(&secret, t0).unwrap();
    alice.enable_account_totp("correct-horse", &secret, &code).unwrap();
    assert!(alice.account_guard_for(&bob_id.x25519).unwrap().is_none());

    // A second code never silently replaces the first.
    let other = crate::generate_totp_secret().unwrap();
    alice.set_time_ms(START_MS + 30_000);
    let other_code = crate::totp::totp_for_base32_at(&other, t0 + 30).unwrap();
    assert!(alice.enable_account_totp("correct-horse", &other, &other_code).is_err());
}

#[test]
fn an_administrator_re_signs_details_an_owner_set_before_protection() {
    let (_m, mut mac) = fresh("mac.db");
    let (_b, mut bob) = fresh("bob.db");
    let (_c, mut carol) = fresh("carol.db");
    mac.ensure_personal_vault().unwrap();
    let vault = mac.create_vault("Ancien", VaultKind::Shared).unwrap();
    mac.testing_unprotect(vault).unwrap();
    share(&mut mac, vault, &mut bob, Role::Owner);
    bob.set_vault_details(vault, "Renamed by Bob", "fluent:key", "").unwrap();
    sync(&mut mac, &mut bob);
    assert_eq!(mac.protect_created_vaults().unwrap(), 1);

    // Someone joining after the protection still sees Bob's name, now signed by the administrator.
    share(&mut mac, vault, &mut carol, Role::Editor);
    sync(&mut mac, &mut carol);
    let seen = carol.list_vaults().unwrap().into_iter().find(|v| v.id == vault).unwrap();
    assert_eq!(seen.name, "Renamed by Bob");
    assert_eq!(seen.icon, "fluent:key");
}

#[test]
fn the_owner_is_untouchable_and_administrators_manage_only_the_roles_below() {
    let (_a, mut alice) = fresh("alice.db");
    let (_b, mut bob) = fresh("bob.db");
    let (_c, mut carol) = fresh("carol.db");
    let (_d, mut dave) = fresh("dave.db");
    let (_e, erin) = fresh("erin.db");
    let vault = alice.create_vault("Hôtel", VaultKind::Shared).unwrap();
    alice.put_item(vault, secret_login()).unwrap();
    let alice_id = alice.identity().unwrap();
    let bob_id = share(&mut alice, vault, &mut bob, Role::Manager);
    let carol_id = share(&mut alice, vault, &mut carol, Role::Editor);
    sync(&mut alice, &mut bob);
    sync(&mut alice, &mut carol);
    assert!(bob.can_manage(vault).unwrap());
    let erin_id = erin.identity().unwrap();

    // Nobody names an owner; only the owner names an administrator.
    assert!(alice.invite(vault, &erin_id, Role::Admin).is_err());
    assert!(bob.invite(vault, &erin_id, Role::Admin).is_err());
    assert!(bob.invite(vault, &erin_id, Role::Manager).is_err());
    assert!(alice.set_member_role(vault, &bob_id.ed25519, Role::Admin).is_err());

    // The administrator cannot touch the owner.
    assert!(bob.revoke(vault, &alice_id.ed25519).is_err());
    assert!(bob.set_member_role(vault, &alice_id.ed25519, Role::Editor).is_err());
    assert!(bob.offer_vault_transfer(vault, &bob_id.ed25519).is_err());
    // Nor can the owner remove itself or be turned into something else.
    assert!(alice.set_member_role(vault, &alice_id.ed25519, Role::Manager).is_err());

    // Below its own role, the administrator does everything, and every device accepts it.
    let dave_id = share(&mut bob, vault, &mut dave, Role::Editor);
    bob.set_member_role(vault, &carol_id.ed25519, Role::ReadOnly).unwrap();
    sync(&mut alice, &mut bob);
    sync(&mut alice, &mut carol);
    sync(&mut alice, &mut dave);
    for device in [&alice, &bob, &carol, &dave] {
        assert_eq!(role_in(device, vault, &dave_id.ed25519), Some((Role::Editor, false)));
        assert_eq!(role_in(device, vault, &carol_id.ed25519), Some((Role::ReadOnly, false)));
    }
    assert_eq!(dave.list_all_items().unwrap().len(), 1);

    // Removing someone renews the key; the owner and the others still read the vault.
    bob.revoke(vault, &dave_id.ed25519).unwrap();
    sync(&mut alice, &mut bob);
    sync(&mut alice, &mut carol);
    assert_eq!(role_in(&alice, vault, &dave_id.ed25519), Some((Role::Editor, true)));
    assert_eq!(alice.list_all_items().unwrap().len(), 1);
    assert_eq!(carol.list_all_items().unwrap().len(), 1);

    // The owner names and removes administrators.
    alice.set_member_role(vault, &bob_id.ed25519, Role::Editor).unwrap();
    sync(&mut alice, &mut bob);
    assert!(!bob.can_manage(vault).unwrap());
}

#[test]
fn an_administrator_forging_a_change_above_its_role_is_ignored_on_every_device() {
    let (_a, mut alice) = fresh("alice.db");
    let (_b, mut bob) = fresh("bob.db");
    let (_c, mut carol) = fresh("carol.db");
    let (_d, mut dave) = fresh("dave.db");
    let vault = alice.create_vault("Hôtel", VaultKind::Shared).unwrap();
    let alice_id = alice.identity().unwrap();
    let bob_id = share(&mut alice, vault, &mut bob, Role::Manager);
    let carol_id = share(&mut alice, vault, &mut carol, Role::Manager);
    let dave_id = share(&mut alice, vault, &mut dave, Role::Editor);
    sync(&mut alice, &mut bob);
    sync(&mut alice, &mut carol);
    sync(&mut alice, &mut dave);

    let full = bob.export_ops_since(&[vault], &[]).unwrap();
    let forge = |who: &[u8; 32], change: &dyn Fn(&mut crate::model::MemberRecord)| {
        let mut record = full
            .members
            .iter()
            .find(|member| &member.ed25519 == who)
            .unwrap()
            .clone();
        change(&mut record);
        record.removal_ts = START_MS + 10_000;
        record.signer_ed25519 = bob_id.ed25519;
        record.signature = bob.sign_message(&member_message(&record)).unwrap();
        record
    };
    let forged = SyncBundle {
        members: vec![
            // Removing the owner, removing another administrator, promoting oneself to owner,
            // and naming a member administrator.
            forge(&alice_id.ed25519, &|record| record.removed = true),
            forge(&carol_id.ed25519, &|record| record.role = Role::Editor),
            forge(&bob_id.ed25519, &|record| record.role = Role::Admin),
            forge(&dave_id.ed25519, &|record| record.role = Role::Manager),
        ],
        ..SyncBundle::default()
    };
    for device in [&mut alice, &mut carol, &mut dave] {
        device.apply_remote_ops(&forged).unwrap();
        assert_eq!(role_in(device, vault, &alice_id.ed25519), Some((Role::Admin, false)));
        assert_eq!(role_in(device, vault, &carol_id.ed25519), Some((Role::Manager, false)));
        assert_eq!(role_in(device, vault, &bob_id.ed25519), Some((Role::Manager, false)));
        assert_eq!(role_in(device, vault, &dave_id.ed25519), Some((Role::Editor, false)));
    }
}

#[test]
fn an_administrator_can_neither_lock_the_owner_out_nor_change_the_key() {
    use crate::model::WrappedKeyRecord;
    let (_a, mut alice) = fresh("alice.db");
    let (_b, mut bob) = fresh("bob.db");
    let (_c, mut carol) = fresh("carol.db");
    let (_d, mut dave) = fresh("dave.db");
    let vault = alice.create_vault("Hôtel", VaultKind::Shared).unwrap();
    alice.put_item(vault, secret_login()).unwrap();
    let alice_id = alice.identity().unwrap();
    let bob_id = share(&mut alice, vault, &mut bob, Role::Manager);
    let carol_id = share(&mut alice, vault, &mut carol, Role::Editor);
    sync(&mut alice, &mut bob);
    sync(&mut alice, &mut carol);

    // Bob signs a key of his own for Alice at the current version, and a new key version.
    let full = bob.export_ops_since(&[vault], &[]).unwrap();
    let mut forged_wrap: WrappedKeyRecord = full
        .wrapped_keys
        .iter()
        .find(|wrap| wrap.member_x25519 == alice_id.x25519)
        .unwrap()
        .clone();
    forged_wrap.ciphertext = vec![7; forged_wrap.ciphertext.len()];
    forged_wrap.signer_ed25519 = bob_id.ed25519;
    forged_wrap.signature = bob
        .sign_message(&crate::model::wrap_message(&forged_wrap))
        .unwrap();
    let mut forged_vault = full.vaults.iter().find(|v| v.id == vault).unwrap().clone();
    forged_vault.key_version += 1;
    forged_vault.signer_ed25519 = bob_id.ed25519;
    forged_vault.signature = bob
        .sign_message(&crate::model::vault_message(&forged_vault))
        .unwrap();
    let forged = SyncBundle {
        vaults: vec![forged_vault],
        wrapped_keys: vec![forged_wrap],
        ..SyncBundle::default()
    };
    for device in [&mut alice, &mut carol] {
        device.apply_remote_ops(&forged).unwrap();
        assert_eq!(device.list_all_items().unwrap().len(), 1);
    }

    // An administrator's removal: the owner renews the key at its next sync, and everyone
    // still in the vault keeps reading it, including someone the administrator invites then.
    bob.revoke(vault, &carol_id.ed25519).unwrap();
    let dave_id = share(&mut bob, vault, &mut dave, Role::ReadOnly);
    sync(&mut bob, &mut dave);
    assert_eq!(dave.list_all_items().unwrap().len(), 1);
    sync(&mut alice, &mut bob);
    sync(&mut alice, &mut dave);
    sync(&mut alice, &mut bob);
    assert_eq!(role_in(&alice, vault, &carol_id.ed25519), Some((Role::Editor, true)));
    let renewed = alice.export_ops_since(&[vault], &[]).unwrap();
    let version = renewed.vaults.iter().find(|v| v.id == vault).unwrap().key_version;
    assert!(version > full.vaults.iter().find(|v| v.id == vault).unwrap().key_version);
    assert!(!renewed.wrapped_keys.iter().any(|wrap| wrap.key_version == version
        && wrap.member_x25519 == carol_id.x25519));
    for device in [&alice, &bob, &dave] {
        assert_eq!(device.list_all_items().unwrap().len(), 1);
    }
    assert_eq!(role_in(&alice, vault, &dave_id.ed25519), Some((Role::ReadOnly, false)));

    // An administrator may leave; the owner stays untouchable.
    assert!(bob.revoke(vault, &alice_id.ed25519).is_err());
    bob.revoke(vault, &bob_id.ed25519).unwrap();
    sync(&mut alice, &mut bob);
    assert_eq!(role_in(&alice, vault, &bob_id.ed25519), Some((Role::Manager, true)));
}

#[test]
fn two_owner_devices_seeing_the_same_removal_renew_the_key_once() {
    let (_m, mut mac) = fresh("mac.db");
    let (_p, mut phone) = fresh("phone.db");
    let (_b, mut bob) = fresh("bob.db");
    let (_c, mut carol) = fresh("carol.db");
    mac.ensure_personal_vault().unwrap();
    let vault = mac.create_vault("Mission", VaultKind::Shared).unwrap();
    mac.enroll_own_device(&phone.identity().unwrap()).unwrap();
    mac.put_item(vault, secret_login()).unwrap();
    sync(&mut mac, &mut phone);
    share(&mut mac, vault, &mut bob, Role::Manager);
    let carol_id = share(&mut mac, vault, &mut carol, Role::Editor);
    sync(&mut mac, &mut bob);
    sync(&mut mac, &mut phone);
    sync(&mut phone, &mut bob);

    bob.revoke(vault, &carol_id.ed25519).unwrap();
    push(&bob, vault, &mut mac);
    push(&bob, vault, &mut phone);
    mac.put_item(vault, secret_login()).unwrap();
    phone.put_item(vault, secret_login()).unwrap();
    for _ in 0..2 {
        sync(&mut mac, &mut phone);
        sync(&mut mac, &mut bob);
        sync(&mut phone, &mut bob);
    }
    for device in [&mac, &phone, &bob] {
        assert_eq!(device.list_all_items().unwrap().len(), 3);
    }
}

#[test]
fn a_copied_encryption_key_never_makes_the_owner_renew_again_and_again() {
    let (_a, mut alice) = fresh("alice.db");
    let (_b, mut bob) = fresh("bob.db");
    let vault = alice.create_vault("Hôtel", VaultKind::Shared).unwrap();
    alice.put_item(vault, secret_login()).unwrap();
    let alice_id = alice.identity().unwrap();
    share(&mut alice, vault, &mut bob, Role::Manager);
    sync(&mut alice, &mut bob);
    let fake = IdentityPublic {
        x25519: alice_id.x25519,
        ed25519: [9; 32],
    };
    assert!(bob.invite(vault, &fake, Role::Editor).is_err());

    let before = alice.export_ops_since(&[vault], &[]).unwrap();
    let version = |bundle: &SyncBundle| bundle.vaults.iter().find(|v| v.id == vault).unwrap().key_version;
    let start = version(&before);
    for _ in 0..3 {
        alice.apply_remote_ops(&SyncBundle::default()).unwrap();
    }
    assert_eq!(version(&alice.export_ops_since(&[vault], &[]).unwrap()), start);
}

#[test]
fn someone_invited_just_before_a_renewal_still_gets_the_key() {
    let (_a, mut alice) = fresh("alice.db");
    let (_b, mut bob) = fresh("bob.db");
    let (_c, mut carol) = fresh("carol.db");
    let (_d, mut dave) = fresh("dave.db");
    let vault = alice.create_vault("Hôtel", VaultKind::Shared).unwrap();
    alice.put_item(vault, secret_login()).unwrap();
    share(&mut alice, vault, &mut bob, Role::Manager);
    let carol_id = share(&mut alice, vault, &mut carol, Role::Editor);
    sync(&mut alice, &mut bob);

    alice.revoke(vault, &carol_id.ed25519).unwrap();
    share(&mut bob, vault, &mut dave, Role::ReadOnly);
    for _ in 0..3 {
        sync(&mut alice, &mut bob);
        sync(&mut alice, &mut dave);
        sync(&mut bob, &mut dave);
    }
    assert_eq!(dave.list_all_items().unwrap().len(), 1);
}

#[test]
fn another_owner_device_renews_the_key_an_hour_after_the_first_one_went_missing() {
    let (_m, mut mac) = fresh("mac.db");
    let (_p, mut phone) = fresh("phone.db");
    let (_b, mut bob) = fresh("bob.db");
    let (_c, mut carol) = fresh("carol.db");
    mac.ensure_personal_vault().unwrap();
    let vault = mac.create_vault("Mission", VaultKind::Shared).unwrap();
    mac.enroll_own_device(&phone.identity().unwrap()).unwrap();
    mac.put_item(vault, secret_login()).unwrap();
    sync(&mut mac, &mut phone);
    share(&mut mac, vault, &mut bob, Role::Manager);
    let carol_id = share(&mut mac, vault, &mut carol, Role::Editor);
    sync(&mut mac, &mut bob);
    sync(&mut mac, &mut phone);
    sync(&mut phone, &mut bob);
    // Whichever owner device would renew first is the one that went missing.
    let (lost, mut relay) = if mac.identity().unwrap().ed25519 < phone.identity().unwrap().ed25519 {
        (mac, phone)
    } else {
        (phone, mac)
    };
    drop(lost);
    let version = |store: &Store| {
        store
            .export_ops_since(&[vault], &[])
            .unwrap()
            .vaults
            .iter()
            .find(|v| v.id == vault)
            .unwrap()
            .key_version
    };
    let start = version(&relay);
    let t0 = 1_900_000_000_000u64;
    relay.set_time_ms(t0);
    bob.revoke(vault, &carol_id.ed25519).unwrap();
    push(&bob, vault, &mut relay);
    assert_eq!(version(&relay), start, "the relay first waits for the missing device");
    relay.set_time_ms(t0 + 30 * 60 * 1000);
    relay.apply_remote_ops(&SyncBundle::default()).unwrap();
    assert_eq!(version(&relay), start);
    relay.set_time_ms(t0 + 61 * 60 * 1000);
    relay.apply_remote_ops(&SyncBundle::default()).unwrap();
    assert!(version(&relay) > start, "after an hour the relay renews the key");
}

#[test]
fn an_unlocked_account_derives_the_same_link_key_every_time_and_only_it_opens_its_secrets() {
    let (_a, alice) = fresh("alice.db");
    let (_b, bob) = fresh("bob.db");
    let key = alice.account_link_key().unwrap();
    assert_eq!(*key, *alice.account_link_key().unwrap());
    assert_ne!(*key, *bob.account_link_key().unwrap());
    let secret = crate::random_secret().unwrap();
    let sealed = crate::seal_local(&key, b"context", secret.as_slice()).unwrap();
    assert_eq!(crate::open_local(&key, b"context", &sealed).unwrap(), secret.to_vec());
    assert!(crate::open_local(&key, b"other", &sealed).is_err());
    assert!(crate::open_local(&bob.account_link_key().unwrap(), b"context", &sealed).is_err());
}

fn company_factor(store: &mut Store) -> String {
    let secret = crate::generate_totp_secret().unwrap();
    let first = crate::totp::totp_for_base32_at(&secret, START_MS / 1000).unwrap();
    store
        .enable_account_totp("correct-horse", &secret, &first)
        .unwrap();
    store.set_time_ms(START_MS + 30_000);
    crate::totp::totp_for_base32_at(&secret, START_MS / 1000 + 30).unwrap()
}

#[test]
fn apple_import_does_not_grant_company_owners_access_to_new_collections() {
    let (_a, mut owner) = fresh("owner.db");
    let (_b, mut partner) = fresh("partner.db");
    let personal = owner.ensure_personal_vault().unwrap();
    company_factor(&mut owner);
    let anchor = owner.create_vault("Office", VaultKind::Shared).unwrap();
    let code = company_factor(&mut partner);
    partner.consent_to_company(anchor, &owner.identity().unwrap().ed25519, &code).unwrap();
    owner.grant_company_ownership(anchor, &partner.identity().unwrap(), "partner@example.org", "owner@example.org").unwrap();
    let payload = serde_json::json!({"accounts":[{
        "collections":[{"title":"Studio","items":[{"item":"sample"}]}],
        "items":[{"id":"sample","title":"Sample","credentials":[
            {"type":"basic-auth","userName":{"value":"user@example.org"},"password":{"value":"fixture"}}
        ]}]
    }]}).to_string();
    let preview = owner.preview_apple_destinations(&payload).unwrap();
    assert_eq!(preview[0].target, crate::AppleVaultTarget::Personal(Some(personal)));
    assert_eq!(owner.import_apple_exchange(&payload, None).unwrap().items_created, 1);
    assert_eq!(owner.list_items(personal).unwrap().len(), 1);
    assert_eq!(owner.list_members(personal).unwrap().len(), 1);
    assert_eq!(owner.list_vaults().unwrap().len(), 2);
}

#[test]
fn company_consent_is_exclusive_and_can_be_cancelled_before_approval() {
    let (_a, a) = fresh("a.db");
    let (_b, mut b) = fresh("b.db");
    let inviter = a.identity().unwrap();
    let first = uuid::Uuid::new_v4();
    let second = uuid::Uuid::new_v4();
    let code = company_factor(&mut b);
    b.consent_to_company(first, &inviter.ed25519, &code)
        .unwrap();
    assert!(
        b.consent_to_company(second, &inviter.ed25519, &code)
            .is_err()
    );
    b.cancel_company_consent(second).unwrap();
    assert!(b.create_vault("Pending", VaultKind::Shared).is_err());
    b.cancel_company_consent(first).unwrap();
    b.create_vault("Independent", VaultKind::Shared).unwrap();
}

#[test]
fn company_devices_share_future_vaults_without_pairing_the_other_owner() {
    let (_a, mut a) = fresh("a.db");
    let (_b, mut b) = fresh("b.db");
    let (_c, mut linked) = fresh("linked.db");
    let a_id = a.identity().unwrap();
    let b_id = b.identity().unwrap();
    let linked_id = linked.identity().unwrap();
    company_factor(&mut a);
    company_factor(&mut linked);
    let anchor = a.create_vault("Office", VaultKind::Shared).unwrap();
    let code = company_factor(&mut b);
    b.consent_to_company(anchor, &a_id.ed25519, &code).unwrap();
    a.grant_company_ownership(anchor, &b_id, "b@example.com", "a@example.com")
        .unwrap();
    a.mark_own_device(&linked_id, true).unwrap();
    linked.mark_own_device(&a_id, false).unwrap();
    a.enroll_own_device(&linked_id).unwrap();
    push(&a, anchor, &mut linked);
    let new_id = linked.create_vault("Warehouse", VaultKind::Shared).unwrap();
    assert!(
        linked
            .list_members(new_id)
            .unwrap()
            .iter()
            .any(|m| m.ed25519 == b_id.ed25519 && m.role == Role::CoOwner)
    );
    assert!(!linked.is_own_device(&b_id.ed25519).unwrap());
    assert!(linked.revoke(anchor, &b_id.ed25519).is_err());
    assert!(
        linked
            .set_member_role(anchor, &b_id.ed25519, Role::Editor)
            .is_err()
    );
    assert!(a.offer_vault_transfer(anchor, &b_id.ed25519).is_err());

    // A different owner can invite a third person even to the linked device's vault.
    push(&a, anchor, &mut b);
    push(&linked, new_id, &mut b);
    let (_d, mut third) = fresh("third.db");
    let third_id = third.identity().unwrap();
    let code = company_factor(&mut third);
    third.consent_to_company(anchor, &b_id.ed25519, &code).unwrap();
    b.grant_company_ownership(anchor, &third_id, "c@example.com", "b@example.com")
        .unwrap();
    for id in [anchor, new_id] {
        push(&b, id, &mut third);
        assert!(third.can_manage(id).unwrap());
    }
    assert!(!third.is_own_device(&linked_id.ed25519).unwrap());
}

#[test]
fn a_person_with_full_access_administers_every_shared_vault_now_and_later() {
    let (_a, mut alice) = fresh("alice.db");
    let (_b, mut bob) = fresh("bob.db");
    let (_c, carol) = fresh("carol.db");
    let personal = alice.ensure_personal_vault().unwrap();
    let carol_id = carol.identity().unwrap();

    // With no shared vault there is nothing to administer.
    assert!(alice.grant_full_access(&carol_id, "carol@example.com").is_err());
    assert!(!alice.has_full_access(&carol_id.ed25519).unwrap());

    let hotel = alice.create_vault("Hôtel", VaultKind::Shared).unwrap();
    let bar = alice.create_vault("Bar", VaultKind::Shared).unwrap();
    // Bob only reads the hotel: full access makes him an administrator there too.
    let bob_id = share(&mut alice, hotel, &mut bob, Role::ReadOnly);
    assert_eq!(alice.grant_full_access(&bob_id, "bob@example.com").unwrap(), 2);
    assert!(alice.has_full_access(&bob_id.ed25519).unwrap());
    assert_eq!(role_in(&alice, hotel, &bob_id.ed25519), Some((Role::Manager, false)));
    assert_eq!(role_in(&alice, bar, &bob_id.ed25519), Some((Role::Manager, false)));
    // Never the Personal vault.
    assert_eq!(role_in(&alice, personal, &bob_id.ed25519), None);

    // A vault made later is his at once, and he opens it after a sync.
    let spa = alice.create_vault("Spa", VaultKind::Shared).unwrap();
    alice.put_item(spa, secret_login()).unwrap();
    assert_eq!(role_in(&alice, spa, &bob_id.ed25519), Some((Role::Manager, false)));
    sync(&mut alice, &mut bob);
    assert!(bob.can_manage(spa).unwrap());
    assert_eq!(bob.list_items(spa).unwrap().len(), 1);
    assert!(bob.can_manage(bar).unwrap());

    // Lowered in one vault, he keeps the others but no longer receives the new ones.
    alice.set_member_role(bar, &bob_id.ed25519, Role::Editor).unwrap();
    assert!(!alice.has_full_access(&bob_id.ed25519).unwrap());
    let cave = alice.create_vault("Cave", VaultKind::Shared).unwrap();
    assert_eq!(role_in(&alice, cave, &bob_id.ed25519), None);
    assert_eq!(role_in(&alice, spa, &bob_id.ed25519), Some((Role::Manager, false)));

    // A name that is not an email is refused before anything is kept.
    assert!(alice.grant_full_access(&bob_id, "Bob").is_err());
    assert!(!alice.has_full_access(&bob_id.ed25519).unwrap());

    // Given again, he leaves a vault by himself: once Alice learns it, the next vault is not his.
    alice.grant_full_access(&bob_id, "bob@example.com").unwrap();
    sync(&mut alice, &mut bob);
    bob.revoke(bar, &bob_id.ed25519).unwrap();
    sync(&mut alice, &mut bob);
    assert!(!alice.has_full_access(&bob_id.ed25519).unwrap());
    let attic = alice.create_vault("Grenier", VaultKind::Shared).unwrap();
    assert_eq!(role_in(&alice, attic, &bob_id.ed25519), None);

    // Given again, then removed from one vault: the removal is not undone by the next vault.
    alice.grant_full_access(&bob_id, "bob@example.com").unwrap();
    assert_eq!(role_in(&alice, cave, &bob_id.ed25519), Some((Role::Manager, false)));
    alice.revoke(cave, &bob_id.ed25519).unwrap();
    assert!(!alice.has_full_access(&bob_id.ed25519).unwrap());
    let roof = alice.create_vault("Toit", VaultKind::Shared).unwrap();
    assert_eq!(role_in(&alice, roof, &bob_id.ed25519), None);
    assert_eq!(role_in(&alice, cave, &bob_id.ed25519), Some((Role::Manager, true)));
}

#[test]
fn the_security_score_keeps_one_value_a_day() {
    let (_dir, store) = fresh("score.db");
    assert!(store.security_score_history(30).unwrap().is_empty());
    store.record_security_score(20_000, 61).unwrap();
    store.record_security_score(20_001, 70).unwrap();
    store.record_security_score(20_001, 74).unwrap();
    store.record_security_score(20_003, 80).unwrap();
    assert_eq!(store.security_score_history(30).unwrap(), vec![(20_000, 61), (20_001, 74), (20_003, 80)]);
    assert_eq!(store.security_score_history(2).unwrap(), vec![(20_001, 74), (20_003, 80)]);
}
