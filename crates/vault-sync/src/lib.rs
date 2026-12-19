mod backup;
mod error;
mod folder;
mod guardian;
mod invitation;
mod link;
pub use link::{LinkListener, LinkRequest, pairing_code};
mod peers;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use uuid::Uuid;

use iroh::address_lookup::AddressLookupBuilder;
use iroh::endpoint::{RecvStream, SendStream, VarInt, presets};
use iroh::{Endpoint, EndpointAddr, EndpointId, RelayMode, RelayUrl};
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, Semaphore, watch};
use tokio::task::JoinSet;
use vault_core::{
    AccountGuardRecord, ApplyReport, GuardSyncBundle, IdentityPublic, LegacySyncBundle, Role, Store, SyncBundle, TransfersSyncBundle,
    Watermark,
    decode_public_key,
    decode_signature, encode_public_key, encode_signature, member_email, verify_endpoint,
};

use crate::error::{Error, Result, net};
use crate::peers::{PeerDb, PeerUpsert};

pub use crate::backup::{DEFAULT_KEEP_SNAPSHOTS, FolderBackupEntry, list_folder_backups};
pub use crate::error::Error as SyncError;
pub use crate::invitation::{
    INVITATION_KIND, INVITATION_TTL_SECS, InvitationFile, InvitationRequest, JoinedInvitation,
    SentInvitation, parse_invitation,
};
pub use crate::guardian::{
    GuardedVaultSummary, GuardianPushResult, GuardianRestorePayload, GuardianSummary,
    MAX_GUARDIAN_BLOB_BYTES, fetch_backup_from_guardian, parse_guardian_restore_qr,
};

pub const ALPN: &[u8] = b"localvault/sync/1";
pub const ALPN_V2: &[u8] = b"localvault/sync/2";
pub const ALPN_GUARDIAN: &[u8] = guardian::ALPN_GUARDIAN;

const MAX_FRAME: usize = 64 * 1024 * 1024;
const STREAM_CHUNK_BYTES: usize = 64 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(12);
const FRAME_IO_TIMEOUT: Duration = Duration::from_secs(20);
const EXCHANGE_MAX_TIMEOUT: Duration = Duration::from_secs(90);
const PAIRING_TTL_SECS: u64 = 1800;
const DEBOUNCE: Duration = Duration::from_millis(250);
const AUTO_SYNC_INTERVAL: Duration = Duration::from_secs(10);
const MAX_CONCURRENT_PEER_SYNCS: usize = 8;
const MAX_GOSSIP_PEERS: usize = 64;
const BACKOFF_BASE_SECS: u64 = 15;
const BACKOFF_MAX_SECS: u64 = 300;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WireCodec {
    JsonV1,
    PostcardV2,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SyncMode {
    #[default]
    LocalOnly,
    /// Local mDNS + end-to-end encrypted iroh relay for remote collaboration.
    Relay,
    CustomRelay(String),
}

pub struct NodeOptions {
    pub device_name: String,
    pub mode: SyncMode,
    pub peer_db: PathBuf,
    pub auto_sync: bool,
    /// Optional local/cloud directory (iCloud Drive, Google Drive, Dropbox, Syncthing, NAS)
    /// used to exchange immutable end-to-end encrypted `.lvdelta` files asynchronously
    /// and store rotating `.lvbk` snapshots when `auto_backup` is enabled.
    pub sync_folder: Option<PathBuf>,
    /// Device-only snapshot root, never used for exchanging operations.
    pub local_backup_dir: Option<PathBuf>,
    /// When enabled, writes rotating encrypted LVBK v2 snapshots
    /// automatically after vault edits.
    pub auto_backup: bool,
}

impl NodeOptions {
    pub fn new(device_name: impl Into<String>, peer_db: PathBuf) -> Self {
        Self {
            device_name: device_name.into(),
            mode: SyncMode::LocalOnly,
            peer_db,
            auto_sync: true,
            sync_folder: None,
            local_backup_dir: None,
            auto_backup: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PairingPayload {
    pub endpoint_id: String,
    pub device_name: String,
    pub x25519: String,
    pub ed25519: String,
    pub token: String,
    pub expires_unix: u64,
    #[serde(default)]
    pub addrs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_color: Option<String>,
}

#[derive(Clone, Debug)]
pub struct PeerSummary {
    pub endpoint_id: String,
    pub device_name: String,
}

pub fn parse_pairing_payload(qr: &str) -> Result<PairingPayload> {
    let payload: PairingPayload = serde_json::from_str(qr.trim()).map_err(|_| Error::BadToken)?;
    if payload.expires_unix < unix_now()?
        || payload.endpoint_id.is_empty()
        || payload.token.is_empty()
    {
        return Err(Error::BadToken);
    }
    let _ = decode_public_key(&payload.x25519).map_err(|_| Error::BadToken)?;
    let _ = decode_public_key(&payload.ed25519).map_err(|_| Error::BadToken)?;
    Ok(payload)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct GossipPeer {
    endpoint_id: String,
    device_name: String,
    x25519: String,
    ed25519: String,
    #[serde(default)]
    addrs: Vec<String>,
    endpoint_signature: String,
}

#[derive(Serialize, Deserialize)]
struct Hello {
    endpoint_id: String,
    device_name: String,
    x25519: String,
    ed25519: String,
    /// A pairing token, or the token of an invitation file this device opened (it starts with
    /// `inv-`; older builds refuse it as an unknown pairing token, which is harmless).
    pairing_token: Option<String>,
    #[serde(default)]
    addrs: Vec<String>,
    #[serde(default)]
    endpoint_signature: Option<String>,
    #[serde(default)]
    known_peers: Vec<GossipPeer>,
}

#[derive(Serialize, Deserialize)]
struct Marks {
    marks: Vec<Watermark>,
    #[serde(default)]
    supports_imported: bool,
}

#[derive(Serialize, Deserialize)]
struct LegacyMarks {
    marks: Vec<Watermark>,
}

fn decode_marks(bytes: &[u8], codec: WireCodec) -> Result<Marks> {
    decode::<Marks>(bytes, codec).or_else(|_| {
        let previous = decode::<LegacyMarks>(bytes, codec)?;
        Ok(Marks { marks: previous.marks, supports_imported: false })
    })
}

#[derive(Serialize, Deserialize)]
struct Ack {
    ok: bool,
}

#[derive(Clone, Copy, Debug)]
struct PeerBackoff {
    failures: u32,
    next_attempt: Instant,
}

struct Inner {
    runtime: tokio::runtime::Handle,
    endpoint: Endpoint,
    peers: Mutex<PeerDb>,
    store: Mutex<Store>,
    device_name: String,
    guardian_dir: PathBuf,
    poke: Notify,
    change_tx: watch::Sender<u64>,
    // Short-lived, encrypted reply for a phone which predates own_device.
    // Never persist it or grant trust before the user proves the code.
    linked_reply: watch::Sender<Option<(Instant, EndpointId, AccountGuardRecord)>>,
    sync_folder: Mutex<Option<PathBuf>>,
    local_backup_dir: Option<PathBuf>,
    auto_backup_enabled: AtomicBool,
    auto_backup_dirty: AtomicBool,
    guardian_push_dirty: AtomicBool,
    backoff: Mutex<HashMap<String, PeerBackoff>>,
    in_flight: Mutex<HashSet<String>>,
    auto_sync_started: AtomicBool,
}

struct InFlightGuard {
    inner: Arc<Inner>,
    peer_id: String,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        let mut guard = self
            .inner
            .in_flight
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        guard.remove(&self.peer_id);
    }
}

fn try_acquire_in_flight(inner: &Arc<Inner>, peer_id: &str) -> Option<InFlightGuard> {
    let mut guard = inner
        .in_flight
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    if guard.insert(peer_id.to_string()) {
        Some(InFlightGuard {
            inner: Arc::clone(inner),
            peer_id: peer_id.to_string(),
        })
    } else {
        None
    }
}

#[derive(Clone)]
pub struct Node {
    inner: Arc<Inner>,
}

impl Node {
    pub async fn bind(store: Store, opts: NodeOptions) -> Result<Self> {
        let endpoint = bind_endpoint(&opts).await?;
        attach_mdns(&endpoint).await;
        let peers = PeerDb::open(&opts.peer_db)?;
        let (change_tx, _) = watch::channel(0u64);
        let has_sync_folder = opts.sync_folder.is_some();
        let needs_initial_backup = opts.auto_backup
            && opts
                .sync_folder
                .as_ref().or(opts.local_backup_dir.as_ref())
                .is_some_and(|dir| backup::list_folder_backups(dir).is_empty());
        let guardian_dir = opts.peer_db.with_file_name("guardian_blobs");
        let inner = Arc::new(Inner {
            runtime: tokio::runtime::Handle::current(),
            endpoint,
            peers: Mutex::new(peers),
            store: Mutex::new(store),
            device_name: opts.device_name,
            guardian_dir,
            poke: Notify::new(),
            change_tx,
            linked_reply: watch::channel(None).0,
            sync_folder: Mutex::new(opts.sync_folder),
            local_backup_dir: opts.local_backup_dir,
            auto_backup_enabled: AtomicBool::new(opts.auto_backup),
            auto_backup_dirty: AtomicBool::new(needs_initial_backup),
            guardian_push_dirty: AtomicBool::new(false),
            backoff: Mutex::new(HashMap::new()),
            in_flight: Mutex::new(HashSet::new()),
            auto_sync_started: AtomicBool::new(false),
        });
        spawn_accept(inner.clone());
        let node = Self { inner };
        if node.inner.local_backup_dir.is_some() {
            spawn_auto(node.inner.clone());
        }
        if opts.auto_sync || has_sync_folder {
            if has_sync_folder || needs_initial_backup {
                node.inner.poke.notify_one();
            }
            node.start_auto_sync();
        } else if node.inner.local_backup_dir.is_some() {
            if needs_initial_backup {
                node.inner.poke.notify_one();
            }
        }
        Ok(node)
    }

    pub fn start_auto_sync(&self) {
        if !self.inner.auto_sync_started.swap(true, Ordering::SeqCst)
            && self.inner.local_backup_dir.is_none() {
            spawn_auto(self.inner.clone());
        }
    }

    pub fn set_sync_folder(&self, path: Option<PathBuf>) {
        let has_path = path.is_some();
        *self
            .inner
            .sync_folder
            .lock()
            .unwrap_or_else(|err| err.into_inner()) = path;
        if (has_path || self.inner.local_backup_dir.is_some()) && self.inner.auto_backup_enabled.load(Ordering::Relaxed) {
            self.inner.auto_backup_dirty.store(true, Ordering::Relaxed);
        }
        self.inner.poke.notify_one();
    }

    pub fn sync_folder(&self) -> Option<PathBuf> {
        self.inner
            .sync_folder
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone()
    }

    fn backup_root(&self) -> Option<PathBuf> {
        self.sync_folder().or_else(|| self.inner.local_backup_dir.clone())
    }

    pub fn schedule_credential_backup(&self) {
        if self.auto_backup_enabled() && self.backup_root().is_some() {
            self.inner.auto_backup_dirty.store(true, Ordering::Relaxed);
            self.inner.poke.notify_one();
        }
    }

    pub fn set_auto_backup_enabled(&self, enabled: bool) {
        self.inner
            .auto_backup_enabled
            .store(enabled, Ordering::Relaxed);
        if enabled && self.backup_root().is_some() {
            self.inner.auto_backup_dirty.store(true, Ordering::Relaxed);
            self.inner.poke.notify_one();
        }
    }

    pub fn auto_backup_enabled(&self) -> bool {
        self.inner.auto_backup_enabled.load(Ordering::Relaxed)
    }

    pub fn backup_folder_now(&self) -> Result<Option<FolderBackupEntry>> {
        self.write_snapshot(self.backup_root())
    }

    /// A user-requested folder backup must never silently land in the local recovery cache.
    pub fn backup_configured_folder_now(&self) -> Result<Option<FolderBackupEntry>> {
        self.write_snapshot(self.sync_folder())
    }

    fn write_snapshot(&self, root: Option<PathBuf>) -> Result<Option<FolderBackupEntry>> {
        let Some(root_dir) = root else {
            return Ok(None);
        };
        let entry =
            backup::write_auto_backup_to_folder(&self.inner, &root_dir, DEFAULT_KEEP_SNAPSHOTS)?;
        self.inner.auto_backup_dirty.store(false, Ordering::Relaxed);
        Ok(Some(entry))
    }

    pub fn list_folder_backups(&self) -> Vec<FolderBackupEntry> {
        let Some(root_dir) = self.backup_root() else {
            return Vec::new();
        };
        backup::list_folder_backups(&root_dir)
    }

    /// Revokes a paired device (lost/stolen): rotates DEKs across every owned vault in `vault-core`,
    /// removes the peer from `peers.db`, and triggers a sync to propagate the rotation to remaining devices.
    pub fn revoke_peer(&self, endpoint_id: &str) -> Result<usize> {
        let Some(peer) = lock_peers(&self.inner).remove_peer(endpoint_id)? else {
            return Err(Error::Untrusted);
        };
        let rotated = lock_store(&self.inner).revoke_device_all_vaults(&peer.ed25519)?;
        self.notify_local_change();
        Ok(rotated)
    }

    pub fn enroll_guardian(&self, card_json: &str, label: &str) -> Result<GuardianSummary> {
        let summary = guardian::enroll_guardian(&self.inner, card_json, label)?;
        self.inner
            .guardian_push_dirty
            .store(true, Ordering::Relaxed);
        self.inner.poke.notify_one();
        Ok(summary)
    }

    pub fn list_guardians(&self) -> Result<Vec<GuardianSummary>> {
        guardian::list_guardians(&self.inner)
    }

    pub async fn push_to_guardians(&self) -> Result<Vec<GuardianPushResult>> {
        self.inner
            .guardian_push_dirty
            .store(false, Ordering::Relaxed);
        guardian::push_all_guardians(&self.inner).await
    }

    pub async fn revoke_guardian(&self, endpoint_id: &str) -> Result<()> {
        guardian::revoke_guardian(&self.inner, endpoint_id).await
    }

    pub fn list_guarded_vaults(&self) -> Result<Vec<GuardedVaultSummary>> {
        guardian::list_guarded_vaults(&self.inner)
    }

    pub fn delete_guarded_vault(&self, owner_ed25519_hex: &str) -> Result<()> {
        guardian::delete_guarded_vault(&self.inner, owner_ed25519_hex)
    }

    pub fn create_guardian_restore_qr(&self, owner_ed25519_hex: &str) -> Result<String> {
        guardian::create_guardian_restore_qr(&self.inner, owner_ed25519_hex)
    }

    pub fn store(&self) -> &Mutex<Store> {
        &self.inner.store
    }

    pub fn endpoint_addr(&self) -> EndpointAddr {
        self.inner.endpoint.addr()
    }

    pub fn endpoint_id(&self) -> String {
        self.inner.endpoint.id().to_string()
    }

    pub fn identity(&self) -> Result<IdentityPublic> {
        lock_store(&self.inner).identity().map_err(Error::from)
    }

    pub fn trusted_peers(&self) -> Result<Vec<String>> {
        lock_peers(&self.inner).list_ids()
    }

    pub fn trusted_peer_summaries(&self) -> Result<Vec<PeerSummary>> {
        Ok(lock_peers(&self.inner)
            .list_peers()?
            .into_iter()
            .map(|peer| PeerSummary {
                endpoint_id: peer.endpoint_id,
                device_name: peer.device_name,
            })
            .collect())
    }

    pub fn pairing_payload(&self) -> Result<String> {
        self.pairing_payload_with_account(None, None, None)
    }

    pub fn pairing_payload_with_account(
        &self,
        account_name: Option<&str>,
        account_email: Option<&str>,
        account_color: Option<&str>,
    ) -> Result<String> {
        let identity = lock_store(&self.inner).identity()?;
        let token = random_token()?;
        let expires = unix_now()?.saturating_add(PAIRING_TTL_SECS);
        lock_peers(&self.inner).issue(&token, expires)?;
        let addrs = select_pairing_addrs(&self.inner.endpoint.addr());
        let clean = |v: Option<&str>| {
            v.map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        };
        let payload = PairingPayload {
            endpoint_id: self.endpoint_id(),
            device_name: self.inner.device_name.clone(),
            x25519: encode_public_key(&identity.x25519),
            ed25519: encode_public_key(&identity.ed25519),
            token,
            expires_unix: expires,
            addrs,
            account_name: clean(account_name),
            account_email: clean(account_email),
            account_color: clean(account_color),
        };
        serde_json::to_string(&payload).map_err(|_| Error::Protocol)
    }

    pub fn identity_card(&self) -> Result<String> {
        let identity = lock_store(&self.inner).identity()?;
        let addrs = select_pairing_addrs(&self.inner.endpoint.addr());
        let card = IdentityCard {
            kind: CARD_KIND.into(),
            device_name: self.inner.device_name.clone(),
            endpoint_id: self.endpoint_id(),
            x25519: encode_public_key(&identity.x25519),
            ed25519: encode_public_key(&identity.ed25519),
            addrs,
        };
        serde_json::to_string(&card).map_err(|_| Error::Protocol)
    }

    pub fn share_invite(
        &self,
        vault_id: Uuid,
        card_json: &str,
        label: &str,
        role: Role,
    ) -> Result<String> {
        let card = parse_card(card_json)?;
        let email = member_email(label).ok_or_else(|| {
            Error::Core(vault_core::Error::Message("adresse email invalide".into()))
        })?;
        let member = IdentityPublic {
            x25519: decode_public_key(&card.x25519).map_err(|_| Error::BadToken)?,
            ed25519: decode_public_key(&card.ed25519).map_err(|_| Error::BadToken)?,
        };
        let bundle = {
            let mut store = lock_store(&self.inner);
            store.invite(vault_id, &member, role)?;
            store.set_member_label(vault_id, &member.ed25519, &email)?;
            store.share_bundle(vault_id, &member.ed25519)?
        };
        let card_addrs = (!card.addrs.is_empty()).then_some(card.addrs.as_slice());
        lock_peers(&self.inner).upsert(PeerUpsert {
            endpoint_id: &card.endpoint_id,
            device_name: &card.device_name,
            x25519: &member.x25519,
            ed25519: &member.ed25519,
            present_token: None,
            addrs: card_addrs,
            endpoint_signature: None,
        })?;
        let owner = lock_store(&self.inner).identity()?;
        let signature =
            lock_store(&self.inner).sign_endpoint(&self.inner.device_name, &self.endpoint_id())?;
        let owner_addrs = select_pairing_addrs(&self.inner.endpoint.addr());
        let invite = ShareInvite {
            kind: INVITE_KIND.into(),
            label: email,
            owner_device_name: self.inner.device_name.clone(),
            owner_endpoint_id: self.endpoint_id(),
            owner_x25519: encode_public_key(&owner.x25519),
            owner_ed25519: encode_public_key(&owner.ed25519),
            owner_signature: encode_signature(&signature),
            owner_addrs,
            bundle,
        };
        serde_json::to_string(&invite).map_err(|_| Error::Protocol)
    }

    pub fn accept_share(&self, invite_json: &str) -> Result<()> {
        let invite: ShareInvite = serde_json::from_str(invite_json).map_err(|_| Error::BadToken)?;
        if invite.kind != INVITE_KIND || invite.owner_endpoint_id.is_empty() {
            return Err(Error::BadToken);
        }
        let x25519 = decode_public_key(&invite.owner_x25519).map_err(|_| Error::BadToken)?;
        let ed25519 = decode_public_key(&invite.owner_ed25519).map_err(|_| Error::BadToken)?;
        let signature = decode_signature(&invite.owner_signature).map_err(|_| Error::BadToken)?;
        verify_endpoint(
            &ed25519,
            &invite.owner_device_name,
            &invite.owner_endpoint_id,
            &x25519,
            &signature,
        )
        .map_err(|_| Error::Core(vault_core::Error::Message("invitation altérée".into())))?;
        if !invite.bundle.members.iter().any(|member| {
            member.ed25519 == ed25519 && !member.removed && member.role.is_owner()
        }) {
            return Err(Error::Untrusted);
        }
        lock_store(&self.inner).accept_share_bundle(&invite.bundle)?;
        let owner_addrs = (!invite.owner_addrs.is_empty()).then_some(invite.owner_addrs.as_slice());
        lock_peers(&self.inner).upsert(PeerUpsert {
            endpoint_id: &invite.owner_endpoint_id,
            device_name: &invite.owner_device_name,
            x25519: &x25519,
            ed25519: &ed25519,
            present_token: None,
            addrs: owner_addrs,
            endpoint_signature: Some(&invite.owner_signature),
        })?;
        self.request_sync();
        Ok(())
    }

    pub fn accept_pairing(&self, qr: &str) -> Result<()> {
        let payload = parse_pairing_payload(qr)?;
        let x25519 = decode_public_key(&payload.x25519).map_err(|_| Error::BadToken)?;
        let ed25519 = decode_public_key(&payload.ed25519).map_err(|_| Error::BadToken)?;
        // The person scanned this device's pairing code: it is theirs. Its two-factor secret is
        // accepted; this device's is never sent to it.
        lock_store(&self.inner).mark_own_device(&IdentityPublic { x25519, ed25519 }, false)?;
        lock_peers(&self.inner).upsert(PeerUpsert {
            endpoint_id: &payload.endpoint_id,
            device_name: &payload.device_name,
            x25519: &x25519,
            ed25519: &ed25519,
            present_token: Some(&payload.token),
            addrs: Some(&payload.addrs),
            endpoint_signature: None,
        })
    }

    pub async fn connect_with_pairing(&self, qr: &str) -> Result<ApplyReport> {
        let payload = parse_pairing_payload(qr)?;
        self.accept_pairing(qr)?;
        let addr = build_endpoint_addr(&payload.endpoint_id, &payload.addrs)?;
        self.sync_with(addr).await
    }

    /// Only the unique, already paired signer of our personal membership
    /// can supply the missing factor. Never enroll a peer during recovery.
    fn linked_source(&self) -> Result<(IdentityPublic, EndpointAddr)> {
        let peers = lock_peers(&self.inner).list_peers()?;
        let store = lock_store(&self.inner);
        let mut selected = None;
        for peer in peers {
            let source = IdentityPublic { x25519: peer.x25519, ed25519: peer.ed25519 };
            if peer.present_token.is_some() || !store.legacy_guard_source(&source)? {
                continue;
            }
            if selected.is_some() || verify_optional_endpoint_sig(
                &peer.ed25519,
                &peer.x25519,
                &peer.device_name,
                &peer.endpoint_id,
                peer.endpoint_signature.as_deref(),
            ).is_none() {
                return Err(Error::Untrusted);
            }
            selected = Some((source, build_endpoint_addr(&peer.endpoint_id, &peer.addrs)?));
        }
        selected.ok_or(Error::Untrusted)
    }

    pub async fn linked_guard(&self) -> Result<(IdentityPublic, AccountGuardRecord)> {
        let (source, addr) = self.linked_source()?;
        let mut replies = self.inner.linked_reply.subscribe();
        let recent = |reply: &Option<(Instant, EndpointId, AccountGuardRecord)>| {
            reply.as_ref().and_then(|(at, id, record)| {
                (*id == addr.id && at.elapsed() < Duration::from_secs(15)
                    && record.signer_ed25519 == source.ed25519)
                    .then(|| record.clone())
            })
        };
        // A regular sync can finish before the UI opens or during the lookup.
        // Consume its signed response instead of requiring a second round trip.
        let cached = recent(&replies.borrow_and_update());
        let guard = if let Some(record) = cached {
            record
        } else {
            tokio::time::timeout(Duration::from_secs(8), async {
                let fetch = async {
                    let peer_id = addr.id.to_string();
                    // Join an exchange already underway, but do not spend the
                    // entire deadline on one that is stalled or backing off.
                    let _flight = match try_acquire_in_flight(&self.inner, &peer_id) {
                        Some(flight) => Some(flight),
                        None => {
                            tokio::time::sleep(Duration::from_secs(2)).await;
                            try_acquire_in_flight(&self.inner, &peer_id)
                        }
                    };
                    let (_, sealed) = sync_one_unlocked(&self.inner, addr.clone()).await?;
                    sealed.ok_or(Error::Untrusted)
                };
                tokio::select! {
                    response = fetch => response,
                    received = replies.wait_for(|reply| recent(reply).is_some()) => {
                        let reply = received.map_err(|_| Error::Locked)?;
                        recent(&reply).ok_or(Error::Untrusted)
                    }
                }
            }).await.map_err(|_| net("Linked device did not respond"))??
        };
        let (current, endpoint) = self.linked_source()?;
        if endpoint.id != addr.id || source.ed25519 != current.ed25519
            || source.x25519 != current.x25519
        {
            return Err(Error::Untrusted);
        }
        lock_store(&self.inner).validate_legacy_guard(&source, &guard)?;
        Ok((source, guard))
    }

    /// Recover from an existing link only. Do not register the QR token, add a
    /// peer, send it to the other device for enrollment, or use QR-supplied routes.
    pub async fn legacy_guard(&self, qr: &str) -> Result<(IdentityPublic, AccountGuardRecord)> {
        let payload = parse_pairing_payload(qr)?;
        let peer = lock_peers(&self.inner).get(&payload.endpoint_id)?.ok_or(Error::Untrusted)?;
        let source = IdentityPublic { x25519: peer.x25519, ed25519: peer.ed25519 };
        if encode_public_key(&source.ed25519) != payload.ed25519
            || encode_public_key(&source.x25519) != payload.x25519
            || peer.present_token.is_some()
            || !lock_store(&self.inner).legacy_guard_source(&source)?
        {
            return Err(Error::Untrusted);
        }
        let addr = build_endpoint_addr(&payload.endpoint_id, &peer.addrs)?;
        let (_, sealed) = sync_one_unlocked(&self.inner, addr).await?;
        let guard = sealed.ok_or(Error::Untrusted)?;
        if guard.signer_ed25519 != source.ed25519 || !guard.enabled
            || payload.expires_unix < unix_now()?
        {
            return Err(Error::Untrusted);
        }
        Ok((source, guard))
    }

    pub fn request_sync(&self) {
        self.inner.poke.notify_one();
    }

    pub fn notify_local_change(&self) {
        self.inner
            .auto_backup_dirty
            .store(true, Ordering::Relaxed);
        self.inner
            .guardian_push_dirty
            .store(true, Ordering::Relaxed);
        self.inner.change_tx.send_modify(|rev| *rev = rev.saturating_add(1));
        self.inner.poke.notify_one();
    }

    pub fn change_revision(&self) -> u64 {
        *self.inner.change_tx.borrow()
    }

    pub fn subscribe_changes(&self) -> watch::Receiver<u64> {
        self.inner.change_tx.subscribe()
    }

    pub async fn sync_with(&self, addr: EndpointAddr) -> Result<ApplyReport> {
        sync_one(&self.inner, addr).await
    }

    pub async fn sync_now(&self) -> Result<Vec<ApplyReport>> {
        sync_all(&self.inner, false).await
    }

    pub fn peer_backoff_active(&self, endpoint_id: &str) -> bool {
        should_skip_peer_backoff(&self.inner, endpoint_id)
    }

    pub async fn shutdown(&self) {
        self.inner.endpoint.close().await;
    }
}

const CARD_KIND: &str = "localvault-card";
const INVITE_KIND: &str = "localvault-invite";

#[derive(Serialize, Deserialize)]
struct IdentityCard {
    kind: String,
    device_name: String,
    endpoint_id: String,
    x25519: String,
    ed25519: String,
    #[serde(default)]
    addrs: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct ShareInvite {
    kind: String,
    label: String,
    owner_device_name: String,
    owner_endpoint_id: String,
    owner_x25519: String,
    owner_ed25519: String,
    owner_signature: String,
    #[serde(default)]
    owner_addrs: Vec<String>,
    bundle: SyncBundle,
}

async fn bind_endpoint(opts: &NodeOptions) -> Result<Endpoint> {
    let secret = load_endpoint_secret(&opts.peer_db.with_file_name("endpoint.key"))?;
    let alpns = vec![ALPN_V2.to_vec(), ALPN.to_vec(), ALPN_GUARDIAN.to_vec()];
    match &opts.mode {
        SyncMode::Relay => Endpoint::builder(presets::N0)
            .secret_key(secret)
            .relay_mode(RelayMode::Default)
            .alpns(alpns)
            .bind()
            .await
            .map_err(net),
        SyncMode::LocalOnly | SyncMode::CustomRelay(_) => Endpoint::builder(presets::Minimal)
            .secret_key(secret)
            .relay_mode(relay_mode(&opts.mode))
            .alpns(alpns)
            .bind()
            .await
            .map_err(net),
    }
}

fn load_endpoint_secret(path: &std::path::Path) -> Result<iroh::SecretKey> {
    if let Ok(bytes) = std::fs::read(path)
        && bytes.len() == 32
    {
        let mut key = [0u8; 32];
        key.copy_from_slice(&bytes);
        return Ok(iroh::SecretKey::from_bytes(&key));
    }
    let secret = iroh::SecretKey::generate();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| Error::Db(err.to_string()))?;
    }
    std::fs::write(path, secret.to_bytes()).map_err(|err| Error::Db(err.to_string()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .map_err(|err| Error::Db(err.to_string()))?;
    }
    Ok(secret)
}

fn parse_card(json: &str) -> Result<IdentityCard> {
    let card: IdentityCard = serde_json::from_str(json).map_err(|_| Error::BadToken)?;
    if card.kind != CARD_KIND || card.endpoint_id.is_empty() || card.device_name.is_empty() {
        return Err(Error::BadToken);
    }
    Ok(card)
}

fn relay_mode(mode: &SyncMode) -> RelayMode {
    match mode {
        SyncMode::LocalOnly => RelayMode::Disabled,
        SyncMode::Relay => RelayMode::Default,
        SyncMode::CustomRelay(url) => match url.parse::<RelayUrl>() {
            Ok(url) => RelayMode::custom([url]),
            Err(_) => RelayMode::Disabled,
        },
    }
}

async fn attach_mdns(endpoint: &Endpoint) {
    let Ok(builder) =
        iroh_mdns_peer_lookup::lookup(iroh_mdns_peer_lookup::Options::new().announce(true).build())
            .await
    else {
        return;
    };
    let Ok(services) = endpoint.address_lookup() else {
        return;
    };
    let Ok(lookup) = builder.into_address_lookup(endpoint) else {
        return;
    };
    services.add(lookup);
}

fn spawn_accept(inner: Arc<Inner>) {
    let runtime = inner.runtime.clone();
    runtime.spawn(async move {
        while let Some(incoming) = inner.endpoint.accept().await {
            let inner = inner.clone();
            let conn_runtime = inner.runtime.clone();
            conn_runtime.spawn(async move {
                let Ok(conn) = incoming.await else {
                    return;
                };
                if conn.alpn() == ALPN_GUARDIAN {
                    let _ = guardian::handle_guardian_connection(inner, conn).await;
                    return;
                }
                let remote = conn.remote_id();
                let codec = if conn.alpn() == ALPN_V2 {
                    WireCodec::PostcardV2
                } else {
                    WireCodec::JsonV1
                };
                let _in_flight = try_acquire_in_flight(&inner, &remote.to_string());
                let Ok((send, recv)) = conn.accept_bi().await else {
                    conn.close(VarInt::from_u32(0), b"no-stream");
                    return;
                };
                let _ = tokio::time::timeout(
                    EXCHANGE_MAX_TIMEOUT,
                    exchange(&inner, remote, send, recv, codec),
                )
                .await;
                // Wait briefly for the initiator to finish reading our final Ack and close
                // before sending CONNECTION_CLOSE, avoiding QUIC premature connection-lost races.
                let _ = tokio::time::timeout(Duration::from_secs(2), conn.closed()).await;
                conn.close(VarInt::from_u32(0), b"done");
            });
        }
    });
}

fn spawn_auto(inner: Arc<Inner>) {
    let runtime = inner.runtime.clone();
    runtime.spawn(async move {
        loop {
            if inner.endpoint.is_closed() {
                return;
            }
            tokio::select! {
                _ = inner.poke.notified() => {}
                _ = tokio::time::sleep(AUTO_SYNC_INTERVAL) => {}
            }
            loop {
                if inner.endpoint.is_closed() {
                    return;
                }
                match tokio::time::timeout(DEBOUNCE, inner.poke.notified()).await {
                    Ok(()) => continue,
                    Err(_) => break,
                }
            }
            if inner.endpoint.is_closed() {
                return;
            }
            if inner.auto_sync_started.load(Ordering::SeqCst) {
                let _ = sync_all(&inner, true).await;
            } else {
                write_pending_backup(&inner).await;
            }
        }
    });
}

async fn write_pending_backup(inner: &Arc<Inner>) {
    let backup_folder = inner
        .sync_folder
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clone().or_else(|| inner.local_backup_dir.clone());
    if inner.auto_backup_enabled.load(Ordering::Relaxed)
        && inner.auto_backup_dirty.swap(false, Ordering::Relaxed)
        && let Some(root_dir) = backup_folder
    {
        let inner_backup = Arc::clone(inner);
        let write_ok = tokio::task::spawn_blocking(move || {
            backup::write_auto_backup_to_folder(&inner_backup, &root_dir, DEFAULT_KEEP_SNAPSHOTS)
        })
        .await
        .ok()
        .and_then(|r| r.ok())
        .is_some();
        if !write_ok {
            inner.auto_backup_dirty.store(true, Ordering::Relaxed);
        }
    }
}

async fn sync_all(inner: &Arc<Inner>, respect_backoff: bool) -> Result<Vec<ApplyReport>> {
    // Vault hand-overs whose waiting delay has passed happen here, right before they are sent.
    let inner_transfers = Arc::clone(inner);
    let handed_over = tokio::task::spawn_blocking(move || {
        lock_store(&inner_transfers).finalize_due_transfers()
    })
    .await
    .map_err(|_| Error::Protocol)??;
    if handed_over > 0 {
        inner.auto_backup_dirty.store(true, Ordering::Relaxed);
    }
    let mut reports = Vec::new();
    if let Ok(folder_report) = folder::sync_folder_once(inner)
        && (folder_report.applied_ops > 0 || !folder_report.conflicts.is_empty())
    {
        inner.auto_backup_dirty.store(true, Ordering::Relaxed);
        inner.guardian_push_dirty.store(true, Ordering::Relaxed);
        reports.push(folder_report);
    }
    write_pending_backup(inner).await;
    if inner.guardian_push_dirty.swap(false, Ordering::Relaxed) {
        let inner_guardian = Arc::clone(inner);
        tokio::spawn(async move {
            let _ = guardian::push_all_guardians(&inner_guardian).await;
        });
    }
    let peers = lock_peers(inner).list_peers()?;
    let mine = inner.endpoint.id().to_string();
    let semaphore = Arc::new(Semaphore::new(MAX_CONCURRENT_PEER_SYNCS));
    let mut join_set = JoinSet::new();

    for peer in peers {
        if peer.endpoint_id == mine {
            continue;
        }
        if respect_backoff && should_skip_peer_backoff(inner, &peer.endpoint_id) {
            continue;
        }
        let Ok(addr) = build_endpoint_addr(&peer.endpoint_id, &peer.addrs) else {
            continue;
        };
        let inner_clone = Arc::clone(inner);
        let permit_sem = Arc::clone(&semaphore);
        let peer_id = peer.endpoint_id;
        join_set.spawn(async move {
            let _guard = try_acquire_in_flight(&inner_clone, &peer_id)?;
            let _permit = permit_sem.acquire_owned().await.ok()?;
            match sync_one_unlocked(&inner_clone, addr).await {
                Ok((report, _)) => {
                    record_peer_success(&inner_clone, &peer_id);
                    Some(report)
                }
                Err(_) => {
                    record_peer_failure(&inner_clone, &peer_id);
                    None
                }
            }
        });
    }

    while let Some(joined) = join_set.join_next().await {
        if let Ok(Some(report)) = joined {
            reports.push(report);
        }
    }
    Ok(reports)
}

async fn sync_one(inner: &Arc<Inner>, addr: EndpointAddr) -> Result<ApplyReport> {
    let peer_id = addr.id.to_string();
    let _guard = try_acquire_in_flight(inner, &peer_id);
    sync_one_unlocked(inner, addr).await.map(|(report, _)| report)
}

async fn sync_one_unlocked(
    inner: &Arc<Inner>,
    addr: EndpointAddr,
) -> Result<(ApplyReport, Option<AccountGuardRecord>)> {
    let (conn, codec) = match tokio::time::timeout(
        CONNECT_TIMEOUT,
        inner.endpoint.connect(addr.clone(), ALPN_V2),
    )
    .await
    {
        Ok(Ok(conn)) => (conn, WireCodec::PostcardV2),
        Ok(Err(v2_err)) => {
            // Automatic fallback to legacy JSON ALPN_V1 if remote peer runs an older build.
            let msg = v2_err.to_string().to_ascii_lowercase();
            if msg.contains("alpn") || msg.contains("application") || msg.contains("protocol") {
                let conn = tokio::time::timeout(
                    CONNECT_TIMEOUT,
                    inner.endpoint.connect(addr, ALPN),
                )
                .await
                .map_err(|_| net("délai de connexion"))?
                .map_err(net)?;
                (conn, WireCodec::JsonV1)
            } else {
                return Err(net(v2_err));
            }
        }
        Err(_) => return Err(net("délai de connexion")),
    };
    let remote = conn.remote_id();
    let (send, recv) = conn.open_bi().await.map_err(net)?;
    let result = tokio::time::timeout(
        EXCHANGE_MAX_TIMEOUT,
        exchange(inner, remote, send, recv, codec),
    )
    .await
    .map_err(|_| net("délai de synchro"))?;
    conn.close(VarInt::from_u32(0), b"done");
    result
}

async fn exchange(
    inner: &Arc<Inner>,
    remote: EndpointId,
    mut send: SendStream,
    mut recv: RecvStream,
    codec: WireCodec,
) -> Result<(ApplyReport, Option<AccountGuardRecord>)> {
    let hello = make_hello(inner, &remote);
    let peer_hello: Hello = roundtrip(&mut send, &mut recv, &hello, codec).await?;
    let peer = authorize(inner, &remote, &peer_hello)?;
    record_peer_success(inner, &remote.to_string());
    let marks = local_marks(inner, &peer.x25519)?;
    let ours = Marks { marks, supports_imported: true };
    let ((), incoming) = tokio::try_join!(write_frame(&mut send, &ours, codec), read_frame_bytes(&mut recv))?;
    let their_marks = decode_marks(&incoming, codec)?;
    let inner_export = Arc::clone(inner);
    let peer_x = peer.x25519;
    let bundle = tokio::task::spawn_blocking(move || export_for(&inner_export, &peer_x, &their_marks))
        .await
        .map_err(|_| Error::Protocol)??;
    let their_bundle = roundtrip_bundle(&mut send, &mut recv, &bundle, codec).await?;
    let inner_apply = Arc::clone(inner);
    let (report, sealed) = tokio::task::spawn_blocking(move || {
        (apply_bundle(&inner_apply, &their_bundle), their_bundle.account_guard)
    })
        .await
        .map_err(|_| Error::Protocol)?;
    if report.is_ok() && !peer_hello.known_peers.is_empty() {
        ingest_gossip_peers(inner, &peer_hello.known_peers);
    }
    let ack = Ack { ok: report.is_ok() };
    let their_ack: Ack = roundtrip(&mut send, &mut recv, &ack, codec).await?;
    let _ = send.finish();
    let _ = lock_peers(inner).clear_present_token(&remote.to_string());
    if report.is_ok() && their_ack.ok
        && let Some(record) = &sealed
        && record.enabled && record.signer_ed25519 == peer.ed25519
    {
        let store = lock_store(inner);
        if matches!(store.has_account_totp(), Ok(None))
            && store.validate_legacy_guard(&peer, record).is_ok()
        {
            inner.linked_reply.send_replace(Some((Instant::now(), remote, record.clone())));
        }
    }
    report.map(|applied| (applied, sealed))
}

fn make_hello(inner: &Inner, remote: &EndpointId) -> Hello {
    let endpoint_id = inner.endpoint.id().to_string();
    let (identity, endpoint_signature) = {
        let store = lock_store(inner);
        let id = store.identity().ok();
        let sig = store
            .sign_endpoint(&inner.device_name, &endpoint_id)
            .ok()
            .map(|bytes| encode_signature(&bytes));
        (id, sig)
    };
    let (token, known_peers) = {
        let peers = lock_peers(inner);
        let remote_id = remote.to_string();
        let token = peers.present_token(&remote_id).ok().flatten();
        // Someone still waiting to be let in tells the inviter nothing about its other devices.
        // Nor does a device tell one it does not know (someone who opened an invitation file, a
        // stranger), unless it is pairing a new device of its own right now.
        let pairing_open = unix_now()
            .ok()
            .and_then(|now| peers.pairing_open(now).ok())
            .unwrap_or(false);
        let awaiting_approval = token.as_ref().is_some_and(|token| token.starts_with("inv-"))
            || (!pairing_open && peers.get(&remote_id).ok().flatten().is_none());
        let gossip = peers
            .list_peers()
            .ok()
            .unwrap_or_default()
            .into_iter()
            .filter(|_| !awaiting_approval)
            .filter(|peer| peer.endpoint_id != endpoint_id && peer.endpoint_id != remote_id)
            .filter_map(|peer| {
                let sig = peer.endpoint_signature?;
                Some(GossipPeer {
                    endpoint_id: peer.endpoint_id,
                    device_name: peer.device_name,
                    x25519: encode_public_key(&peer.x25519),
                    ed25519: encode_public_key(&peer.ed25519),
                    addrs: peer.addrs,
                    endpoint_signature: sig,
                })
            })
            .take(MAX_GOSSIP_PEERS)
            .collect();
        (token, gossip)
    };
    Hello {
        endpoint_id,
        device_name: inner.device_name.clone(),
        x25519: identity
            .as_ref()
            .map(|id| encode_public_key(&id.x25519))
            .unwrap_or_default(),
        ed25519: identity
            .as_ref()
            .map(|id| encode_public_key(&id.ed25519))
            .unwrap_or_default(),
        pairing_token: token,
        addrs: select_pairing_addrs(&inner.endpoint.addr()),
        endpoint_signature,
        known_peers,
    }
}

fn verify_optional_endpoint_sig(
    ed25519: &[u8; 32],
    x25519: &[u8; 32],
    device_name: &str,
    endpoint_id: &str,
    sig_b64: Option<&str>,
) -> Option<String> {
    let raw = sig_b64?;
    let sig = decode_signature(raw).ok()?;
    verify_endpoint(ed25519, device_name, endpoint_id, x25519, &sig).ok()?;
    Some(raw.to_string())
}

fn authorize(inner: &Inner, remote: &EndpointId, hello: &Hello) -> Result<IdentityPublic> {
    if hello.endpoint_id != remote.to_string() {
        return Err(Error::Untrusted);
    }
    let x25519 = decode_public_key(&hello.x25519).map_err(|_| Error::Untrusted)?;
    let ed25519 = decode_public_key(&hello.ed25519).map_err(|_| Error::Untrusted)?;
    let identity = IdentityPublic { x25519, ed25519 };
    let verified_sig = verify_optional_endpoint_sig(
        &ed25519,
        &x25519,
        &hello.device_name,
        &hello.endpoint_id,
        hello.endpoint_signature.as_deref(),
    );
    let hello_addrs = (!hello.addrs.is_empty()).then_some(hello.addrs.as_slice());
    let now = unix_now()?;
    let mut enrolled_by_token = false;
    // Someone who opened one of our invitation files: the inviter is asked to accept them. Until
    // then an unknown device gets nothing.
    let is_invitation = |token: &&String| token.starts_with(invitation::INVITATION_TOKEN_PREFIX);
    // A request to join must prove that its encryption key belongs to its signing key, which
    // the verification code the inviter compares is derived from.
    let invitation_token = hello
        .pairing_token
        .as_ref()
        .filter(is_invitation)
        .filter(|_| verified_sig.is_some());
    let pairing_token = hello.pairing_token.as_ref().filter(|token| !is_invitation(token));
    let invitation_recorded = match invitation_token {
        Some(token) => lock_peers(inner).record_invitation_request(
            invitation::checked_token(token, &hello.endpoint_id, &identity)?,
            now,
            &crate::peers::InvitationRequestUpsert {
                endpoint_id: &hello.endpoint_id,
                device_name: &hello.device_name,
                x25519: &x25519,
                ed25519: &ed25519,
                addrs: &hello.addrs,
                endpoint_signature: verified_sig.as_deref(),
            },
        )?,
        None => None,
    };
    if invitation_recorded == Some(true) {
        inner.change_tx.send_modify(|rev| *rev = rev.saturating_add(1));
    }
    let invitation_recorded = invitation_recorded.is_some();
    {
        let peers = lock_peers(inner);
        if let Some(known) = peers.get(&hello.endpoint_id)? {
            if known.x25519 != x25519 || known.ed25519 != ed25519 {
                return Err(Error::Untrusted);
            }
            if let Some(token) = pairing_token
                && peers.take_live_token(token, now)?
            {
                enrolled_by_token = true;
            }
            if hello_addrs.is_some() || verified_sig.is_some() {
                let _ = peers.upsert(PeerUpsert {
                    endpoint_id: &hello.endpoint_id,
                    device_name: &hello.device_name,
                    x25519: &x25519,
                    ed25519: &ed25519,
                    present_token: None,
                    addrs: hello_addrs,
                    endpoint_signature: verified_sig.as_deref(),
                });
            }
        } else {
            let Some(token) = pairing_token else {
                return Err(if invitation_recorded {
                    Error::AwaitingApproval
                } else {
                    Error::Untrusted
                });
            };
            if !peers.take_live_token(token, now)? {
                return Err(Error::BadToken);
            }
            peers.upsert(PeerUpsert {
                endpoint_id: &hello.endpoint_id,
                device_name: &hello.device_name,
                x25519: &x25519,
                ed25519: &ed25519,
                present_token: None,
                addrs: hello_addrs,
                endpoint_signature: verified_sig.as_deref(),
            })?;
            enrolled_by_token = true;
        }
    }
    if enrolled_by_token {
        // Pairing token proves the remote device belongs to the same owner:
        // enroll it as Owner on every vault we own so initial sync transfers all items.
        let mut store = lock_store(inner);
        store.mark_own_device(&identity, true)?;
        store.enroll_own_device(&identity)?;
    }
    Ok(identity)
}

fn is_active_shared_member(store: &Store, x25519: &[u8; 32], ed25519: &[u8; 32]) -> bool {
    let Ok(vault_ids) = store.vaults_for_member(x25519) else {
        return false;
    };
    for vault_id in vault_ids {
        if let Ok(members) = store.list_members(vault_id)
            && members
                .iter()
                .any(|member| !member.removed && &member.ed25519 == ed25519)
        {
            return true;
        }
    }
    false
}

fn ingest_gossip_peers(inner: &Inner, candidates: &[GossipPeer]) {
    let mine = inner.endpoint.id().to_string();
    let mut newly_added = false;
    for candidate in candidates.iter().take(MAX_GOSSIP_PEERS) {
        if candidate.endpoint_id.is_empty()
            || candidate.endpoint_id == mine
            || candidate.device_name.is_empty()
        {
            continue;
        }
        if candidate.endpoint_id.parse::<EndpointId>().is_err() {
            continue;
        }
        let Ok(x25519) = decode_public_key(&candidate.x25519) else {
            continue;
        };
        let Ok(ed25519) = decode_public_key(&candidate.ed25519) else {
            continue;
        };
        let Ok(sig) = decode_signature(&candidate.endpoint_signature) else {
            continue;
        };
        // Cryptographic check 1: the peer itself signed (device_name, endpoint_id, x25519).
        if verify_endpoint(
            &ed25519,
            &candidate.device_name,
            &candidate.endpoint_id,
            &x25519,
            &sig,
        )
        .is_err()
        {
            continue;
        }
        // Cryptographic check 2: this exact (x25519, ed25519) pair is an active member
        // of at least one locally verified vault.
        let authorized_member = {
            let store = lock_store(inner);
            is_active_shared_member(&store, &x25519, &ed25519)
        };
        if !authorized_member {
            continue;
        }
        let peers = lock_peers(inner);
        let existing = peers.get(&candidate.endpoint_id).ok().flatten();
        if let Some(known) = &existing
            && (known.x25519 != x25519 || known.ed25519 != ed25519)
        {
            continue;
        }
        let addrs = (!candidate.addrs.is_empty()).then_some(candidate.addrs.as_slice());
        if peers
            .upsert(PeerUpsert {
                endpoint_id: &candidate.endpoint_id,
                device_name: &candidate.device_name,
                x25519: &x25519,
                ed25519: &ed25519,
                present_token: None,
                addrs,
                endpoint_signature: Some(&candidate.endpoint_signature),
            })
            .is_ok()
            && existing.is_none()
        {
            newly_added = true;
        }
    }
    if newly_added {
        inner.poke.notify_one();
    }
}

fn record_peer_success(inner: &Inner, endpoint_id: &str) {
    let mut map = inner
        .backoff
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    map.remove(endpoint_id);
}

fn record_peer_failure(inner: &Inner, endpoint_id: &str) {
    let mut map = inner
        .backoff
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let failures = map
        .get(endpoint_id)
        .map(|entry| entry.failures.saturating_add(1))
        .unwrap_or(1);
    let exp = failures.saturating_sub(1).min(8);
    let delay_secs = BACKOFF_BASE_SECS
        .saturating_mul(1u64 << exp)
        .min(BACKOFF_MAX_SECS);
    map.insert(
        endpoint_id.to_string(),
        PeerBackoff {
            failures,
            next_attempt: Instant::now() + Duration::from_secs(delay_secs),
        },
    );
}

fn should_skip_peer_backoff(inner: &Inner, endpoint_id: &str) -> bool {
    let map = inner
        .backoff
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    map.get(endpoint_id)
        .is_some_and(|entry| Instant::now() < entry.next_attempt)
}

fn local_marks(inner: &Inner, peer_x: &[u8; 32]) -> Result<Vec<Watermark>> {
    let store = lock_store(inner);
    let allowed = store.vaults_for_member(peer_x)?;
    Ok(store
        .watermarks()?
        .into_iter()
        .filter(|mark| allowed.contains(&mark.vault_id))
        .collect())
}

fn export_for(inner: &Inner, peer_x: &[u8; 32], peer: &Marks) -> Result<SyncBundle> {
    let store = lock_store(inner);
    let ids = store.vaults_for_sync(peer_x, peer.supports_imported)?;
    let mut bundle = store.export_ops_since(&ids, &peer.marks)?;
    bundle.account_guard = store.account_guard_for(peer_x)?;
    Ok(bundle)
}

fn apply_bundle(inner: &Inner, bundle: &SyncBundle) -> Result<ApplyReport> {
    let (report, vault_added) = {
        let mut store = lock_store(inner);
        let before_vaults = store.list_vaults().map(|v| v.len()).unwrap_or(0);
        let report = store.apply_remote_ops(bundle)?;
        if let Some(guard) = &bundle.account_guard {
            store.apply_account_guard(guard)?;
        }
        let after_vaults = store.list_vaults().map(|v| v.len()).unwrap_or(before_vaults);
        (report, after_vaults > before_vaults)
    };
    if report.applied_ops > 0 || !bundle.wrapped_keys.is_empty() {
        inner
            .change_tx
            .send_modify(|rev| *rev = rev.saturating_add(1));
    }
    if report.applied_ops > 0 || vault_added {
        inner.auto_backup_dirty.store(true, Ordering::Relaxed);
        // Relay newly received changes immediately to other connected peers (strictly gated on
        // real new ops/vaults to prevent ping-pong loops).
        inner.poke.notify_one();
    }
    Ok(report)
}

async fn roundtrip<T, U>(
    send: &mut SendStream,
    recv: &mut RecvStream,
    msg: &T,
    codec: WireCodec,
) -> Result<U>
where
    T: Serialize,
    U: for<'de> Deserialize<'de>,
{
    let ((), incoming) = tokio::try_join!(
        write_frame(send, msg, codec),
        read_frame(recv, codec),
    )?;
    Ok(incoming)
}

async fn write_frame(send: &mut SendStream, msg: &impl Serialize, codec: WireCodec) -> Result<()> {
    let bytes = match codec {
        WireCodec::PostcardV2 => postcard::to_stdvec(msg).map_err(|_| Error::Protocol)?,
        WireCodec::JsonV1 => serde_json::to_vec(msg).map_err(|_| Error::Protocol)?,
    };
    if bytes.len() > MAX_FRAME {
        return Err(Error::FrameTooLarge);
    }
    let len = u32::try_from(bytes.len()).map_err(|_| Error::FrameTooLarge)?;
    tokio::time::timeout(FRAME_IO_TIMEOUT, send.write_all(&len.to_be_bytes()))
        .await
        .map_err(|_| net("délai d'envoi"))?
        .map_err(net)?;
    for chunk in bytes.chunks(STREAM_CHUNK_BYTES) {
        tokio::time::timeout(FRAME_IO_TIMEOUT, send.write_all(chunk))
            .await
            .map_err(|_| net("délai d'envoi"))?
            .map_err(net)?;
    }
    Ok(())
}

/// Sends our bundle and reads theirs, which builds without vault transfers send one field shorter.
async fn roundtrip_bundle(
    send: &mut SendStream,
    recv: &mut RecvStream,
    bundle: &SyncBundle,
    codec: WireCodec,
) -> Result<SyncBundle> {
    let ((), incoming) = tokio::try_join!(write_frame(send, bundle, codec), read_frame_bytes(recv))?;
    decode_bundle(&incoming, codec)
}

fn decode_bundle(bytes: &[u8], codec: WireCodec) -> Result<SyncBundle> {
    decode::<SyncBundle>(bytes, codec)
        .or_else(|_| decode::<GuardSyncBundle>(bytes, codec).map(SyncBundle::from))
        .or_else(|_| decode::<TransfersSyncBundle>(bytes, codec).map(SyncBundle::from))
        .or_else(|_| decode::<LegacySyncBundle>(bytes, codec).map(SyncBundle::from))
}

fn decode<T: for<'de> Deserialize<'de>>(bytes: &[u8], codec: WireCodec) -> Result<T> {
    match codec {
        WireCodec::PostcardV2 => postcard::from_bytes(bytes).map_err(|_| Error::Protocol),
        WireCodec::JsonV1 => serde_json::from_slice(bytes).map_err(|_| Error::Protocol),
    }
}

async fn read_frame<T: for<'de> Deserialize<'de>>(
    recv: &mut RecvStream,
    codec: WireCodec,
) -> Result<T> {
    decode(&read_frame_bytes(recv).await?, codec)
}

async fn read_frame_bytes(recv: &mut RecvStream) -> Result<Vec<u8>> {
    let mut len_buf = [0u8; 4];
    tokio::time::timeout(FRAME_IO_TIMEOUT, recv.read_exact(&mut len_buf))
        .await
        .map_err(|_| net("délai de réception"))?
        .map_err(net)?;
    let len = usize::try_from(u32::from_be_bytes(len_buf)).map_err(|_| Error::FrameTooLarge)?;
    if len > MAX_FRAME {
        return Err(Error::FrameTooLarge);
    }
    let mut buf = vec![0u8; len];
    let mut offset = 0usize;
    while offset < len {
        let end = (offset + STREAM_CHUNK_BYTES).min(len);
        tokio::time::timeout(FRAME_IO_TIMEOUT, recv.read_exact(&mut buf[offset..end]))
            .await
            .map_err(|_| net("délai de réception"))?
            .map_err(net)?;
        offset = end;
    }
    Ok(buf)
}

fn lock_store(inner: &Inner) -> std::sync::MutexGuard<'_, Store> {
    inner.store.lock().unwrap_or_else(|err| err.into_inner())
}

fn lock_peers(inner: &Inner) -> std::sync::MutexGuard<'_, PeerDb> {
    inner.peers.lock().unwrap_or_else(|err| err.into_inner())
}

fn random_token() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| Error::Entropy)?;
    Ok(encode_public_key(&bytes))
}

fn unix_now() -> Result<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|dur| dur.as_secs())
        .map_err(|_| Error::Clock)
}

fn select_pairing_addrs(addr: &EndpointAddr) -> Vec<String> {
    use std::net::SocketAddr;

    let mut ranked: Vec<(u8, SocketAddr)> = addr
        .ip_addrs()
        .copied()
        .filter(|sock| match sock {
            SocketAddr::V4(v4) => {
                let ip = v4.ip();
                let octets = ip.octets();
                // Exclude unspecified, link-local, and RFC 6890 / CLAT 192.0.0.0/24 non-routable addrs.
                !ip.is_unspecified()
                    && !ip.is_link_local()
                    && !(octets[0] == 192 && octets[1] == 0 && octets[2] == 0)
            }
            SocketAddr::V6(v6) => {
                let ip = v6.ip();
                !ip.is_unspecified() && (ip.segments()[0] & 0xffc0) != 0xfe80
            }
        })
        .map(|sock| {
            let rank = match sock {
                SocketAddr::V4(v4) if !v4.ip().is_loopback() => 0,
                SocketAddr::V6(v6) if !v6.ip().is_loopback() => 1,
                SocketAddr::V4(_) => 2,
                SocketAddr::V6(_) => 3,
            };
            (rank, sock)
        })
        .collect();
    ranked.sort_by_key(|(rank, _)| *rank);
    let mut out = Vec::new();
    for relay in addr.relay_urls() {
        let s = relay.to_string();
        if !out.contains(&s) {
            out.push(s);
        }
    }
    for (_, sock) in ranked {
        let s = sock.to_string();
        if !out.contains(&s) {
            out.push(s);
            if out.len() >= 6 {
                break;
            }
        }
    }
    out
}

fn build_endpoint_addr(endpoint_id: &str, addrs: &[String]) -> Result<EndpointAddr> {
    let parsed: EndpointId = endpoint_id.parse().map_err(|_| Error::BadToken)?;
    let mut addr = EndpointAddr::from(parsed);
    for raw in addrs {
        if let Ok(sock) = raw.parse::<std::net::SocketAddr>() {
            addr = addr.with_ip_addr(sock);
        } else if let Ok(relay) = raw.parse::<RelayUrl>() {
            addr = addr.with_relay_url(relay);
        }
    }
    Ok(addr)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_peers_can_keep_syncing_without_receiving_imported_vaults() {
        let current = Marks { marks: Vec::new(), supports_imported: true };
        let legacy = LegacyMarks { marks: Vec::new() };
        for codec in [WireCodec::PostcardV2, WireCodec::JsonV1] {
            let frame = encode(&current, codec);
            assert!(decode::<LegacyMarks>(&frame, codec).unwrap().marks.is_empty());
            assert!(decode_marks(&frame, codec).unwrap().supports_imported);
            assert!(!decode_marks(&encode(&legacy, codec), codec).unwrap().supports_imported);
        }
    }

    #[test]
    fn bundles_cross_between_builds_with_and_without_transfers() {
        let transfer = vault_core::TransferRecord {
            transfer_id: Uuid::from_u128(1),
            vault_id: Uuid::from_u128(2),
            from_ed25519: [3; 32],
            to_ed25519: [4; 32],
            offered_at: 5,
            state: vault_core::TransferState::Offered,
            signer_ed25519: [3; 32],
            signature: [6; 64],
        };
        let current = SyncBundle {
            transfers: vec![transfer],
            ..SyncBundle::default()
        };
        let older = LegacySyncBundle::default();
        for codec in [WireCodec::PostcardV2, WireCodec::JsonV1] {
            // An older build reads ours and ignores the transfers…
            let ours = encode(&current, codec);
            assert_eq!(decode::<LegacySyncBundle>(&ours, codec).unwrap(), older);
            assert_eq!(decode_bundle(&ours, codec).unwrap(), current);
            // …and we read theirs.
            let theirs = encode(&older, codec);
            assert_eq!(decode_bundle(&theirs, codec).unwrap(), SyncBundle::default());
        }
    }

    #[test]
    fn bundles_cross_between_builds_with_and_without_vault_details() {
        let guard = vault_core::AccountGuardRecord {
            recipient_x25519: [7; 32],
            updated_at: 8,
            enabled: true,
            ephemeral_pub: [9; 32],
            nonce: [10; 24],
            ciphertext: vec![11; 40],
            signer_ed25519: [12; 32],
            signature: [13; 64],
        };
        let current = SyncBundle {
            account_guard: Some(guard.clone()),
            vault_details: vec![vault_core::VaultDetailsRecord {
                vault_id: Uuid::from_u128(2),
                name: "Kitchen".into(),
                icon: "fluent:chef".into(),
                description: "Suppliers and tablets".into(),
                access: vault_core::VaultAccess::default(),
                updated_at: 9,
                signer_ed25519: [3; 32],
                signature: [6; 64],
            }],
            ..SyncBundle::default()
        };
        let older = GuardSyncBundle {
            account_guard: Some(guard),
            ..GuardSyncBundle::default()
        };
        for codec in [WireCodec::PostcardV2, WireCodec::JsonV1] {
            // A build without vault details reads ours and keeps the two-factor record…
            let ours = encode(&current, codec);
            assert_eq!(decode::<GuardSyncBundle>(&ours, codec).unwrap(), older);
            assert_eq!(decode_bundle(&ours, codec).unwrap(), current);
            // …and we read its frames without losing it.
            let theirs = encode(&older, codec);
            assert_eq!(
                decode_bundle(&theirs, codec).unwrap(),
                SyncBundle::from(older.clone())
            );
        }
    }

    #[test]
    fn bundles_cross_between_builds_with_and_without_the_shared_two_factor_secret() {
        let transfer = vault_core::TransferRecord {
            transfer_id: Uuid::from_u128(1),
            vault_id: Uuid::from_u128(2),
            from_ed25519: [3; 32],
            to_ed25519: [4; 32],
            offered_at: 5,
            state: vault_core::TransferState::Offered,
            signer_ed25519: [3; 32],
            signature: [6; 64],
        };
        let current = SyncBundle {
            transfers: vec![transfer.clone()],
            account_guard: Some(vault_core::AccountGuardRecord {
                recipient_x25519: [7; 32],
                updated_at: 8,
                enabled: true,
                ephemeral_pub: [9; 32],
                nonce: [10; 24],
                ciphertext: vec![11; 40],
                signer_ed25519: [12; 32],
                signature: [13; 64],
            }),
            ..SyncBundle::default()
        };
        let older = TransfersSyncBundle {
            transfers: vec![transfer],
            ..TransfersSyncBundle::default()
        };
        for codec in [WireCodec::PostcardV2, WireCodec::JsonV1] {
            // A build with transfers reads ours and keeps them…
            let ours = encode(&current, codec);
            assert_eq!(decode::<TransfersSyncBundle>(&ours, codec).unwrap(), older);
            assert_eq!(decode_bundle(&ours, codec).unwrap(), current);
            // …and we read its frames without losing their transfers.
            let theirs = encode(&older, codec);
            assert_eq!(
                decode_bundle(&theirs, codec).unwrap(),
                SyncBundle::from(older.clone())
            );
        }
    }

    fn encode<T: Serialize>(value: &T, codec: WireCodec) -> Vec<u8> {
        match codec {
            WireCodec::PostcardV2 => postcard::to_stdvec(value).unwrap(),
            WireCodec::JsonV1 => serde_json::to_vec(value).unwrap(),
        }
    }
}
