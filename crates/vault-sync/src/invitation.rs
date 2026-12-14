//! Invitations sent as a file attached to an email.
//!
//! The person who invites makes a signed file holding a one-time token and how to reach their
//! device. The invited person opens it in LocalVault: their app reaches the inviter's device
//! with the token, the inviter is asked to accept, and only then is the vault key handed over,
//! through the same end-to-end encrypted sync as everything else. No server is involved.

use serde::{Deserialize, Serialize};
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
}

/// An invitation sent from this device.
#[derive(Clone, Debug)]
pub struct SentInvitation {
    pub token: String,
    pub vault_id: Uuid,
    pub email: String,
    pub role: Role,
    pub expires_unix: u64,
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
        "ce fichier n'est pas une invitation LocalVault valide".into(),
    ))
}

/// Reads an invitation file and checks it was signed by the device it names and is still valid.
pub fn parse_invitation(text: &str) -> Result<InvitationFile> {
    let file: InvitationFile = serde_json::from_str(text.trim()).map_err(|_| bad_file())?;
    if file.kind != INVITATION_KIND
        || !file.token.starts_with(INVITATION_TOKEN_PREFIX)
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
            "cette invitation a expiré : demandez-en une nouvelle".into(),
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
        let email = member_email(email).ok_or_else(|| {
            Error::Core(vault_core::Error::Message("adresse email invalide".into()))
        })?;
        let (identity, vault_name, endpoint_signature) = {
            let store = lock_store(&self.inner);
            store.check_invite(vault_id, role)?;
            let vault_name = store
                .member_vaults()?
                .into_iter()
                .find(|vault| vault.id == vault_id)
                .map(|vault| vault.name)
                .ok_or(Error::Core(vault_core::Error::VaultNotFound))?;
            let signature = store.sign_endpoint(&self.inner.device_name, &self.endpoint_id())?;
            (store.identity()?, vault_name, signature)
        };
        let token = format!("{INVITATION_TOKEN_PREFIX}{}", random_token()?);
        let expires = unix_now()?.saturating_add(INVITATION_TTL_SECS);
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
        lock_peers(&self.inner).add_sent_invitation(
            &token,
            &vault_id.to_string(),
            role.as_str(),
            &email,
            expires,
        )?;
        serde_json::to_string_pretty(&file).map_err(|_| Error::Protocol)
    }

    /// The invitations sent from this device that are still open, with who answered them.
    pub fn sent_invitations(&self) -> Result<Vec<SentInvitation>> {
        let now = unix_now()?;
        let mut list = Vec::new();
        for row in lock_peers(&self.inner).sent_invitations()? {
            if row.expires_unix < now {
                continue;
            }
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
                requested,
            });
        }
        Ok(list)
    }

    /// Lets in the person who opened the invitation: they join the vault with the invited
    /// role and receive it at their next sync, which starts right away.
    pub fn accept_invitation(&self, token: &str) -> Result<()> {
        let row = lock_peers(&self.inner)
            .sent_invitations()?
            .into_iter()
            .find(|row| row.token == token && row.state == "requested")
            .ok_or_else(|| {
                Error::Core(vault_core::Error::Message(
                    "personne n'a encore ouvert cette invitation".into(),
                ))
            })?;
        let vault_id = parse_vault(&row.vault_id)?;
        let role = parse_role(&row.role)?;
        let endpoint_id = row.req_endpoint_id.ok_or(Error::Protocol)?;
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
            store.invite(vault_id, &IdentityPublic { x25519, ed25519 }, role)?;
            store.set_member_label(vault_id, &ed25519, &row.email)?;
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
        let file = parse_invitation(text)?;
        if file.inviter_endpoint_id == self.endpoint_id() {
            return Err(Error::Core(vault_core::Error::Message(
                "vous ne pouvez pas ouvrir votre propre invitation".into(),
            )));
        }
        let vault_id = parse_vault(&file.vault_id)?;
        if lock_store(&self.inner)
            .member_vaults()?
            .iter()
            .any(|vault| vault.id == vault_id)
        {
            return Err(Error::Core(vault_core::Error::Message(
                "vous avez déjà accès à ce coffre".into(),
            )));
        }
        let x25519 = decode_public_key(&file.inviter_x25519).map_err(|_| bad_file())?;
        let ed25519 = decode_public_key(&file.inviter_ed25519).map_err(|_| bad_file())?;
        {
            let peers = lock_peers(&self.inner);
            peers.upsert(PeerUpsert {
                endpoint_id: &file.inviter_endpoint_id,
                device_name: &file.inviter_device_name,
                x25519: &x25519,
                ed25519: &ed25519,
                present_token: Some(&file.token),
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
            })?;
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
        let known: Vec<Uuid> = lock_store(&self.inner)
            .member_vaults()?
            .into_iter()
            .map(|vault| vault.id)
            .collect();
        let peers = lock_peers(&self.inner);
        let mut list = Vec::new();
        for row in peers.joined_invitations()? {
            let vault_id = parse_vault(&row.vault_id)?;
            if known.contains(&vault_id) {
                peers.delete_joined_invitation(&row.token)?;
                continue;
            }
            list.push(JoinedInvitation {
                vault_id,
                vault_name: row.vault_name,
                inviter_label: row.inviter_label,
                joined_unix: row.joined_unix,
            });
        }
        Ok(list)
    }
}
