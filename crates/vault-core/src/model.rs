use serde::{Deserialize, Serialize};
use url::Url;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::error::Error;
use crate::hlc::Hlc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VaultKind {
    Personal,
    Shared,
    /// Imported on linked devices. Membership is explicit, never inherited from
    /// a company or a device's full-access list. Append for postcard compatibility.
    Imported,
}

impl VaultKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Personal => "personal",
            Self::Shared => "shared",
            Self::Imported => "imported",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "personal" => Some(Self::Personal),
            "shared" => Some(Self::Shared),
            "imported" => Some(Self::Imported),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Owner,
    Editor,
    ReadOnly,
    Autofill,
    /// Principal administrator: an owner that only another administrator can remove or demote.
    /// A vault with an active administrator is protected: only administrators sign its keys and
    /// memberships. Kept last so older builds, which cannot enforce that rule, refuse to sync it.
    Admin,
    /// Administrator of a protected vault: invites, re-roles and removes the members below it
    /// (edit, read-only, autofill), never the owner nor another administrator. Kept last for the
    /// same reason as `Admin`.
    Manager,
    /// Independent owner of a business account. Never a paired device.
    /// Appended for postcard compatibility. Old clients reject unknown roles.
    CoOwner,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Editor => "editor",
            Self::ReadOnly => "readonly",
            Self::Autofill => "autofill",
            Self::Admin => "admin",
            Self::Manager => "manager",
            Self::CoOwner => "coowner",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "owner" => Some(Self::Owner),
            "editor" => Some(Self::Editor),
            "readonly" => Some(Self::ReadOnly),
            "autofill" => Some(Self::Autofill),
            "admin" => Some(Self::Admin),
            "manager" => Some(Self::Manager),
            "coowner" => Some(Self::CoOwner),
            _ => None,
        }
    }

    pub fn can_write(self) -> bool {
        matches!(self, Self::Owner | Self::Editor | Self::Admin | Self::Manager | Self::CoOwner)
    }

    /// The roles an administrator of a protected vault may give, change or remove.
    pub fn is_limited(self) -> bool {
        matches!(self, Self::Editor | Self::ReadOnly | Self::Autofill)
    }

    /// Owner rights over the vault's items and, in a vault without administrator, its members.
    pub fn is_owner(self) -> bool {
        self == Self::Owner || self.is_principal()
    }

    pub fn is_principal(self) -> bool {
        matches!(self, Self::Admin | Self::CoOwner)
    }

    pub fn can_reveal_secret(self) -> bool {
        !matches!(self, Self::Autofill)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemKind {
    Login,
    SecureNote,
    Card,
    Identity,
    Api,
    Ssh,
    Server,
    Database,
    Wifi,
    Bank,
    License,
}

impl ItemKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Login => "login",
            Self::SecureNote => "securenote",
            Self::Card => "card",
            Self::Identity => "identity",
            Self::Api => "api",
            Self::Ssh => "ssh",
            Self::Server => "server",
            Self::Database => "database",
            Self::Wifi => "wifi",
            Self::Bank => "bank",
            Self::License => "license",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "login" => Some(Self::Login),
            "securenote" => Some(Self::SecureNote),
            "card" => Some(Self::Card),
            "identity" => Some(Self::Identity),
            "api" => Some(Self::Api),
            "ssh" => Some(Self::Ssh),
            "server" => Some(Self::Server),
            "database" => Some(Self::Database),
            "wifi" => Some(Self::Wifi),
            "bank" => Some(Self::Bank),
            "license" => Some(Self::License),
            _ => None,
        }
    }
}

pub const MAX_ATTACHMENT_BYTES: usize = 25 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub mime: String,
    pub size: u64,
    #[serde(serialize_with = "ser_secret", deserialize_with = "de_secret")]
    pub data_b64: Zeroizing<String>,
}

impl Attachment {
    pub fn from_bytes(
        name: impl Into<String>,
        mime: Option<String>,
        bytes: &[u8],
    ) -> crate::error::Result<Self> {
        if bytes.len() > MAX_ATTACHMENT_BYTES {
            return Err(Error::Message(format!(
                "pièce jointe trop volumineuse (max {} Mo)",
                MAX_ATTACHMENT_BYTES / (1024 * 1024)
            )));
        }
        let name = name.into();
        let clean_name = name.trim();
        let final_name = if clean_name.is_empty() {
            "fichier".to_string()
        } else {
            clean_name.to_string()
        };
        let final_mime = mime
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| guess_mime_from_name(&final_name).to_string());
        Ok(Self {
            id: crate::codec::random_uuid(),
            name: final_name,
            mime: final_mime,
            size: bytes.len() as u64,
            data_b64: Zeroizing::new(crate::codec::encode_base64(bytes)),
        })
    }

    pub fn decode_bytes(&self) -> crate::error::Result<Zeroizing<Vec<u8>>> {
        let bytes = crate::codec::decode_base64(&self.data_b64)?;
        Ok(Zeroizing::new(bytes))
    }
}

pub fn guess_mime_from_name(name: &str) -> &'static str {
    let lower = name.trim().to_ascii_lowercase();
    if lower.ends_with(".pdf") {
        "application/pdf"
    } else if lower.ends_with(".json") {
        "application/json"
    } else if lower.ends_with(".p12") || lower.ends_with(".pfx") {
        "application/x-pkcs12"
    } else if lower.ends_with(".p8") || lower.ends_with(".pem") || lower.ends_with(".key") || lower.ends_with(".crt") || lower.ends_with(".cer") {
        "application/x-pem-file"
    } else if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        "image/jpeg"
    } else if lower.ends_with(".zip") {
        "application/zip"
    } else if lower.ends_with(".txt") || lower.ends_with(".env") || lower.ends_with(".md") || lower.ends_with(".csv") || lower.ends_with(".yml") || lower.ends_with(".yaml") || lower.ends_with(".toml") || lower.ends_with(".xml") || lower.ends_with(".pub") || lower.ends_with(".lic") {
        "text/plain"
    } else {
        "application/octet-stream"
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomField {
    pub name: String,
    #[serde(serialize_with = "ser_secret", deserialize_with = "de_secret")]
    pub value: Zeroizing<String>,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub section: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Passkey {
    pub credential_id: String,
    pub rp_id: String,
    #[serde(default)]
    pub rp_name: String,
    #[serde(default)]
    pub user_name: String,
    #[serde(default)]
    pub user_display_name: String,
    #[serde(default)]
    pub user_handle_b64: String,
    #[serde(default, serialize_with = "ser_secret", deserialize_with = "de_secret")]
    pub private_key_pkcs8_b64: Zeroizing<String>,
    #[serde(default)]
    pub created_at_unix: Option<u64>,
    #[serde(default)]
    pub sign_count: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdentityPublic {
    pub ed25519: [u8; 32],
    pub x25519: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemDraft {
    pub id: Option<Uuid>,
    pub kind: ItemKind,
    pub title: String,
    pub urls: Vec<String>,
    pub username: String,
    #[serde(serialize_with = "ser_secret", deserialize_with = "de_secret")]
    pub password: Zeroizing<String>,
    #[serde(serialize_with = "ser_opt_secret", deserialize_with = "de_opt_secret")]
    pub totp_uri: Option<Zeroizing<String>>,
    #[serde(serialize_with = "ser_secret", deserialize_with = "de_secret")]
    pub notes: Zeroizing<String>,
    pub custom_fields: Vec<CustomField>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub passkeys: Vec<Passkey>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub id: Uuid,
    pub vault_id: Uuid,
    pub kind: ItemKind,
    pub title: String,
    pub urls: Vec<String>,
    pub username: String,
    #[serde(serialize_with = "ser_secret", deserialize_with = "de_secret")]
    pub password: Zeroizing<String>,
    #[serde(serialize_with = "ser_opt_secret", deserialize_with = "de_opt_secret")]
    pub totp_uri: Option<Zeroizing<String>>,
    #[serde(serialize_with = "ser_secret", deserialize_with = "de_secret")]
    pub notes: Zeroizing<String>,
    pub custom_fields: Vec<CustomField>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub passkeys: Vec<Passkey>,
    pub deleted: bool,
    #[serde(default)]
    pub deleted_at: Option<u64>,
    #[serde(default)]
    pub purged: bool,
    pub updated: Hlc,
    pub key_version: u32,
    /// Shared by the copies of one entry kept in several vaults: editing one copy here updates the
    /// others this device may write to. `None` for an entry that lives in a single vault.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_id: Option<Uuid>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultInfo {
    pub id: Uuid,
    pub kind: VaultKind,
    pub name: String,
    pub key_version: u32,
    pub role: Role,
    /// Empty when the vault has no icon; see [`VaultDetailsRecord::icon`].
    pub icon: String,
    pub description: String,
    pub access: VaultAccess,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Watermark {
    pub vault_id: Uuid,
    pub actor: [u8; 32],
    pub ts: u64,
    pub counter: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultRecord {
    pub id: Uuid,
    pub kind: VaultKind,
    pub name: String,
    pub key_version: u32,
    pub creator_ed25519: [u8; 32],
    pub signer_ed25519: [u8; 32],
    #[serde(with = "bytes64")]
    pub signature: [u8; 64],
}

pub fn vault_message(record: &VaultRecord) -> Vec<u8> {
    let mut msg = Vec::new();
    msg.extend_from_slice(b"localvault-vault-v1");
    msg.extend_from_slice(record.id.as_bytes());
    msg.extend_from_slice(record.kind.as_str().as_bytes());
    msg.extend_from_slice(&(record.name.len() as u32).to_be_bytes());
    msg.extend_from_slice(record.name.as_bytes());
    msg.extend_from_slice(&record.key_version.to_be_bytes());
    msg.extend_from_slice(&record.creator_ed25519);
    msg
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberRecord {
    pub vault_id: Uuid,
    pub x25519: [u8; 32],
    pub ed25519: [u8; 32],
    pub role: Role,
    pub removed: bool,
    pub removal_ts: u64,
    pub removal_counter: u32,
    pub signer_ed25519: [u8; 32],
    #[serde(with = "bytes64")]
    pub signature: [u8; 64],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WrappedKeyRecord {
    pub vault_id: Uuid,
    pub key_version: u32,
    pub member_x25519: [u8; 32],
    pub ephemeral_pub: [u8; 32],
    pub nonce: [u8; 24],
    pub ciphertext: Vec<u8>,
    pub signer_ed25519: [u8; 32],
    #[serde(with = "bytes64")]
    pub signature: [u8; 64],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedOp {
    pub op_id: Uuid,
    pub vault_id: Uuid,
    pub item_id: Uuid,
    pub actor: [u8; 32],
    pub hlc: Hlc,
    pub key_version: u32,
    pub deleted: bool,
    pub payload: Vec<u8>,
    #[serde(with = "bytes64")]
    pub signature: [u8; 64],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberLabel {
    pub vault_id: Uuid,
    pub ed25519: [u8; 32],
    pub label: String,
    pub signer_ed25519: [u8; 32],
    #[serde(with = "bytes64")]
    pub signature: [u8; 64],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberInfo {
    pub ed25519: [u8; 32],
    pub role: Role,
    pub label: String,
    pub removed: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncBundle {
    pub vaults: Vec<VaultRecord>,
    pub members: Vec<MemberRecord>,
    pub wrapped_keys: Vec<WrappedKeyRecord>,
    pub ops: Vec<SignedOp>,
    #[serde(default)]
    pub labels: Vec<MemberLabel>,
    #[serde(default)]
    pub transfers: Vec<TransferRecord>,
    /// Older builds decode the frame up to here and ignore what follows.
    #[serde(default)]
    pub account_guard: Option<AccountGuardRecord>,
    /// After `account_guard` on purpose: builds without vault details stop reading before it.
    #[serde(default)]
    pub vault_details: Vec<VaultDetailsRecord>,
}

/// A vault's shown name, icon and description, set by one of its managers after creation. The
/// most recent change wins; the name signed at creation stays the fallback.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultDetailsRecord {
    pub vault_id: Uuid,
    pub name: String,
    /// Empty, `fluent:<name>` for one of the app's icons, or a small `data:image/...` picture.
    pub icon: String,
    pub description: String,
    /// Which apps may open the vault, decided by its managers for every member.
    #[serde(default)]
    pub access: VaultAccess,
    pub updated_at: u64,
    pub signer_ed25519: [u8; 32],
    #[serde(with = "bytes64")]
    pub signature: [u8; 64],
}

/// The kinds of app a vault can be opened in. Browser extensions and AI agents reach the vault
/// through the desktop app, which checks their own setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AppKind {
    Desktop,
    Mobile,
    Browser,
    Cli,
}

/// What AI agents may do in a vault.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentAccess {
    None = 0,
    Read = 1,
    #[default]
    Write = 2,
}

impl AgentAccess {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Read => "read",
            Self::Write => "write",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "none" => Some(Self::None),
            "read" => Some(Self::Read),
            "write" => Some(Self::Write),
            _ => None,
        }
    }
}

/// Which apps may open a vault. Everything is open until a manager closes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultAccess {
    pub desktop: bool,
    pub mobile: bool,
    pub browser: bool,
    pub cli: bool,
    pub agents: AgentAccess,
}

impl Default for VaultAccess {
    fn default() -> Self {
        Self {
            desktop: true,
            mobile: true,
            browser: true,
            cli: true,
            agents: AgentAccess::Write,
        }
    }
}

impl VaultAccess {
    pub fn allows(&self, app: AppKind) -> bool {
        match app {
            AppKind::Desktop => self.desktop,
            AppKind::Mobile => self.mobile,
            AppKind::Browser => self.browser,
            AppKind::Cli => self.cli,
        }
    }
}

pub const VAULT_NAME_MAX_CHARS: usize = 80;
pub const VAULT_DESCRIPTION_MAX_CHARS: usize = 500;
/// A picture of about 20 KB, base64 included.
pub const VAULT_ICON_MAX_BYTES: usize = 40_000;

pub fn vault_details_message(record: &VaultDetailsRecord) -> Vec<u8> {
    let mut msg = Vec::new();
    msg.extend_from_slice(b"localvault-vault-details-v1");
    msg.extend_from_slice(record.vault_id.as_bytes());
    for part in [&record.name, &record.icon, &record.description] {
        let length = u32::try_from(part.len()).unwrap_or(u32::MAX);
        msg.extend_from_slice(&length.to_be_bytes());
        msg.extend_from_slice(part.as_bytes());
    }
    let access = &record.access;
    msg.extend_from_slice(&[
        u8::from(access.desktop),
        u8::from(access.mobile),
        u8::from(access.browser),
        u8::from(access.cli),
        access.agents as u8,
    ]);
    msg.extend_from_slice(&record.updated_at.to_be_bytes());
    msg.extend_from_slice(&record.signer_ed25519);
    msg
}

/// Whether the name, icon and description are within what every device accepts.
pub fn vault_details_valid(name: &str, icon: &str, description: &str) -> bool {
    let name_chars = name.chars().count();
    let icon_ok = icon.is_empty()
        || icon.strip_prefix("fluent:").is_some_and(|slug| {
            !slug.is_empty()
                && slug.len() <= 48
                && slug.chars().all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
        })
        || (icon.len() <= VAULT_ICON_MAX_BYTES
            && ["data:image/webp;base64,", "data:image/png;base64,", "data:image/jpeg;base64,"]
                .iter()
                .any(|prefix| {
                    icon.strip_prefix(prefix).is_some_and(|data| {
                        !data.is_empty()
                            && data.chars().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '/' | '='))
                    })
                }));
    name == name.trim()
        && name_chars > 0
        && name_chars <= VAULT_NAME_MAX_CHARS
        && !name.chars().any(char::is_control)
        && description.chars().count() <= VAULT_DESCRIPTION_MAX_CHARS
        && icon_ok
}

/// The account's two-factor secret, sealed for one of the same person's devices, so one code
/// works on all of them. `enabled` false carries a removal; the most recent change wins.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountGuardRecord {
    pub recipient_x25519: [u8; 32],
    pub updated_at: u64,
    pub enabled: bool,
    pub ephemeral_pub: [u8; 32],
    pub nonce: [u8; 24],
    pub ciphertext: Vec<u8>,
    pub signer_ed25519: [u8; 32],
    #[serde(with = "bytes64")]
    pub signature: [u8; 64],
}

pub fn account_guard_message(record: &AccountGuardRecord) -> Vec<u8> {
    let mut msg = Vec::new();
    msg.extend_from_slice(b"localvault-account-guard-v1");
    msg.extend_from_slice(&record.recipient_x25519);
    msg.extend_from_slice(&record.updated_at.to_be_bytes());
    msg.push(u8::from(record.enabled));
    msg.extend_from_slice(&record.ephemeral_pub);
    msg.extend_from_slice(&record.nonce);
    msg.extend_from_slice(&(record.ciphertext.len() as u64).to_be_bytes());
    msg.extend_from_slice(&record.ciphertext);
    msg.extend_from_slice(&record.signer_ed25519);
    msg
}

/// The frame as sent by builds with the shared two-factor secret but without vault details.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuardSyncBundle {
    pub vaults: Vec<VaultRecord>,
    pub members: Vec<MemberRecord>,
    pub wrapped_keys: Vec<WrappedKeyRecord>,
    pub ops: Vec<SignedOp>,
    #[serde(default)]
    pub labels: Vec<MemberLabel>,
    #[serde(default)]
    pub transfers: Vec<TransferRecord>,
    #[serde(default)]
    pub account_guard: Option<AccountGuardRecord>,
}

impl From<GuardSyncBundle> for SyncBundle {
    fn from(older: GuardSyncBundle) -> Self {
        Self {
            vaults: older.vaults,
            members: older.members,
            wrapped_keys: older.wrapped_keys,
            ops: older.ops,
            labels: older.labels,
            transfers: older.transfers,
            account_guard: older.account_guard,
            vault_details: Vec::new(),
        }
    }
}

/// The frame as sent by builds with vault transfers but without the shared two-factor secret.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransfersSyncBundle {
    pub vaults: Vec<VaultRecord>,
    pub members: Vec<MemberRecord>,
    pub wrapped_keys: Vec<WrappedKeyRecord>,
    pub ops: Vec<SignedOp>,
    #[serde(default)]
    pub labels: Vec<MemberLabel>,
    #[serde(default)]
    pub transfers: Vec<TransferRecord>,
}

impl From<TransfersSyncBundle> for SyncBundle {
    fn from(older: TransfersSyncBundle) -> Self {
        Self {
            vaults: older.vaults,
            members: older.members,
            wrapped_keys: older.wrapped_keys,
            ops: older.ops,
            labels: older.labels,
            transfers: older.transfers,
            account_guard: None,
            vault_details: Vec::new(),
        }
    }
}

/// The same frame as sent by builds without vault transfers.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacySyncBundle {
    pub vaults: Vec<VaultRecord>,
    pub members: Vec<MemberRecord>,
    pub wrapped_keys: Vec<WrappedKeyRecord>,
    pub ops: Vec<SignedOp>,
    #[serde(default)]
    pub labels: Vec<MemberLabel>,
}

impl From<LegacySyncBundle> for SyncBundle {
    fn from(legacy: LegacySyncBundle) -> Self {
        Self {
            vaults: legacy.vaults,
            members: legacy.members,
            wrapped_keys: legacy.wrapped_keys,
            ops: legacy.ops,
            labels: legacy.labels,
            transfers: Vec::new(),
            account_guard: None,
            vault_details: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransferState {
    /// Signed by the administrator handing the vault over.
    Offered,
    /// Signed by the recipient.
    Accepted,
    /// Signed by the recipient.
    Declined,
    /// Signed by the sender or another administrator before the hand-over.
    Cancelled,
    /// Signed by the sender once the vault is handed over.
    Done,
}

impl TransferState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Offered => "offered",
            Self::Accepted => "accepted",
            Self::Declined => "declined",
            Self::Cancelled => "cancelled",
            Self::Done => "done",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "offered" => Some(Self::Offered),
            "accepted" => Some(Self::Accepted),
            "declined" => Some(Self::Declined),
            "cancelled" => Some(Self::Cancelled),
            "done" => Some(Self::Done),
            _ => None,
        }
    }

    /// States only move forward: an answer replaces the offer, an outcome replaces both.
    pub fn rank(self) -> u8 {
        match self {
            Self::Offered => 0,
            Self::Accepted => 1,
            Self::Declined | Self::Cancelled | Self::Done => 2,
        }
    }
}

/// Hand-over of a vault from one administrator to another member, in steps signed by each side.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferRecord {
    pub transfer_id: Uuid,
    pub vault_id: Uuid,
    pub from_ed25519: [u8; 32],
    pub to_ed25519: [u8; 32],
    /// Sender's clock, in milliseconds; the hand-over waits a full delay after it.
    pub offered_at: u64,
    pub state: TransferState,
    pub signer_ed25519: [u8; 32],
    #[serde(with = "bytes64")]
    pub signature: [u8; 64],
}

/// A transfer waits this long after the offer, so the sender can still cancel it.
pub const TRANSFER_DELAY_MS: u64 = 24 * 60 * 60 * 1000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VaultTransfer {
    pub transfer_id: Uuid,
    pub vault_id: Uuid,
    pub vault_name: String,
    pub from_ed25519: [u8; 32],
    pub to_ed25519: [u8; 32],
    pub offered_at: u64,
    /// Earliest moment the sender's device hands the vault over, once accepted.
    pub due_at: u64,
    pub state: TransferState,
}

pub fn transfer_message(record: &TransferRecord) -> Vec<u8> {
    let mut msg = Vec::new();
    msg.extend_from_slice(b"localvault-transfer-v1");
    msg.extend_from_slice(record.transfer_id.as_bytes());
    msg.extend_from_slice(record.vault_id.as_bytes());
    msg.extend_from_slice(&record.from_ed25519);
    msg.extend_from_slice(&record.to_ed25519);
    msg.extend_from_slice(&record.offered_at.to_be_bytes());
    msg.extend_from_slice(record.state.as_str().as_bytes());
    msg
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflict {
    pub item_id: Uuid,
    pub winner: Hlc,
    pub loser: Hlc,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplyReport {
    pub applied_ops: u64,
    pub conflicts: Vec<Conflict>,
}

pub fn endpoint_message(
    device_name: &str,
    endpoint_id: &str,
    x25519: &[u8; 32],
    ed25519: &[u8; 32],
) -> Vec<u8> {
    let mut msg = Vec::new();
    msg.extend_from_slice(b"localvault-endpoint-v1");
    push_str(&mut msg, device_name);
    push_str(&mut msg, endpoint_id);
    msg.extend_from_slice(x25519);
    msg.extend_from_slice(ed25519);
    msg
}

fn push_str(msg: &mut Vec<u8>, value: &str) {
    let length = u32::try_from(value.len()).unwrap_or(u32::MAX);
    msg.extend_from_slice(&length.to_be_bytes());
    msg.extend_from_slice(value.as_bytes());
}

pub fn label_message(record: &MemberLabel) -> Vec<u8> {
    let mut msg = Vec::new();
    msg.extend_from_slice(b"localvault-label-v1");
    msg.extend_from_slice(record.vault_id.as_bytes());
    msg.extend_from_slice(&record.ed25519);
    let length = u32::try_from(record.label.len()).unwrap_or(u32::MAX);
    msg.extend_from_slice(&length.to_be_bytes());
    msg.extend_from_slice(record.label.as_bytes());
    msg
}

pub fn member_email(value: &str) -> Option<String> {
    let label = value.trim().to_lowercase();
    let (name, domain) = label.split_once('@')?;
    if name.is_empty()
        || label.len() > 200
        || label.contains(char::is_whitespace)
        || !domain.contains('.')
        || domain.starts_with('.')
        || domain.ends_with('.')
        || domain.contains('@')
    {
        return None;
    }
    Some(label)
}

pub fn member_message(record: &MemberRecord) -> Vec<u8> {
    let mut msg = Vec::new();
    msg.extend_from_slice(b"localvault-member-v1");
    msg.extend_from_slice(record.vault_id.as_bytes());
    msg.extend_from_slice(&record.x25519);
    msg.extend_from_slice(&record.ed25519);
    msg.extend_from_slice(record.role.as_str().as_bytes());
    msg.push(u8::from(record.removed));
    msg.extend_from_slice(&record.removal_ts.to_be_bytes());
    msg.extend_from_slice(&record.removal_counter.to_be_bytes());
    msg
}

pub fn wrap_message(record: &WrappedKeyRecord) -> Vec<u8> {
    let mut msg = Vec::new();
    msg.extend_from_slice(b"localvault-wrap-v1");
    msg.extend_from_slice(record.vault_id.as_bytes());
    msg.extend_from_slice(&record.key_version.to_be_bytes());
    msg.extend_from_slice(&record.member_x25519);
    msg.extend_from_slice(&record.ephemeral_pub);
    msg.extend_from_slice(&record.nonce);
    msg.extend_from_slice(&record.ciphertext);
    msg
}

pub fn op_message(op: &SignedOp) -> Vec<u8> {
    let mut msg = Vec::new();
    msg.extend_from_slice(b"localvault-op-v1");
    msg.extend_from_slice(op.op_id.as_bytes());
    msg.extend_from_slice(op.vault_id.as_bytes());
    msg.extend_from_slice(op.item_id.as_bytes());
    msg.extend_from_slice(&op.actor);
    msg.extend_from_slice(&op.hlc.ts.to_be_bytes());
    msg.extend_from_slice(&op.hlc.counter.to_be_bytes());
    msg.extend_from_slice(&op.hlc.actor);
    msg.extend_from_slice(&op.key_version.to_be_bytes());
    msg.push(u8::from(op.deleted));
    msg.extend_from_slice(&op.payload);
    msg
}

pub fn normalize_host(input: &str) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    let url = Url::parse(&with_scheme).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    if host.is_empty() {
        None
    } else {
        Some(host.to_string())
    }
}

const MULTI_PART_SUFFIXES: &[&str] = &[
    "co.uk", "org.uk", "ac.uk", "gov.uk", "com.au", "net.au", "co.nz", "co.jp", "ne.jp",
    "or.jp", "com.br", "com.mx", "com.cn", "com.tw", "com.hk", "com.sg", "co.kr", "co.in",
    "co.za", "com.tr", "com.ar", "gouv.fr", "asso.fr",
];

const MULTI_TENANT_PLATFORMS: &[&str] = &[
    "github.io",
    "gitlab.io",
    "pages.dev",
    "workers.dev",
    "vercel.app",
    "netlify.app",
    "herokuapp.com",
    "appspot.com",
    "firebaseapp.com",
    "web.app",
    "azurewebsites.net",
    "cloudfront.net",
    "amazonaws.com",
    "blogspot.com",
    "wordpress.com",
    "tumblr.com",
    "myshopify.com",
    "wixsite.com",
    "notion.site",
    "fly.dev",
    "onrender.com",
    "railway.app",
    "supabase.co",
];

const EQUIVALENT_DOMAIN_GROUPS: &[&[&str]] = &[
    &["facebook.com", "fb.com", "messenger.com", "meta.com", "workplace.com"],
    &[
        "google.com",
        "google.fr",
        "google.co.uk",
        "google.de",
        "google.es",
        "google.it",
        "google.ca",
        "google.be",
        "google.ch",
        "gmail.com",
        "youtube.com",
        "android.com",
    ],
    &["apple.com", "icloud.com", "me.com", "mac.com"],
    &[
        "microsoft.com",
        "live.com",
        "outlook.com",
        "hotmail.com",
        "hotmail.fr",
        "msn.com",
        "office.com",
        "office365.com",
        "microsoftonline.com",
        "xbox.com",
        "skype.com",
    ],
    &[
        "amazon.com",
        "amazon.fr",
        "amazon.co.uk",
        "amazon.de",
        "amazon.es",
        "amazon.it",
        "amazon.ca",
        "amazon.co.jp",
        "audible.com",
        "audible.fr",
        "primevideo.com",
    ],
    &["x.com", "twitter.com"],
    &["paypal.com", "paypal.fr", "paypal.me"],
    &["yahoo.com", "yahoo.fr", "ymail.com"],
    &["proton.me", "protonmail.com", "protonmail.ch"],
    &["ebay.com", "ebay.fr", "ebay.co.uk", "ebay.de"],
];

fn registrable_domain(host: &str) -> Option<&str> {
    if host == "localhost"
        || host.parse::<std::net::IpAddr>().is_ok()
        || !host.contains('.')
    {
        return None;
    }
    if MULTI_TENANT_PLATFORMS
        .iter()
        .any(|p| host == *p || host.ends_with(&format!(".{p}")))
    {
        return None;
    }
    let labels: Vec<&str> = host.split('.').collect();
    let keep = if MULTI_PART_SUFFIXES
        .iter()
        .any(|s| host.ends_with(&format!(".{s}")))
    {
        3
    } else {
        2
    };
    if labels.len() < keep {
        return Some(host);
    }
    let start = labels[..labels.len() - keep]
        .iter()
        .map(|l| l.len() + 1)
        .sum::<usize>();
    Some(&host[start..])
}

fn domains_equivalent(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    EQUIVALENT_DOMAIN_GROUPS
        .iter()
        .any(|group| group.contains(&a) && group.contains(&b))
}

pub const STRICT_HOST_MATCH_KIND: &str = "strict_host_match";
pub const AUTOFILL_RULE_KIND: &str = "autofill_rule";
pub const SSO_PROVIDER_KIND: &str = "sso_provider";

impl Item {
    /// True when the parts a linked copy carries over (kind, title, addresses, username,
    /// password, 2FA, notes and custom fields) are the same in both entries.
    pub fn same_linked_content(&self, other: &Item) -> bool {
        self.kind == other.kind
            && self.title == other.title
            && self.urls == other.urls
            && self.username == other.username
            && *self.password == *other.password
            && self.totp_uri.as_ref().map(|uri| uri.as_str()) == other.totp_uri.as_ref().map(|uri| uri.as_str())
            && *self.notes == *other.notes
            && self.custom_fields == other.custom_fields
    }

    /// Copies the linked parts of `source` into this entry, keeping what belongs to its own vault.
    pub fn take_linked_content(&mut self, source: &Item) {
        self.kind = source.kind;
        self.title = source.title.clone();
        self.urls = source.urls.clone();
        self.username = source.username.clone();
        self.password = source.password.clone();
        self.totp_uri = source.totp_uri.clone();
        self.notes = source.notes.clone();
        self.custom_fields = source.custom_fields.clone();
    }

    pub fn uses_strict_host_match(&self) -> bool {
        self.custom_fields.iter().any(|field| {
            (field.kind == STRICT_HOST_MATCH_KIND
                && matches!(
                    field.value.trim().to_ascii_lowercase().as_str(),
                    "true" | "1" | "yes" | "oui"
                ))
                || (field.kind == AUTOFILL_RULE_KIND
                    && field.value.trim().eq_ignore_ascii_case("exact"))
        })
    }

    /// Returns `"never"`, `"exact"`, or `"default"` for a given URL (or globally if no URL-specific rule exists).
    pub fn autofill_rule_for_url(&self, url: &str) -> &'static str {
        let trimmed = url.trim();
        let target_host = normalize_host(trimmed);
        // Check URL-specific rule first (field.name stores the URL or host).
        for field in &self.custom_fields {
            if field.kind != AUTOFILL_RULE_KIND {
                continue;
            }
            let fname = field.name.trim();
            if fname.is_empty() {
                continue;
            }
            let matched = fname.eq_ignore_ascii_case(trimmed)
                || target_host
                    .as_deref()
                    .and_then(|h| normalize_host(fname).map(|fh| fh == h))
                    .unwrap_or(false);
            if matched {
                return match field.value.trim().to_ascii_lowercase().as_str() {
                    "never" => "never",
                    "exact" => "exact",
                    _ => "default",
                };
            }
        }
        // Fallback to global item-level rule (field.name empty or generic).
        for field in &self.custom_fields {
            if field.kind != AUTOFILL_RULE_KIND {
                continue;
            }
            if field.name.trim().is_empty() || field.name.trim().eq_ignore_ascii_case("all") {
                return match field.value.trim().to_ascii_lowercase().as_str() {
                    "never" => "never",
                    "exact" => "exact",
                    _ => "default",
                };
            }
        }
        if self.uses_strict_host_match() {
            "exact"
        } else {
            "default"
        }
    }
}

pub fn hosts_match_strict(stored_url: &str, query: &str) -> bool {
    let Some(stored) = normalize_host(stored_url) else {
        return false;
    };
    let Some(page) = normalize_host(query) else {
        return false;
    };
    stored == page
}

pub fn hosts_match(stored_url: &str, query: &str) -> bool {
    let Some(stored) = normalize_host(stored_url) else {
        return false;
    };
    let Some(page) = normalize_host(query) else {
        return false;
    };
    if stored == page
        || page.ends_with(&format!(".{stored}"))
        || stored.ends_with(&format!(".{page}"))
    {
        return true;
    }
    match (registrable_domain(&stored), registrable_domain(&page)) {
        (Some(a), Some(b)) => domains_equivalent(a, b),
        _ => false,
    }
}

pub fn clean_login_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    let Ok(url) = Url::parse(&with_scheme) else {
        return trimmed.to_string();
    };
    let Some(host) = url.host_str() else {
        return trimmed.to_string();
    };
    match url.port() {
        Some(port) => format!("{}://{host}:{port}", url.scheme()),
        None => format!("{}://{host}", url.scheme()),
    }
}

mod bytes64 {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(value: &[u8; 64], serializer: S) -> Result<S::Ok, S::Error> {
        value.to_vec().serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<[u8; 64], D::Error> {
        let bytes = Vec::<u8>::deserialize(deserializer)?;
        bytes
            .try_into()
            .map_err(|_| serde::de::Error::custom("signature de 64 octets attendue"))
    }
}

fn ser_secret<S>(value: &Zeroizing<String>, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    serializer.serialize_str(value)
}

fn de_secret<'de, D>(deserializer: D) -> Result<Zeroizing<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    String::deserialize(deserializer).map(Zeroizing::new)
}

fn ser_opt_secret<S>(value: &Option<Zeroizing<String>>, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    match value {
        Some(secret) => serializer.serialize_some(secret.as_str()),
        None => serializer.serialize_none(),
    }
}

fn de_opt_secret<'de, D>(deserializer: D) -> Result<Option<Zeroizing<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Option::<String>::deserialize(deserializer)?.map(Zeroizing::new))
}
