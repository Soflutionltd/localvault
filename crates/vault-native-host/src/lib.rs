pub mod project_identity;
mod error;
mod proto;

use std::collections::HashSet;
use std::future::Future;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
#[cfg(not(unix))]
use tokio::net::{TcpListener, TcpStream};
#[cfg(unix)]
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::oneshot;
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroizing;

#[cfg(unix)]
type IpcStream = UnixStream;
#[cfg(not(unix))]
type IpcStream = TcpStream;

use crate::error::{Error, Result};
use crate::proto::{
    Handshake, Session, desktop_welcome, host_hello, open_sealed, seal, session_key, static_public,
};

pub use crate::error::Error as IpcError;
pub use crate::proto::decode_key;

const PENDING_WAIT: Duration = Duration::from_secs(120);

struct Pending {
    public_key: String,
    decision: oneshot::Sender<bool>,
}

#[derive(Clone)]
pub struct IpcServer {
    trusted: Arc<Mutex<HashSet<[u8; 32]>>>,
    pending: Arc<Mutex<Option<Pending>>>,
}

impl IpcServer {
    pub fn new(trusted: HashSet<[u8; 32]>) -> Self {
        Self {
            trusted: Arc::new(Mutex::new(trusted)),
            pending: Arc::new(Mutex::new(None)),
        }
    }

    pub fn trust(&self, public_key: [u8; 32]) {
        lock(&self.trusted).insert(public_key);
    }

    pub fn untrust(&self, public_key: &[u8; 32]) {
        lock(&self.trusted).remove(public_key);
    }

    pub fn trusted_count(&self) -> usize {
        lock(&self.trusted).len()
    }

    pub fn pending_key(&self) -> Option<String> {
        lock(&self.pending)
            .as_ref()
            .filter(|pending| !pending.decision.is_closed())
            .map(|pending| pending.public_key.clone())
    }

    /// Bind consent to the key on screen and keep it stable until persistence succeeds.
    /// Older clients send no key, in which case they answer the current prompt.
    pub fn decide_host(&self, expected: Option<&str>, accept: bool, hosts: &Path) -> Result<bool> {
        let mut slot = lock(&self.pending);
        let Some(request) = slot.as_ref() else { return Ok(false) };
        if request.decision.is_closed() || expected.is_some_and(|key| request.public_key != key) {
            return Ok(false);
        }
        if accept {
            let bytes = decode_key(&request.public_key)?;
            let mut trusted = load_trusted_hosts(hosts)?;
            trusted.insert(bytes);
            save_trusted_hosts(hosts, &trusted)?;
            self.trust(bytes);
        }
        Ok(slot.take().is_some_and(|request| request.decision.send(accept).is_ok()))
    }

    pub fn decide(&self, accept: bool) -> bool {
        let Some(pending) = lock(&self.pending).take() else {
            return false;
        };
        pending.decision.send(accept).is_ok()
    }

    pub async fn serve<F>(&self, path: &Path, handler: F) -> Result<()>
    where
        F: Fn(Value) -> std::result::Result<Value, String> + Send + Sync + 'static,
    {
        let handler = Arc::new(handler);
        self.serve_async(path, move |request| {
            let handler = handler.clone();
            async move { handler(request) }
        })
        .await
    }

    pub async fn serve_async<F, Fut>(&self, path: &Path, handler: F) -> Result<()>
    where
        F: Fn(Value) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = std::result::Result<Value, String>> + Send + 'static,
    {
        ensure_private_parent(path)?;
        #[cfg(unix)]
        let listener = {
            if path.exists() {
                std::fs::remove_file(path)?;
            }
            let listener = UnixListener::bind(path)?;
            set_mode(path, 0o600)?;
            listener
        };
        #[cfg(not(unix))]
        let listener = {
            let listener = TcpListener::bind("127.0.0.1:0").await?;
            let addr = listener.local_addr()?;
            std::fs::write(path, addr.to_string())?;
            listener
        };
        let handler = Arc::new(handler);
        loop {
            // A cancelled connection or temporary resource shortage must not
            // permanently stop the listener. Keep the same private endpoint.
            let (stream, _) = match listener.accept().await {
                Ok(connection) => connection,
                Err(err) if matches!(err.kind(), std::io::ErrorKind::InvalidInput | std::io::ErrorKind::PermissionDenied) => {
                    return Err(err.into());
                }
                Err(_) => {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    continue;
                }
            };
            let server = self.clone();
            let handler = handler.clone();
            tokio::spawn(async move {
                let _ = server.handle_conn(stream, handler).await;
            });
        }
    }

    async fn handle_conn<F, Fut>(&self, mut stream: IpcStream, handler: Arc<F>) -> Result<()>
    where
        F: Fn(Value) -> Fut,
        Fut: Future<Output = std::result::Result<Value, String>>,
    {
        let hello: Handshake = read_frame(&mut stream).await?;
        let Handshake::Hello {
            static_pub,
            ephemeral_pub,
        } = hello
        else {
            return Err(Error::Protocol);
        };
        let static_key = decode_key(&static_pub)?;
        let host_eph = decode_key(&ephemeral_pub)?;
        let already = lock(&self.trusted).contains(&static_key);
        if !already {
            let (tx, rx) = oneshot::channel();
            *lock(&self.pending) = Some(Pending {
                public_key: static_pub.clone(),
                decision: tx,
            });
            write_frame(&mut stream, &Handshake::Pending).await?;
            let accepted = match tokio::time::timeout(PENDING_WAIT, rx).await {
                Ok(Ok(value)) => value,
                _ => false,
            };
            if !accepted {
                let _ = write_frame(&mut stream, &Handshake::Denied).await;
                return Err(Error::Denied);
            }
        }
        let (welcome, desk_secret, desk_pub) = desktop_welcome()?;
        write_frame(&mut stream, &welcome).await?;
        let shared = desk_secret.diffie_hellman(&PublicKey::from(host_eph));
        let session = session_key(
            shared.as_bytes(),
            &static_key,
            &host_eph,
            desk_pub.as_bytes(),
        )?;
        loop {
            let frame: Value = match read_frame(&mut stream).await {
                Ok(frame) => frame,
                Err(Error::Io(_)) => return Ok(()),
                Err(err) => return Err(err),
            };
            let mut request = open_sealed(&session, &frame)?;
            if let Some(object) = request.as_object_mut() {
                // The key this connection proved, so the app can tell its clients apart; a value
                // the client put there itself is overwritten.
                object.insert(
                    PEER_KEY_FIELD.into(),
                    Value::String(static_key.iter().map(|byte| format!("{byte:02x}")).collect()),
                );
            }
            let response = handler(request)
                .await
                .unwrap_or_else(|message| serde_json::json!({ "ok": false, "error": message }));
            let sealed = seal(&session, &response)?;
            write_frame(&mut stream, &sealed).await?;
        }
    }
}

pub struct IpcClient {
    stream: IpcStream,
    session: Session,
}

impl IpcClient {
    pub async fn connect(path: &Path, static_secret: &StaticSecret) -> Result<Self> {
        #[cfg(unix)]
        let mut stream = UnixStream::connect(path).await?;
        #[cfg(not(unix))]
        let mut stream = {
            let addr = std::fs::read_to_string(path)?;
            TcpStream::connect(addr.trim()).await?
        };
        let (hello, host_secret, host_pub) = host_hello(static_secret)?;
        write_frame(&mut stream, &hello).await?;
        let first: Handshake = read_frame(&mut stream).await?;
        let welcome = match first {
            Handshake::Pending => read_frame(&mut stream).await?,
            other => other,
        };
        let Handshake::Welcome { ephemeral_pub } = welcome else {
            return Err(Error::Denied);
        };
        let desk_eph = decode_key(&ephemeral_pub)?;
        let shared = host_secret.diffie_hellman(&PublicKey::from(desk_eph));
        let session = session_key(
            shared.as_bytes(),
            &static_public(static_secret),
            host_pub.as_bytes(),
            &desk_eph,
        )?;
        Ok(Self { stream, session })
    }

    pub async fn call(&mut self, request: &Value) -> Result<Value> {
        let sealed = seal(&self.session, request)?;
        write_frame(&mut self.stream, &sealed).await?;
        let frame: Value = read_frame(&mut self.stream).await?;
        open_sealed(&self.session, &frame)
    }
}

pub fn localvault_dir() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".localvault")
}

pub fn socket_path() -> PathBuf {
    localvault_dir().join("ipc.sock")
}

pub fn host_key_path() -> PathBuf {
    localvault_dir().join("host.key")
}

pub fn mcp_key_path() -> PathBuf {
    localvault_dir().join("mcp.key")
}

/// Field of every request the server hands to the app: the hex public key the client proved.
pub const PEER_KEY_FIELD: &str = "_ipc_peer_key";

pub fn mcp_pub_path() -> PathBuf {
    localvault_dir().join("mcp.pub")
}

pub fn public_key_of(secret: &StaticSecret) -> [u8; 32] {
    static_public(secret)
}

pub fn trusted_hosts_path() -> PathBuf {
    localvault_dir().join("trusted-hosts.json")
}

pub fn load_or_create_host_key(path: &Path) -> Result<StaticSecret> {
    if path.exists() {
        let bytes = std::fs::read(path)?;
        let seed: [u8; 32] = bytes.try_into().map_err(|_| Error::Protocol)?;
        return Ok(StaticSecret::from(seed));
    }
    let mut seed = Zeroizing::new([0u8; 32]);
    getrandom::fill(seed.as_mut()).map_err(|_| Error::Entropy)?;
    ensure_private_parent(path)?;
    std::fs::write(path, seed.as_slice())?;
    set_mode(path, 0o600)?;
    Ok(StaticSecret::from(*seed))
}

pub fn load_trusted_hosts(path: &Path) -> Result<HashSet<[u8; 32]>> {
    if !path.exists() {
        return Ok(HashSet::new());
    }
    let text = std::fs::read_to_string(path)?;
    let keys: Vec<String> = serde_json::from_str(&text).map_err(|_| Error::Protocol)?;
    let mut set = HashSet::new();
    for key in keys {
        set.insert(decode_key(&key)?);
    }
    Ok(set)
}

pub fn save_trusted_hosts(path: &Path, keys: &HashSet<[u8; 32]>) -> Result<()> {
    let encoded: Vec<String> = keys.iter().map(hex::encode).collect();
    let text = serde_json::to_string_pretty(&encoded).map_err(|_| Error::Protocol)?;
    ensure_private_parent(path)?;
    std::fs::write(path, text)?;
    set_mode(path, 0o600)?;
    Ok(())
}

/// The extension published on the Chrome Web Store (also installed by Brave and Edge from it).
pub const CHROME_STORE_EXTENSION_ID: &str = "dklehdpjfphipppijcanlfhklnammneb";

/// The extension loaded from the repository (its manifest key gives it this id everywhere).
pub const CHROME_DEV_EXTENSION_ID: &str = "lckokhgmkoidgjfglmnjcemmoblbinak";

/// The native messaging manifest Chromium browsers read. The published and the development
/// extensions are always allowed; `extension_id` adds another one (a self-built copy).
pub fn native_manifest(host_path: &Path, extension_id: &str) -> Result<String> {
    if extension_id.len() != 32 || !extension_id.chars().all(|ch| matches!(ch, 'a'..='p')) {
        return Err(Error::Protocol);
    }
    let mut origins: Vec<String> = Vec::new();
    for id in [CHROME_STORE_EXTENSION_ID, CHROME_DEV_EXTENSION_ID, extension_id] {
        let origin = format!("chrome-extension://{id}/");
        if !origins.contains(&origin) {
            origins.push(origin);
        }
    }
    let manifest = serde_json::json!({
        "name": "com.localvault.host",
        "description": "LocalVault",
        "path": host_path,
        "type": "stdio",
        "allowed_origins": origins
    });
    serde_json::to_string_pretty(&manifest).map_err(|_| Error::Protocol)
}

/// The add-on id of the Firefox edition (manifest `browser_specific_settings.gecko.id`).
pub const FIREFOX_EXTENSION_ID: &str = "localvault@soflution.com";

/// The native messaging manifest Firefox reads: same host, but Firefox names allowed add-ons by id.
pub fn native_manifest_firefox(host_path: &Path) -> Result<String> {
    let manifest = serde_json::json!({
        "name": "com.localvault.host",
        "description": "LocalVault",
        "path": host_path,
        "type": "stdio",
        "allowed_extensions": [FIREFOX_EXTENSION_ID]
    });
    serde_json::to_string_pretty(&manifest).map_err(|_| Error::Protocol)
}

pub async fn read_native_message() -> Result<Value> {
    let mut len_buf = [0u8; 4];
    let mut stdin = tokio::io::stdin();
    stdin.read_exact(&mut len_buf).await?;
    let len = usize::try_from(u32::from_ne_bytes(len_buf)).map_err(|_| Error::FrameTooLarge)?;
    if len > 1024 * 1024 {
        return Err(Error::FrameTooLarge);
    }
    let mut buf = vec![0u8; len];
    stdin.read_exact(&mut buf).await?;
    serde_json::from_slice(&buf).map_err(|_| Error::Protocol)
}

pub async fn write_native_message(value: &Value) -> Result<()> {
    let bytes = serde_json::to_vec(value).map_err(|_| Error::Protocol)?;
    let len = u32::try_from(bytes.len()).map_err(|_| Error::FrameTooLarge)?;
    let mut stdout = tokio::io::stdout();
    stdout.write_all(&len.to_ne_bytes()).await?;
    stdout.write_all(&bytes).await?;
    stdout.flush().await?;
    Ok(())
}

async fn read_frame<T: for<'de> serde::Deserialize<'de>>(stream: &mut IpcStream) -> Result<T> {
    let mut len_buf = [0u8; 4];
    stream.read_exact(&mut len_buf).await?;
    let len = usize::try_from(u32::from_be_bytes(len_buf)).map_err(|_| Error::FrameTooLarge)?;
    if len > 8 * 1024 * 1024 {
        return Err(Error::FrameTooLarge);
    }
    let mut buf = vec![0u8; len];
    stream.read_exact(&mut buf).await?;
    serde_json::from_slice(&buf).map_err(|_| Error::Protocol)
}

async fn write_frame(stream: &mut IpcStream, value: &impl serde::Serialize) -> Result<()> {
    let bytes = serde_json::to_vec(value).map_err(|_| Error::Protocol)?;
    let len = u32::try_from(bytes.len()).map_err(|_| Error::FrameTooLarge)?;
    stream.write_all(&len.to_be_bytes()).await?;
    stream.write_all(&bytes).await?;
    stream.flush().await?;
    Ok(())
}

fn ensure_private_parent(path: &Path) -> Result<()> {
    let Some(parent) = path.parent() else {
        return Ok(());
    };
    if parent.exists() {
        return Ok(());
    }
    std::fs::create_dir_all(parent)?;
    set_mode(parent, 0o700)
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> Result<()> {
    let mut perms = std::fs::metadata(path)?.permissions();
    perms.set_mode(mode);
    std::fs::set_permissions(path, perms)?;
    Ok(())
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) -> Result<()> {
    Ok(())
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|err| err.into_inner())
}

#[cfg(test)]
mod consent_tests {
    use super::{IpcServer, Pending, lock, oneshot};

    #[test]
    fn only_the_prompted_key_can_be_approved_or_refused() {
        let server = IpcServer::new(Default::default());
        let (decision, mut answer) = oneshot::channel();
        let key = hex::encode([1u8; 32]);
        *lock(&server.pending) = Some(Pending { public_key: key.clone(), decision });
        let file = std::env::temp_dir().join(format!("localvault-unused-hosts-{}", std::process::id()));
        for accept in [false, true] {
            assert!(!server.decide_host(Some("older"), accept, &file).unwrap());
            assert_eq!(server.pending_key().as_deref(), Some(key.as_str()));
            assert_eq!(server.trusted_count(), 0);
        }
        assert!(server.decide_host(Some(&key), false, &file).unwrap());
        assert!(!answer.try_recv().unwrap());
        assert!(server.pending_key().is_none());
        assert!(!file.exists());
    }
}
