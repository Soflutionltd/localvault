//! Invitations sent as a file attached to an email.
//!
//! The person who invites makes a signed file holding a one-time token and how to reach their
//! device. The invited person opens it in LocalVault: their app reaches the inviter's device
//! with the token, the inviter is asked to accept, and only then is the vault key handed over,
//! through the same end-to-end encrypted sync as everything else. No server is involved.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;
use vault_core::{
    IdentityPublic, Role, decode_public_key, decode_signature, encode_public_key,
    encode_signature, member_email, verify_endpoint, verify_signature,
};

use crate::error::{Error, Result};
use crate::peers::{JoinedInvitationRow, PeerUpsert};
use crate::{Node, build_endpoint_addr, lock_peers, lock_store, random_token, select_pairing_addrs, unix_now};

pub const INVITATION_KIND: &str = "localvault-invitation-1";
/// How long an invitation file can be opened.
pub const INVITATION_TTL_SECS: u64 = 7 * 24 * 3600;
/// Invitation tokens start with this, so they are never mistaken for a pairing token (which
/// would make the other device one of ours).
pub(crate) const INVITATION_TOKEN_PREFIX: &str = "inv-";
const COMPANY_PREFIX: &str = "inv-co.";

// Only a signed, challenge-bound response is a company request. The code and the
// authenticator secret never leave the invitee's account. This is a client assertion,
// not remote attestation of an unmodified application.
fn owner_response(token: &str, endpoint: &str, x: &[u8;32]) -> Vec<u8> {
    [b"localvault-company-join-v1\0".as_slice(), token.as_bytes(), b"\0", endpoint.as_bytes(), x].concat()
}

pub(crate) fn checked_token<'a>(token: &'a str, endpoint: &str, id: &IdentityPublic) -> Result<&'a str> {
    if !token.starts_with(COMPANY_PREFIX) { return Ok(token) }
    let (challenge, proof) = token.rsplit_once('.').ok_or(Error::Untrusted)?;
    if !challenge.starts_with(COMPANY_PREFIX) { return Err(Error::Untrusted) }
    let signature = decode_signature(proof).map_err(|_| Error::Untrusted)?;
    verify_signature(&id.ed25519, &owner_response(challenge, endpoint, &id.x25519), &signature)
        .map_err(|_| Error::Untrusted)?;
    Ok(challenge)
}

/// The content of an invitation file.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InvitationFile {
    pub kind: String,
    pub token: String,
    pub vault_id: String,
    pub vault_name: String,
    pub role: String,
    /// The invited person's email, as the inviter typed it.
    pub email: String,
    /// Who invites, as shown to the invited person.
    pub inviter_label: String,
    pub inviter_device_name: String,
    pub inviter_endpoint_id: String,
    pub inviter_x25519: String,
    pub inviter_ed25519: String,
    pub inviter_endpoint_signature: String,
    #[serde(default)]
    pub inviter_addrs: Vec<String>,
    pub expires_unix: u64,
    pub signature: String,
}

/// Someone who opened an invitation and waits for the inviter's answer.
#[derive(Clone, Debug)]
pub struct InvitationRequest {
    pub token: String,
    pub vault_id: Uuid,
    pub email: String,
    pub role: Role,
    pub device_name: String,
    pub requested_unix: u64,
    /// The code the device that opened the invitation shows: the inviter compares it with the
    /// invited person (call, message) before letting them in, since a forwarded email could
    /// have been opened by someone else.
    pub code: String,
}

/// An invitation sent from this device.
#[derive(Clone, Debug)]
pub struct SentInvitation {
    pub token: String,
    pub vault_id: Uuid,
    pub email: String,
    pub role: Role,
    pub expires_unix: u64,
    /// Once let in, the person administers every shared vault of the inviter.
    pub full_access: bool,
    /// Someone opened it and waits for an answer.
    pub requested: Option<InvitationRequest>,
}

/// An invitation this device opened, until its vault arrives.
#[derive(Clone, Debug)]
pub struct JoinedInvitation {
    pub vault_id: Uuid,
    pub vault_name: String,
    pub inviter_label: String,
    pub joined_unix: u64,
    /// The code to give the inviter if they ask for it.
    pub code: String,
}

/// A code that names the device asking to join, for two people to compare out loud: twelve
/// digits derived from its keys and its network identity, long enough that nobody can make
/// another device with the same code.
pub fn verification_code(ed25519: &[u8; 32], x25519: &[u8; 32], endpoint_id: &str) -> String {
    let digest = Sha256::new()
        .chain_update(b"localvault-invitation-code-v2")
        .chain_update(ed25519)
        .chain_update(x25519)
        .chain_update(endpoint_id.as_bytes())
        .finalize();
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&digest[..8]);
    let number = u64::from_be_bytes(bytes) % 1_000_000_000_000;
    let digits = format!("{number:012}");
    format!("{} {} {} {}", &digits[0..3], &digits[3..6], &digits[6..9], &digits[9..12])
}

fn invitation_message(file: &InvitationFile) -> Vec<u8> {
    let mut message = b"localvault-invitation-v1".to_vec();
    for field in [
        file.kind.as_str(),
        file.token.as_str(),
        file.vault_id.as_str(),
        file.vault_name.as_str(),
        file.role.as_str(),
        file.email.as_str(),
        file.inviter_label.as_str(),
        file.inviter_device_name.as_str(),
        file.inviter_endpoint_id.as_str(),
        file.inviter_x25519.as_str(),
        file.inviter_ed25519.as_str(),
        file.inviter_endpoint_signature.as_str(),
    ] {
        message.extend_from_slice(&(field.len() as u64).to_le_bytes());
        message.extend_from_slice(field.as_bytes());
    }
    message.extend_from_slice(&(file.inviter_addrs.len() as u64).to_le_bytes());
    for addr in &file.inviter_addrs {
        message.extend_from_slice(&(addr.len() as u64).to_le_bytes());
        message.extend_from_slice(addr.as_bytes());
    }
    message.extend_from_slice(&file.expires_unix.to_le_bytes());
    message
}

fn bad_file() -> Error {
    Error::Core(vault_core::Error::Message(
        "Ce fichier n'est pas une invitation LocalVault valide.".into(),
    ))
}

/// Reads an invitation file and checks it was signed by the device it names and is still valid.
pub fn parse_invitation(text: &str) -> Result<InvitationFile> {
    let file: InvitationFile = serde_json::from_str(text.trim()).map_err(|_| bad_file())?;
    if file.kind != INVITATION_KIND
        || !file.token.starts_with(INVITATION_TOKEN_PREFIX)
        || file.token.starts_with(COMPANY_PREFIX) != (file.role == "coowner")
        || file.inviter_endpoint_id.is_empty()
        || Uuid::parse_str(&file.vault_id).is_err()
        || Role::parse(&file.role).is_none_or(|role| role == Role::Admin)
    {
        return Err(bad_file());
    }
    let x25519 = decode_public_key(&file.inviter_x25519).map_err(|_| bad_file())?;
    let ed25519 = decode_public_key(&file.inviter_ed25519).map_err(|_| bad_file())?;
    let endpoint_signature =
        decode_signature(&file.inviter_endpoint_signature).map_err(|_| bad_file())?;
    verify_endpoint(
        &ed25519,
        &file.inviter_device_name,
        &file.inviter_endpoint_id,
        &x25519,
        &endpoint_signature,
    )
    .map_err(|_| bad_file())?;
    let signature = decode_signature(&file.signature).map_err(|_| bad_file())?;
    verify_signature(&ed25519, &invitation_message(&file), &signature).map_err(|_| bad_file())?;
    if file.expires_unix < unix_now()? {
        return Err(Error::Core(vault_core::Error::Message(
            "Cette invitation a expiré : demandez-en une nouvelle.".into(),
        )));
    }
    Ok(file)
}

fn parse_role(raw: &str) -> Result<Role> {
    Role::parse(raw).ok_or(Error::Protocol)
}

fn parse_vault(raw: &str) -> Result<Uuid> {
    Uuid::parse_str(raw).map_err(|_| Error::Protocol)
}

impl Node {
    /// Makes an invitation file for `email` to join the vault with `role`. Nothing is handed
    /// over until the person opens it and this device's owner accepts.
    pub fn create_invitation(
        &self,
        vault_id: Uuid,
        email: &str,
        role: Role,
        inviter_label: &str,
    ) -> Result<String> {
        self.make_invitation(vault_id, email, role, inviter_label, false, None)
    }

    /// Makes an invitation file for `email` to administer every shared vault this device
    /// owns, those made later included. The file names `vault_id`, one of them; the others
    /// are handed over when this device's owner accepts.
    pub fn create_full_access_invitation(
        &self,
        vault_id: Uuid,
        email: &str,
        inviter_label: &str,
    ) -> Result<String> {
        if !lock_store(&self.inner).full_access_vaults()?.contains(&vault_id) {
            return Err(Error::Core(vault_core::Error::Message(
                "Seul le propriétaire d'un coffre partagé donne accès à tous ses coffres.".into(),
            )));
        }
        self.make_invitation(vault_id, email, Role::Manager, inviter_label, true, None)
    }

    pub fn create_shared_invitation(
        &self, vault_id: Uuid, email: &str, role: Role, inviter_label: &str,
    ) -> Result<String> {
        if role == Role::CoOwner {
            if email.trim().eq_ignore_ascii_case(inviter_label.trim()) {
                return Err(Error::Core(vault_core::Error::Message("Invitez une autre personne.".into())));
            }
            let anchor = lock_store(&self.inner).company_invitation_anchor(vault_id)?;
            return self.make_invitation(anchor, email, role, inviter_label, true, None);
        }
        if role == Role::Manager {
            return self.create_full_access_invitation(vault_id, email, inviter_label);
        }
        if !role.is_limited() { return Err(Error::Protocol); }
        self.make_invitation(vault_id, email, role, inviter_label, true, None)
    }

    /// Rebuild the signed attachment without extending or widening a pending grant.
    pub fn reopen_invitation(
        &self, vault_id: Uuid, token: &str, inviter_label: &str,
    ) -> Result<String> {
        let pending = self.sent_invitations()?.into_iter().find(|row| {
            row.token == token && row.vault_id == vault_id && row.requested.is_none()
        }).ok_or_else(|| Error::Core(vault_core::Error::Message(
            "Cette invitation n’est plus en attente.".into(),
        )))?;
        self.make_invitation(vault_id, &pending.email, pending.role, inviter_label,
            pending.full_access, Some((token, pending.expires_unix)))
    }

    fn make_invitation(
        &self,
        vault_id: Uuid,
        email: &str,
        role: Role,
        inviter_label: &str,
        full_access: bool,
        retry: Option<(&str, u64)>,
    ) -> Result<String> {
        let email = member_email(email).ok_or_else(|| {
            Error::Core(vault_core::Error::Message("Adresse e-mail invalide.".into()))
        })?;
        let (identity, vault_name, endpoint_signature, selection) = {
            let store = lock_store(&self.inner);
            if role == Role::CoOwner {
                if !full_access || store.company_invitation_anchor(vault_id)? != vault_id {
                    return Err(Error::Protocol);
                }
            } else {
                store.check_invite(vault_id, role)?;
            }
            let vault_name = store
                .member_vaults()?
                .into_iter()
                .find(|vault| vault.id == vault_id)
                .map(|vault| vault.name)
                .ok_or(Error::Core(vault_core::Error::VaultNotFound))?;
            let signature = store.sign_endpoint(&self.inner.device_name, &self.endpoint_id())?;
            let selection = if full_access {
                let ids = store.full_access_vaults()?;
                if !ids.contains(&vault_id) { return Err(Error::Protocol); }
                if role.is_limited() {
                    Some(serde_json::to_string(&ids).map_err(|_| Error::Protocol)?)
                } else { None }
            } else { None };
            let name = if full_access { "Tous les coffres partagés".to_string() } else { vault_name };
            (store.identity()?, name, signature, selection)
        };
        let prefix = if role == Role::CoOwner { COMPANY_PREFIX } else { INVITATION_TOKEN_PREFIX };
        let (token, expires) = match retry {
            Some((token, expires)) if expires > unix_now()? => (token.to_owned(), expires),
            Some(_) => return Err(Error::Protocol),
            None => (format!("{prefix}{}", random_token()?),
                unix_now()?.saturating_add(INVITATION_TTL_SECS)),
        };
        let mut file = InvitationFile {
            kind: INVITATION_KIND.into(),
            token: token.clone(),
            vault_id: vault_id.to_string(),
            vault_name,
            role: role.as_str().into(),
            email: email.clone(),
            inviter_label: inviter_label.trim().to_string(),
            inviter_device_name: self.inner.device_name.clone(),
            inviter_endpoint_id: self.endpoint_id(),
            inviter_x25519: encode_public_key(&identity.x25519),
            inviter_ed25519: encode_public_key(&identity.ed25519),
            inviter_endpoint_signature: encode_signature(&endpoint_signature),
            inviter_addrs: select_pairing_addrs(&self.inner.endpoint.addr()),
            expires_unix: expires,
            signature: String::new(),
        };
        let signature = lock_store(&self.inner).sign_message(&invitation_message(&file))?;
        file.signature = encode_signature(&signature);
        if retry.is_some() {
            return serde_json::to_string_pretty(&file).map_err(|_| Error::Protocol);
        }
        lock_peers(&self.inner).add_sent_invitation(
            &token,
            &vault_id.to_string(),
            role.as_str(),
            &email,
            expires,
            // Older clients must never interpret a limited grant as an administrator.
            (full_access && matches!(role, Role::CoOwner | Role::Manager), selection.as_deref()),
        )?;
        serde_json::to_string_pretty(&file).map_err(|_| Error::Protocol)
    }

    /// The invitations sent from this device that are still open, with who answered them.
    pub fn sent_invitations(&self) -> Result<Vec<SentInvitation>> {
        let now = unix_now()?;
        let mut list = Vec::new();
        let peers = lock_peers(&self.inner);
        peers.purge_expired_invitations(now)?;
        for row in peers.sent_invitations()? {
            let vault_id = parse_vault(&row.vault_id)?;
            let role = parse_role(&row.role)?;
            let requested = if row.state == "requested" {
                Some(InvitationRequest {
                    token: row.token.clone(),
                    vault_id,
                    email: row.email.clone(),
                    role,
                    device_name: row.req_device_name.clone().unwrap_or_default(),
                    requested_unix: row.req_unix.unwrap_or(0),
                    code: match (
                        row.req_ed25519.clone().and_then(|raw| <[u8; 32]>::try_from(raw).ok()),
                        row.req_x25519.clone().and_then(|raw| <[u8; 32]>::try_from(raw).ok()),
                        row.req_endpoint_id.as_deref(),
                    ) {
                        (Some(ed25519), Some(x25519), Some(endpoint)) => {
                            verification_code(&ed25519, &x25519, endpoint)
                        }
                        _ => String::new(),
                    },
                })
            } else {
                None
            };
            list.push(SentInvitation {
                token: row.token,
                vault_id,
                email: row.email,
                role,
                expires_unix: row.expires_unix,
                full_access: row.full_access || row.selected_vaults.is_some(),
                requested,
            });
        }
        Ok(list)
    }

    /// Lets in the person who opened the invitation: they join the vault with the invited
    /// role and receive it at their next sync, which starts right away.
    pub fn accept_invitation(&self, token: &str) -> Result<()> {
        self.approve_invitation(token, None)
    }

    pub fn accept_company_invitation(&self, token: &str, inviter: &str) -> Result<()> {
        self.approve_invitation(token, Some(inviter))
    }

    fn approve_invitation(&self, token: &str, inviter: Option<&str>) -> Result<()> {
        let now = unix_now()?;
        let row = lock_peers(&self.inner)
            .sent_invitations()?
            .into_iter()
            .find(|row| row.token == token && row.state == "requested" && row.expires_unix >= now)
            .ok_or_else(|| {
                Error::Core(vault_core::Error::Message(
                    "Cette invitation n'attend pas de réponse : elle a expiré, ou personne ne l'a encore ouverte.".into(),
                ))
            })?;
        let vault_id = parse_vault(&row.vault_id)?;
        let role = parse_role(&row.role)?;
        let endpoint_id = row.req_endpoint_id.ok_or(Error::Protocol)?;
        if row.req_signature.is_none() {
            return Err(Error::Protocol);
        }
        let device_name = row.req_device_name.unwrap_or_default();
        let x25519: [u8; 32] = row
            .req_x25519
            .and_then(|raw| raw.try_into().ok())
            .ok_or(Error::Protocol)?;
        let ed25519: [u8; 32] = row
            .req_ed25519
            .and_then(|raw| raw.try_into().ok())
            .ok_or(Error::Protocol)?;
        let addrs: Vec<String> = row
            .req_addrs_json
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default();
        {
            let mut store = lock_store(&self.inner);
            if (role == Role::CoOwner) != inviter.is_some() { return Err(Error::Protocol) }
            if let Some(inviter) = inviter {
                if !row.full_access || row.selected_vaults.is_some() || !token.starts_with(COMPANY_PREFIX) {
                    return Err(Error::Protocol);
                }
                store.grant_company_ownership(vault_id, &IdentityPublic { x25519, ed25519 }, &row.email, inviter)?;
            } else if let Some(selected) = row.selected_vaults {
                let ids: Vec<Uuid> = serde_json::from_str(&selected).map_err(|_| Error::Protocol)?;
                if row.full_access || !ids.contains(&vault_id) { return Err(Error::Protocol); }
                store.grant_shared_selection(&ids, &IdentityPublic { x25519, ed25519 }, &row.email, role)?;
            } else {
                if row.full_access && (role != Role::Manager || !store.full_access_vaults()?.contains(&vault_id)) {
                    return Err(Error::Protocol);
                }
                match store.invite(vault_id, &IdentityPublic { x25519, ed25519 }, role) {
                    Ok(()) => {}
                    // A previous acceptance stopped halfway: the person is in, finish the rest.
                    Err(vault_core::Error::AlreadyMember)
                        if store
                            .list_members(vault_id)?
                            .iter()
                            .any(|member| member.ed25519 == ed25519 && !member.removed) => {}
                    Err(err) => return Err(err.into()),
                }
                store.set_member_label(vault_id, &ed25519, &row.email)?;
                if row.full_access {
                    store.grant_full_access(&IdentityPublic { x25519, ed25519 }, &row.email)?;
                }
            }
        }
        {
            let peers = lock_peers(&self.inner);
            peers.upsert(PeerUpsert {
                endpoint_id: &endpoint_id,
                device_name: &device_name,
                x25519: &x25519,
                ed25519: &ed25519,
                present_token: None,
                addrs: (!addrs.is_empty()).then_some(addrs.as_slice()),
                endpoint_signature: row.req_signature.as_deref(),
            })?;
            peers.delete_sent_invitation(token)?;
        }
        self.notify_local_change();
        if let Ok(addr) = build_endpoint_addr(&endpoint_id, &addrs) {
            let node = self.clone();
            self.inner.runtime.spawn(async move {
                let _ = node.sync_with(addr).await;
            });
        }
        Ok(())
    }

    /// Refuses or withdraws an invitation: its file can no longer be used.
    pub fn cancel_invitation(&self, token: &str) -> Result<()> {
        lock_peers(&self.inner).delete_sent_invitation(token)
    }

    /// Opens an invitation file on the invited person's device: their app starts asking the
    /// inviter's device to be let in, and keeps asking at each sync until it is.
    pub fn join_invitation(&self, text: &str) -> Result<InvitationFile> {
        self.join_checked(text, None)
    }

    pub fn join_company_invitation(&self, text: &str, code: &str) -> Result<InvitationFile> {
        self.join_checked(text, Some(code))
    }

    fn join_checked(&self, text: &str, code: Option<&str>) -> Result<InvitationFile> {
        let file = parse_invitation(text)?;
        if file.inviter_endpoint_id == self.endpoint_id() {
            return Err(Error::Core(vault_core::Error::Message(
                "Vous ne pouvez pas ouvrir votre propre invitation.".into(),
            )));
        }
        let vault_id = parse_vault(&file.vault_id)?;
        if (file.role == "coowner") != code.is_some() { return Err(Error::Protocol) }
        if code.is_none() && lock_store(&self.inner)
            .member_vaults()?
            .iter()
            .any(|vault| vault.id == vault_id)
        {
            return Err(Error::Core(vault_core::Error::Message(
                "Vous avez déjà accès à ce coffre.".into(),
            )));
        }
        if file.expires_unix < unix_now()? {
            return Err(Error::Core(vault_core::Error::Message(
                "Cette invitation a expiré : demandez-en une nouvelle.".into(),
            )));
        }
        let x25519 = decode_public_key(&file.inviter_x25519).map_err(|_| bad_file())?;
        let ed25519 = decode_public_key(&file.inviter_ed25519).map_err(|_| bad_file())?;
        let response = if let Some(code) = code {
            let mut store = lock_store(&self.inner);
            if store.is_own_device(&ed25519)? { return Err(Error::Untrusted) }
            let challenge = owner_response(&file.token, &self.endpoint_id(), &store.identity()?.x25519);
            let signature = encode_signature(&store.sign_message(&challenge)?);
            store.consent_to_company(vault_id, &ed25519, code)?;
            format!("{}.{signature}", file.token)
        } else { file.token.clone() };
        let persisted = (|| -> Result<()> {
            let peers = lock_peers(&self.inner);
            let tx = peers.begin_join()?;
            let added_peer = peers.get(&file.inviter_endpoint_id)?.is_none();
            peers.upsert(PeerUpsert {
                endpoint_id: &file.inviter_endpoint_id,
                device_name: &file.inviter_device_name,
                x25519: &x25519,
                ed25519: &ed25519,
                present_token: Some(&response),
                addrs: (!file.inviter_addrs.is_empty()).then_some(file.inviter_addrs.as_slice()),
                endpoint_signature: Some(&file.inviter_endpoint_signature),
            })?;
            peers.add_joined_invitation(&JoinedInvitationRow {
                token: file.token.clone(),
                inviter_endpoint_id: file.inviter_endpoint_id.clone(),
                vault_id: file.vault_id.clone(),
                vault_name: file.vault_name.clone(),
                inviter_label: file.inviter_label.clone(),
                joined_unix: unix_now()?,
                added_peer,
            })?;
            tx.commit().map_err(|err| Error::Db(err.to_string()))
        })();
        if let Err(err) = persisted {
            if code.is_some() {
                lock_store(&self.inner).cancel_company_consent(vault_id)?;
            }
            return Err(err);
        }
        if let Ok(addr) = build_endpoint_addr(&file.inviter_endpoint_id, &file.inviter_addrs) {
            let node = self.clone();
            self.inner.runtime.spawn(async move {
                let _ = node.sync_with(addr).await;
            });
        }
        self.request_sync();
        Ok(file)
    }

    /// The invitations this device opened whose vault has not arrived yet. Those that arrived
    /// are forgotten here.
    pub fn joined_invitations(&self) -> Result<Vec<JoinedInvitation>> {
        let known = lock_store(&self.inner).member_vaults()?;
        let me = lock_store(&self.inner).identity()?;
        let code = verification_code(&me.ed25519, &me.x25519, &self.endpoint_id());
        let now = unix_now()?;
        let mut list = Vec::new();
        let rows = lock_peers(&self.inner).joined_invitations()?;
        for row in rows {
            let vault_id = parse_vault(&row.vault_id)?;
            if known.iter().any(|v| v.id == vault_id && (!row.token.starts_with(COMPANY_PREFIX) || v.role == Role::CoOwner)) {
                lock_peers(&self.inner).delete_joined_invitation(&row.token)?;
                continue;
            }
            // The inviter had as long as the file was valid to answer: past that, give up.
            if now > row.joined_unix.saturating_add(INVITATION_TTL_SECS) {
                self.forget_joined_invitation(&row)?;
                continue;
            }
            list.push(JoinedInvitation {
                vault_id,
                vault_name: row.vault_name,
                inviter_label: row.inviter_label,
                joined_unix: row.joined_unix,
                code: code.clone(),
            });
        }
        Ok(list)
    }

    /// Gives up an invitation this device opened: it stops asking the inviter to be let in.
    pub fn cancel_joined_invitation(&self, vault_id: Uuid) -> Result<()> {
        // Let in meanwhile: the inviter's device now syncs this vault, keep it.
        let arrived = lock_store(&self.inner)
            .member_vaults()?
            .iter()
            .find(|vault| vault.id == vault_id)
            .map(|vault| vault.role);
        let rows = lock_peers(&self.inner).joined_invitations()?;
        for row in rows {
            if parse_vault(&row.vault_id)? != vault_id {
                continue;
            }
            if arrived.is_some_and(|role| !row.token.starts_with(COMPANY_PREFIX) || role == Role::CoOwner) {
                lock_peers(&self.inner).delete_joined_invitation(&row.token)?;
            } else {
                self.forget_joined_invitation(&row)?;
            }
        }
        Ok(())
    }

    fn forget_joined_invitation(&self, row: &JoinedInvitationRow) -> Result<()> {
        if row.token.starts_with(COMPANY_PREFIX) {
            lock_store(&self.inner).cancel_company_consent(parse_vault(&row.vault_id)?)?;
        }
        let peers = lock_peers(&self.inner);
        if row.added_peer {
            peers.remove_peer(&row.inviter_endpoint_id)?;
        } else if peers.present_token(&row.inviter_endpoint_id)?.is_some_and(|value|
            value == row.token || value.strip_prefix(&row.token).is_some_and(|suffix| suffix.starts_with('.'))) {
            peers.clear_present_token(&row.inviter_endpoint_id)?;
        }
        peers.delete_joined_invitation(&row.token)?;
        Ok(())
    }
}
