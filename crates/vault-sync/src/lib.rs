mod error;
mod peers;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use uuid::Uuid;

use iroh::address_lookup::AddressLookupBuilder;
use iroh::endpoint::{RecvStream, SendStream, VarInt, presets};
use iroh::{Endpoint, EndpointAddr, EndpointId, RelayMode, RelayUrl};
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;
use vault_core::{
    ApplyReport, IdentityPublic, Role, Store, SyncBundle, Watermark, decode_public_key,
    decode_signature, encode_public_key, encode_signature, member_email, verify_endpoint,
};

use crate::error::{Error, Result, net};
use crate::peers::PeerDb;

pub use crate::error::Error as SyncError;

pub const ALPN: &[u8] = b"localvault/sync/1";

const MAX_FRAME: usize = 8 * 1024 * 1024;
const PAIRING_TTL_SECS: u64 = 300;
const DEBOUNCE: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SyncMode {
    #[default]
    LocalOnly,
    CustomRelay(String),
}

pub struct NodeOptions {
    pub device_name: String,
    pub mode: SyncMode,
    pub peer_db: PathBuf,
    pub auto_sync: bool,
}

impl NodeOptions {
    pub fn new(device_name: impl Into<String>, peer_db: PathBuf) -> Self {
        Self {
            device_name: device_name.into(),
            mode: SyncMode::LocalOnly,
            peer_db,
            auto_sync: true,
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
}

#[derive(Serialize, Deserialize)]
struct Hello {
    endpoint_id: String,
    device_name: String,
    x25519: String,
    ed25519: String,
    pairing_token: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Marks {
    marks: Vec<Watermark>,
}

#[derive(Serialize, Deserialize)]
struct Ack {
    ok: bool,
}

struct Inner {
    endpoint: Endpoint,
    peers: Mutex<PeerDb>,
    store: Mutex<Store>,
    device_name: String,
    poke: Notify,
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
        let inner = Arc::new(Inner {
            endpoint,
            peers: Mutex::new(peers),
            store: Mutex::new(store),
            device_name: opts.device_name,
            poke: Notify::new(),
        });
        spawn_accept(inner.clone());
        if opts.auto_sync {
            spawn_auto(inner.clone());
        }
        Ok(Self { inner })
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

    pub fn pairing_payload(&self) -> Result<String> {
        let identity = lock_store(&self.inner).identity()?;
        let token = random_token()?;
        let expires = unix_now()?.saturating_add(PAIRING_TTL_SECS);
        lock_peers(&self.inner).issue(&token, expires)?;
        let payload = PairingPayload {
            endpoint_id: self.endpoint_id(),
            device_name: self.inner.device_name.clone(),
            x25519: encode_public_key(&identity.x25519),
            ed25519: encode_public_key(&identity.ed25519),
            token,
            expires_unix: expires,
        };
        serde_json::to_string(&payload).map_err(|_| Error::Protocol)
    }

    pub fn identity_card(&self) -> Result<String> {
        let identity = lock_store(&self.inner).identity()?;
        let card = IdentityCard {
            kind: CARD_KIND.into(),
            device_name: self.inner.device_name.clone(),
            endpoint_id: self.endpoint_id(),
            x25519: encode_public_key(&identity.x25519),
            ed25519: encode_public_key(&identity.ed25519),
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
        lock_peers(&self.inner).upsert(
            &card.endpoint_id,
            &card.device_name,
            &member.x25519,
            &member.ed25519,
            None,
        )?;
        let owner = lock_store(&self.inner).identity()?;
        let signature =
            lock_store(&self.inner).sign_endpoint(&self.inner.device_name, &self.endpoint_id())?;
        let invite = ShareInvite {
            kind: INVITE_KIND.into(),
            label: email,
            owner_device_name: self.inner.device_name.clone(),
            owner_endpoint_id: self.endpoint_id(),
            owner_x25519: encode_public_key(&owner.x25519),
            owner_ed25519: encode_public_key(&owner.ed25519),
            owner_signature: encode_signature(&signature),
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
            member.ed25519 == ed25519 && !member.removed && member.role == Role::Owner
        }) {
            return Err(Error::Untrusted);
        }
        lock_store(&self.inner).accept_share_bundle(&invite.bundle)?;
        lock_peers(&self.inner).upsert(
            &invite.owner_endpoint_id,
            &invite.owner_device_name,
            &x25519,
            &ed25519,
            None,
        )
    }

    pub fn accept_pairing(&self, qr: &str) -> Result<()> {
        let payload: PairingPayload = serde_json::from_str(qr).map_err(|_| Error::BadToken)?;
        if payload.expires_unix < unix_now()?
            || payload.endpoint_id.is_empty()
            || payload.token.is_empty()
        {
            return Err(Error::BadToken);
        }
        let x25519 = decode_public_key(&payload.x25519).map_err(|_| Error::BadToken)?;
        let ed25519 = decode_public_key(&payload.ed25519).map_err(|_| Error::BadToken)?;
        lock_peers(&self.inner).upsert(
            &payload.endpoint_id,
            &payload.device_name,
            &x25519,
            &ed25519,
            Some(&payload.token),
        )
    }

    pub fn request_sync(&self) {
        self.inner.poke.notify_one();
    }

    pub async fn sync_with(&self, addr: EndpointAddr) -> Result<ApplyReport> {
        sync_one(&self.inner, addr).await
    }

    pub async fn sync_now(&self) -> Result<Vec<ApplyReport>> {
        sync_all(&self.inner).await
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
    bundle: SyncBundle,
}

async fn bind_endpoint(opts: &NodeOptions) -> Result<Endpoint> {
    let secret = load_endpoint_secret(&opts.peer_db.with_file_name("endpoint.key"))?;
    Endpoint::builder(presets::Minimal)
        .secret_key(secret)
        .relay_mode(relay_mode(&opts.mode))
        .alpns(vec![ALPN.to_vec()])
        .bind()
        .await
        .map_err(net)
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
    tokio::spawn(async move {
        while let Some(incoming) = inner.endpoint.accept().await {
            let inner = inner.clone();
            tokio::spawn(async move {
                let Ok(conn) = incoming.await else {
                    return;
                };
                let remote = conn.remote_id();
                let Ok((send, recv)) = conn.accept_bi().await else {
                    conn.close(VarInt::from_u32(0), b"no-stream");
                    return;
                };
                let _ = tokio::time::timeout(
                    Duration::from_secs(20),
                    exchange(&inner, remote, send, recv),
                )
                .await;
                conn.close(VarInt::from_u32(0), b"done");
            });
        }
    });
}

fn spawn_auto(inner: Arc<Inner>) {
    tokio::spawn(async move {
        loop {
            if inner.endpoint.is_closed() {
                return;
            }
            tokio::select! {
                _ = inner.poke.notified() => {}
                _ = tokio::time::sleep(Duration::from_secs(20)) => {}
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
            let _ = sync_all(&inner).await;
        }
    });
}

async fn sync_all(inner: &Inner) -> Result<Vec<ApplyReport>> {
    let ids = lock_peers(inner).list_ids()?;
    let mine = inner.endpoint.id().to_string();
    let mut reports = Vec::new();
    for id in ids {
        if id == mine {
            continue;
        }
        let Ok(parsed) = id.parse::<EndpointId>() else {
            continue;
        };
        if let Ok(report) = sync_one(inner, EndpointAddr::from(parsed)).await {
            reports.push(report);
        }
    }
    Ok(reports)
}

async fn sync_one(inner: &Inner, addr: EndpointAddr) -> Result<ApplyReport> {
    let conn = tokio::time::timeout(Duration::from_secs(8), inner.endpoint.connect(addr, ALPN))
        .await
        .map_err(|_| net("délai de connexion"))?
        .map_err(net)?;
    let remote = conn.remote_id();
    let (send, recv) = conn.open_bi().await.map_err(net)?;
    let result = tokio::time::timeout(Duration::from_secs(20), exchange(inner, remote, send, recv))
        .await
        .map_err(|_| net("délai de synchro"))?;
    conn.close(VarInt::from_u32(0), b"done");
    result
}

async fn exchange(
    inner: &Inner,
    remote: EndpointId,
    mut send: SendStream,
    mut recv: RecvStream,
) -> Result<ApplyReport> {
    let hello = make_hello(inner, &remote);
    let peer_hello: Hello = roundtrip(&mut send, &mut recv, &hello).await?;
    let peer = authorize(inner, &remote, &peer_hello)?;
    let marks = local_marks(inner, &peer.x25519)?;
    let their_marks: Marks = roundtrip(&mut send, &mut recv, &Marks { marks }).await?;
    let bundle = export_for(inner, &peer.x25519, &their_marks.marks)?;
    let their_bundle: SyncBundle = roundtrip(&mut send, &mut recv, &bundle).await?;
    let report = apply_bundle(inner, &their_bundle);
    let ack = Ack { ok: report.is_ok() };
    let _their_ack: Ack = roundtrip(&mut send, &mut recv, &ack).await?;
    let _ = lock_peers(inner).clear_present_token(&remote.to_string());
    report
}

fn make_hello(inner: &Inner, remote: &EndpointId) -> Hello {
    let identity = lock_store(inner).identity().ok();
    let token = lock_peers(inner)
        .present_token(&remote.to_string())
        .ok()
        .flatten();
    Hello {
        endpoint_id: inner.endpoint.id().to_string(),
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
    }
}

fn authorize(inner: &Inner, remote: &EndpointId, hello: &Hello) -> Result<IdentityPublic> {
    if hello.endpoint_id != remote.to_string() {
        return Err(Error::Untrusted);
    }
    let x25519 = decode_public_key(&hello.x25519).map_err(|_| Error::Untrusted)?;
    let ed25519 = decode_public_key(&hello.ed25519).map_err(|_| Error::Untrusted)?;
    let now = unix_now()?;
    let peers = lock_peers(inner);
    if let Some(known) = peers.get(&hello.endpoint_id)? {
        if known.x25519 != x25519 || known.ed25519 != ed25519 {
            return Err(Error::Untrusted);
        }
        if let Some(token) = &hello.pairing_token {
            let _ = peers.take_live_token(token, now)?;
        }
        return Ok(IdentityPublic { x25519, ed25519 });
    }
    let Some(token) = &hello.pairing_token else {
        return Err(Error::Untrusted);
    };
    if !peers.take_live_token(token, now)? {
        return Err(Error::BadToken);
    }
    peers.upsert(
        &hello.endpoint_id,
        &hello.device_name,
        &x25519,
        &ed25519,
        None,
    )?;
    Ok(IdentityPublic { x25519, ed25519 })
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

fn export_for(inner: &Inner, peer_x: &[u8; 32], marks: &[Watermark]) -> Result<SyncBundle> {
    let store = lock_store(inner);
    let ids = store.vaults_for_member(peer_x)?;
    Ok(store.export_ops_since(&ids, marks)?)
}

fn apply_bundle(inner: &Inner, bundle: &SyncBundle) -> Result<ApplyReport> {
    Ok(lock_store(inner).apply_remote_ops(bundle)?)
}

async fn roundtrip<T, U>(send: &mut SendStream, recv: &mut RecvStream, msg: &T) -> Result<U>
where
    T: Serialize,
    U: for<'de> Deserialize<'de>,
{
    let ((), incoming) = tokio::try_join!(write_frame(send, msg), read_frame(recv))?;
    Ok(incoming)
}

async fn write_frame(send: &mut SendStream, msg: &impl Serialize) -> Result<()> {
    let bytes = serde_json::to_vec(msg).map_err(|_| Error::Protocol)?;
    let len = u32::try_from(bytes.len()).map_err(|_| Error::FrameTooLarge)?;
    send.write_all(&len.to_be_bytes()).await.map_err(net)?;
    send.write_all(&bytes).await.map_err(net)?;
    Ok(())
}

async fn read_frame<T: for<'de> Deserialize<'de>>(recv: &mut RecvStream) -> Result<T> {
    let mut len_buf = [0u8; 4];
    recv.read_exact(&mut len_buf).await.map_err(net)?;
    let len = usize::try_from(u32::from_be_bytes(len_buf)).map_err(|_| Error::FrameTooLarge)?;
    if len > MAX_FRAME {
        return Err(Error::FrameTooLarge);
    }
    let mut buf = vec![0u8; len];
    recv.read_exact(&mut buf).await.map_err(net)?;
    serde_json::from_slice(&buf).map_err(|_| Error::Protocol)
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
