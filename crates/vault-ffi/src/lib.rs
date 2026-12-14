mod index;

use std::path::PathBuf;
use std::sync::Arc;

use uuid::Uuid;
use vault_core::{
    ItemDraft, ItemKind, KdfParams, PasswordOptions, Role, Store, VaultKind, encode_public_key,
    generate_password, totp_now,
};
use vault_sync::{Node, NodeOptions};
use zeroize::Zeroizing;

use crate::index::{IndexEntry, write_index};

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum VaultError {
    #[error("{message}")]
    Message { message: String },
}

/// A new device joins as administrator of the account's protected vaults: only the desktop
/// app, with the account's two-factor code, may show the pairing code then.
const PAIR_FROM_DESKTOP: &str = "Ce compte administre un coffre protégé : appairez un nouvel appareil depuis l'app LocalVault sur ordinateur, avec votre code 2FA.";

/// The members of a protected vault change only from the desktop app, behind the account's
/// two-factor code and the person at the computer; this app asks for neither.
fn refuse_protected(store: &vault_core::Store, vault_id: uuid::Uuid) -> Result<(), VaultError> {
    if store.is_protected(vault_id)? {
        return Err(VaultError::Message {
            message: "Ce coffre est protégé : gérez ses membres depuis l'app LocalVault sur ordinateur.".into(),
        });
    }
    Ok(())
}

impl From<vault_core::Error> for VaultError {
    fn from(value: vault_core::Error) -> Self {
        Self::Message {
            message: value.to_string(),
        }
    }
}

impl From<vault_sync::SyncError> for VaultError {
    fn from(value: vault_sync::SyncError) -> Self {
        Self::Message {
            message: value.to_string(),
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct VaultSummary {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub role: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ItemSummary {
    pub id: String,
    pub title: String,
    pub username: String,
    pub urls: Vec<String>,
    pub has_totp: bool,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct MemberSummary {
    pub ed25519: String,
    pub role: String,
    pub label: String,
    pub removed: bool,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct RevealedItem {
    pub id: String,
    pub title: String,
    pub username: String,
    pub password: String,
    pub urls: Vec<String>,
    pub totp_code: Option<String>,
    pub totp_seconds: u64,
}

#[derive(uniffi::Object)]
pub struct VaultSession {
    runtime: tokio::runtime::Runtime,
    node: Node,
}

#[uniffi::export]
impl VaultSession {
    #[uniffi::constructor]
    pub fn new(
        path: String,
        password: String,
        device_name: String,
    ) -> Result<Arc<Self>, VaultError> {
        Self::open(path, password, device_name, &KdfParams::default())
    }

    pub fn list_vaults(&self) -> Result<Vec<VaultSummary>, VaultError> {
        let store = self.store()?;
        Ok(store
            .list_vaults()?
            .into_iter()
            .map(|vault| VaultSummary {
                id: vault.id.to_string(),
                name: vault.name,
                kind: vault.kind.as_str().into(),
                role: vault.role.as_str().into(),
            })
            .collect())
    }

    pub fn create_vault(&self, name: String, kind: String) -> Result<String, VaultError> {
        let mut store = self.store()?;
        let kind = VaultKind::parse(&kind).ok_or_else(|| VaultError::Message {
            message: "type de coffre inconnu".into(),
        })?;
        Ok(store.create_vault(&name, kind)?.to_string())
    }

    pub fn list_items(&self, vault_id: String) -> Result<Vec<ItemSummary>, VaultError> {
        let store = self.store()?;
        Ok(store
            .list_items(parse_uuid(&vault_id)?)?
            .into_iter()
            .map(|item| ItemSummary {
                id: item.id.to_string(),
                title: item.title,
                username: item.username,
                urls: item.urls,
                has_totp: item.totp_uri.is_some(),
            })
            .collect())
    }

    pub fn reveal_item(&self, item_id: String) -> Result<RevealedItem, VaultError> {
        let store = self.store()?;
        Ok(reveal(&store.get_item(parse_uuid(&item_id)?)?))
    }

    pub fn save_login(
        &self,
        vault_id: String,
        title: String,
        username: String,
        password: String,
        url: String,
        totp_uri: Option<String>,
    ) -> Result<String, VaultError> {
        let mut store = self.store()?;
        let saved = store.put_item(
            parse_uuid(&vault_id)?,
            ItemDraft {
                id: None,
                kind: ItemKind::Login,
                title,
                urls: if url.is_empty() {
                    Vec::new()
                } else {
                    vec![url]
                },
                username,
                password: Zeroizing::new(password),
                totp_uri: totp_uri.map(Zeroizing::new),
                notes: Zeroizing::new(String::new()),
                custom_fields: Vec::new(),
                tags: Vec::new(),
                favorite: false,
                attachments: Vec::new(),
                passkeys: Vec::new(),
            },
        )?;
        Ok(saved.id.to_string())
    }

    pub fn generate_password(&self, length: u16) -> Result<String, VaultError> {
        let options = PasswordOptions {
            length: usize::from(length),
            ..PasswordOptions::default()
        };
        Ok(generate_password(options)?)
    }

    pub fn totp_code(&self, item_id: String) -> Result<Option<String>, VaultError> {
        let store = self.store()?;
        let item = store.get_item(parse_uuid(&item_id)?)?;
        let Some(uri) = item.totp_uri.as_deref() else {
            return Ok(None);
        };
        Ok(Some(totp_now(uri)?.code))
    }

    pub fn identity_card(&self) -> Result<String, VaultError> {
        Ok(self.node.identity_card()?)
    }

    pub fn share_invite(
        &self,
        vault_id: String,
        card: String,
        label: String,
        role: String,
    ) -> Result<String, VaultError> {
        let role = Role::parse(&role).ok_or_else(|| VaultError::Message {
            message: "rôle inconnu".into(),
        })?;
        let vault_id = parse_uuid(&vault_id)?;
        refuse_protected(&*self.store()?, vault_id)?;
        Ok(self.node.share_invite(vault_id, &card, &label, role)?)
    }

    pub fn accept_share(&self, payload: String) -> Result<(), VaultError> {
        self.node.accept_share(&payload)?;
        Ok(())
    }

    pub fn list_members(&self, vault_id: String) -> Result<Vec<MemberSummary>, VaultError> {
        let store = self.store()?;
        Ok(store
            .list_members(parse_uuid(&vault_id)?)?
            .into_iter()
            .map(|member| MemberSummary {
                ed25519: encode_public_key(&member.ed25519),
                role: member.role.as_str().into(),
                label: member.label,
                removed: member.removed,
            })
            .collect())
    }

    pub fn revoke_member(&self, vault_id: String, ed25519: String) -> Result<(), VaultError> {
        let vault_id = parse_uuid(&vault_id)?;
        let mut store = self.store()?;
        refuse_protected(&store, vault_id)?;
        let key = vault_core::decode_public_key(&ed25519)?;
        store.revoke(vault_id, &key)?;
        Ok(())
    }

    pub fn pairing_payload(&self) -> Result<String, VaultError> {
        if self.store()?.administers_protected_vault()? {
            return Err(VaultError::Message {
                message: PAIR_FROM_DESKTOP.into(),
            });
        }
        Ok(self.node.pairing_payload()?)
    }

    pub fn accept_pairing(&self, payload: String) -> Result<(), VaultError> {
        self.node.accept_pairing(&payload)?;
        Ok(())
    }

    pub fn sync_now(&self) -> Result<u32, VaultError> {
        let node = self.node.clone();
        let reports = self.runtime.block_on(node.sync_now())?;
        Ok(u32::try_from(reports.len()).unwrap_or(u32::MAX))
    }

    pub fn write_autofill_index(&self, directory: String, key: Vec<u8>) -> Result<(), VaultError> {
        let store = self.store()?;
        let mut entries = Vec::new();
        for vault in store.list_vaults()? {
            for item in store.list_items(vault.id)? {
                let domain = item
                    .urls
                    .first()
                    .and_then(|url| vault_core_host(url))
                    .unwrap_or_default();
                entries.push(IndexEntry {
                    id: item.id.to_string(),
                    domain,
                    username: item.username,
                    password: item.password.to_string(),
                    totp_secret: item.totp_uri.as_ref().map(|uri| uri.to_string()),
                });
            }
        }
        write_index(PathBuf::from(directory).as_path(), &key, &entries)
    }

    pub fn import_csv(&self, vault_id: String, csv: String) -> Result<u64, VaultError> {
        let mut store = self.store()?;
        Ok(store.import_1password_csv(parse_uuid(&vault_id)?, &csv)?)
    }
}

impl VaultSession {
    fn open(
        path: String,
        password: String,
        device_name: String,
        params: &KdfParams,
    ) -> Result<Arc<Self>, VaultError> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|err| VaultError::Message {
                message: err.to_string(),
            })?;
        let password = Zeroizing::new(password);
        let file = PathBuf::from(&path);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent).map_err(|err| VaultError::Message {
                message: err.to_string(),
            })?;
        }
        let mut store = if file.exists() {
            Store::open(&file, &password)?
        } else {
            Store::create(&file, &password, params)?
        };
        let peer_db = file.with_file_name("peers.db");
        let mut options = NodeOptions::new(device_name, peer_db);
        options.auto_sync = false;
        store.set_app(vault_core::AppKind::Mobile);
        let node = runtime.block_on(Node::bind(store, options))?;
        Ok(Arc::new(Self { runtime, node }))
    }

    fn store(&self) -> Result<std::sync::MutexGuard<'_, Store>, VaultError> {
        self.node.store().lock().map_err(|_| VaultError::Message {
            message: "coffre occupé".into(),
        })
    }
}

fn reveal(item: &vault_core::Item) -> RevealedItem {
    let totp = item.totp_uri.as_ref().and_then(|uri| totp_now(uri).ok());
    RevealedItem {
        id: item.id.to_string(),
        title: item.title.clone(),
        username: item.username.clone(),
        password: item.password.to_string(),
        urls: item.urls.clone(),
        totp_code: totp.as_ref().map(|code| code.code.clone()),
        totp_seconds: totp.map(|code| code.seconds_remaining).unwrap_or(0),
    }
}

fn parse_uuid(value: &str) -> Result<Uuid, VaultError> {
    Uuid::parse_str(value).map_err(|_| VaultError::Message {
        message: "identifiant invalide".into(),
    })
}

fn vault_core_host(url: &str) -> Option<String> {
    let rest = url.split("://").nth(1).unwrap_or(url);
    let host = rest
        .split(['/', ':', '?'])
        .next()
        .unwrap_or("")
        .trim()
        .to_lowercase();
    if host.is_empty() { None } else { Some(host) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_roundtrip_hides_the_password() {
        let dir = tempfile::tempdir().unwrap();
        let key = [7u8; 32];
        let entries = vec![IndexEntry {
            id: "1".into(),
            domain: "github.com".into(),
            username: "ada".into(),
            password: "secret-value".into(),
            totp_secret: Some(
                "otpauth://totp/GitHub:ada?secret=JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP&issuer=GitHub"
                    .into(),
            ),
        }];
        write_index(dir.path(), &key, &entries).unwrap();
        let bytes = std::fs::read(dir.path().join("autofill.idx")).unwrap();
        assert!(
            !bytes
                .windows(b"secret-value".len())
                .any(|window| window == b"secret-value")
        );
        assert_eq!(index::read_index(&bytes, &key).unwrap(), entries);
        assert!(index::read_index(&bytes, &[9u8; 32]).is_err());
    }

    #[test]
    fn session_creates_reads_and_exports_without_the_production_kdf() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.db");
        let session = VaultSession::open(
            path.display().to_string(),
            "correct-horse".into(),
            "test".into(),
            &KdfParams::testing(),
        )
        .unwrap();
        let vault = session
            .create_vault("Personnel".into(), "personal".into())
            .unwrap();
        let item = session
            .save_login(
                vault,
                "GitHub".into(),
                "ada".into(),
                "secret-value".into(),
                "https://github.com/login".into(),
                None,
            )
            .unwrap();
        let revealed = session.reveal_item(item).unwrap();
        assert_eq!(revealed.password, "secret-value");
        let key = [3u8; 32];
        session
            .write_autofill_index(dir.path().display().to_string(), key.to_vec())
            .unwrap();
        let bytes = std::fs::read(dir.path().join("autofill.idx")).unwrap();
        let entries = index::read_index(&bytes, &key).unwrap();
        assert_eq!(entries[0].domain, "github.com");
        assert_eq!(entries[0].password, "secret-value");
    }
}

uniffi::setup_scaffolding!();
