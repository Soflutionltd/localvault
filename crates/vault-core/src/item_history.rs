//! The signed operation is the source of the timestamp and account. Only a fixed
//! vocabulary is added inside the encrypted payload. Old clients ignore it.
use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ItemOrigin {
    Desktop,
    Mobile,
    Browser,
    Agent,
    Cli,
    Import,
    System,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ItemAction {
    Created,
    Edited,
    PasswordChanged,
    PasskeyAdded,
    PasskeyRemoved,
    PasskeyUsed,
    AttachmentAdded,
    AttachmentRemoved,
    Favorited,
    Unfavorited,
    Archived,
    Unarchived,
    Deleted,
    Restored,
    Purged,
    Rekeyed,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ItemPlatform {
    Mac,
    Windows,
    Linux,
    Ios,
    Android,
    #[serde(other)]
    Unknown,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Stamp {
    origin: ItemOrigin,
    action: ItemAction,
    platform: ItemPlatform,
}

impl Stamp {
    pub(super) fn new(origin: ItemOrigin, action: ItemAction) -> Self {
        let platform = match std::env::consts::OS {
            "macos" => ItemPlatform::Mac,
            "windows" => ItemPlatform::Windows,
            "linux" => ItemPlatform::Linux,
            "ios" => ItemPlatform::Ios,
            "android" => ItemPlatform::Android,
            _ => ItemPlatform::Unknown,
        };
        Self {
            origin,
            action,
            platform,
        }
    }
}

#[derive(Serialize)]
pub(super) struct StampedItem<'a> {
    #[serde(flatten)]
    pub item: &'a Item,
    pub provenance: Stamp,
}

#[derive(Deserialize)]
struct Metadata {
    provenance: Option<Stamp>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ItemEvent {
    pub timestamp_ms: u64,
    pub own_account: bool,
    pub member: Option<String>,
    pub origin: ItemOrigin,
    pub action: ItemAction,
    pub platform: ItemPlatform,
}

struct OriginGuard<'a> {
    store: &'a mut Store,
    previous: Option<ItemOrigin>,
}

impl Drop for OriginGuard<'_> {
    fn drop(&mut self) {
        self.store.origin = self.previous;
    }
}

impl Store {
    /// Scope to this writer, including linked copies, without changing access rights.
    pub fn with_origin<T>(&mut self, origin: ItemOrigin, write: impl FnOnce(&mut Store) -> T) -> T {
        let previous = self.origin.replace(origin);
        let guard = OriginGuard {
            store: self,
            previous,
        };
        write(guard.store)
    }

    pub(super) fn write_origin(&self) -> ItemOrigin {
        self.origin.unwrap_or(match self.app {
            Some(AppKind::Desktop) => ItemOrigin::Desktop,
            Some(AppKind::Mobile) => ItemOrigin::Mobile,
            Some(AppKind::Browser) => ItemOrigin::Browser,
            Some(AppKind::Cli) => ItemOrigin::Cli,
            None => ItemOrigin::Unknown,
        })
    }

    /// The caller can only see the history of an accessible, non-purged item.
    /// No password, previous title, key material or field value is returned.
    pub fn item_history(&self, id: uuid::Uuid) -> Result<Vec<ItemEvent>> {
        let item = self.get_item_any(id)?;
        let vault = item.vault_id;
        self.role_of(vault)?;
        let own = self.own_devices()?;
        let members = self.list_members(vault)?;
        let mut stmt = self.conn.prepare(
            "SELECT op_id, vault_id, item_id, actor_ed25519, hlc_ts, hlc_counter, key_version, deleted, payload, signature
             FROM ops_log WHERE vault_id = ?1 AND item_id = ?2
             ORDER BY hlc_ts DESC, hlc_counter DESC, actor_ed25519 DESC, op_id DESC",
        )?;
        let rows = stmt.query_map(
            params![vault.as_bytes().as_slice(), id.as_bytes().as_slice()],
            op_from_row,
        )?;
        let mut history = Vec::new();
        for row in rows {
            let op = row?;
            verify(&op.actor, &op_message(&op), &op.signature)?;
            let stamp = match self.copy_dek(vault, op.key_version) {
                Ok(key) => {
                    let key = Zeroizing::new(key);
                    let (nonce, cipher) = split_payload(&op.payload)?;
                    let aad = item_aad(vault.as_bytes(), id.as_bytes(), op.key_version);
                    let plain = Zeroizing::new(aead_decrypt(&key, &nonce, &aad, cipher)?);
                    serde_json::from_slice::<Metadata>(&plain)
                        .map_err(|_| Error::Corrupt)?
                        .provenance
                }
                Err(Error::NoVaultKey) => None,
                Err(err) => return Err(err),
            };
            let own_account = own.contains(&op.actor);
            let member = members
                .iter()
                .find(|m| m.ed25519 == op.actor)
                .map(|m| m.label.trim())
                .filter(|name| !name.is_empty())
                .map(str::to_owned);
            history.push(ItemEvent {
                timestamp_ms: op.hlc.ts,
                own_account,
                member,
                origin: stamp.as_ref().map_or(ItemOrigin::Unknown, |s| s.origin),
                action: stamp.as_ref().map_or(ItemAction::Unknown, |s| s.action),
                platform: stamp.as_ref().map_or(ItemPlatform::Unknown, |s| s.platform),
            });
        }
        Ok(history)
    }
}
