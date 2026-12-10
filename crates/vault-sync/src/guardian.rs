use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use iroh::endpoint::presets;
use iroh::{Endpoint, RelayMode};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use vault_core::{Store, decode_public_key, encode_public_key, sha256, verify_signature};

use crate::error::{Error, Result, net};
use crate::peers::{GuardianRecord, GuardianUpsert};
use crate::{
    CONNECT_TIMEOUT, Inner, SyncMode, WireCodec, build_endpoint_addr, lock_peers, lock_store,
    parse_card, random_token, read_frame, relay_mode, select_pairing_addrs, unix_now, write_frame,
};

pub(crate) const ALPN_GUARDIAN: &[u8] = b"localvault/guardian/1";
pub const MAX_GUARDIAN_BLOB_BYTES: usize = 64 * 1024 * 1024;
const GUARDIAN_RESTORE_KIND: &str = "localvault-guardian-restore";
const GUARDIAN_RESTORE_TTL_SECS: u64 = 10 * 60;
const GUARDIAN_EXCHANGE_TIMEOUT: Duration = Duration::from_secs(90);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuardianSummary {
    pub endpoint_id: String,
    pub label: String,
    pub device_name: String,
    pub enrolled_unix: u64,
    pub last_pushed_unix: Option<u64>,
    pub last_blob_bytes: Option<u64>,
    pub last_error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuardianPushResult {
    pub endpoint_id: String,
    pub label: String,
    pub ok: bool,
    pub bytes: Option<u64>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuardedVaultSummary {
    pub owner_ed25519_hex: String,
    pub owner_label: String,
    pub size_bytes: u64,
    pub updated_unix: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuardianRestorePayload {
    pub kind: String,
    pub guardian_endpoint_id: String,
    #[serde(default)]
    pub guardian_addrs: Vec<String>,
    pub guardian_name: String,
    pub owner_ed25519: String,
    pub owner_label: String,
    pub restore_token: String,
    pub expires_unix: u64,
}

#[derive(Serialize, Deserialize)]
enum GuardianRequest {
    Store {
        owner_ed25519: [u8; 32],
        owner_label: String,
        timestamp_unix: u64,
        signature: Vec<u8>,
        blob: Vec<u8>,
    },
    Delete {
        owner_ed25519: [u8; 32],
        timestamp_unix: u64,
        signature: Vec<u8>,
    },
    Fetch {
        owner_ed25519: [u8; 32],
        restore_token: String,
    },
}

#[derive(Serialize, Deserialize)]
enum GuardianResponse {
    Ok,
    Blob { bytes: Vec<u8> },
    Error { message: String },
}

pub fn parse_guardian_restore_qr(raw: &str) -> Result<GuardianRestorePayload> {
    let payload: GuardianRestorePayload =
        serde_json::from_str(raw.trim()).map_err(|_| Error::BadToken)?;
    if payload.kind != GUARDIAN_RESTORE_KIND
        || payload.guardian_endpoint_id.is_empty()
        || payload.owner_ed25519.is_empty()
        || payload.restore_token.is_empty()
    {
        return Err(Error::BadToken);
    }
    let _ = decode_public_key(&payload.owner_ed25519)?;
    Ok(payload)
}

pub(crate) fn enroll_guardian(
    inner: &Inner,
    card_json: &str,
    label: &str,
) -> Result<GuardianSummary> {
    let card = parse_card(card_json)?;
    if card.endpoint_id == inner.endpoint.id().to_string() {
        return Err(Error::Net(
            "impossible de vous choisir comme propre proche gardien".into(),
        ));
    }
    let ed25519 = decode_public_key(&card.ed25519)?;
    let x25519 = decode_public_key(&card.x25519)?;
    let now = unix_now()?;
    let clean_label = if label.trim().is_empty() {
        card.device_name.clone()
    } else {
        label.trim().to_string()
    };
    lock_peers(inner).upsert_guardian(GuardianUpsert {
        endpoint_id: &card.endpoint_id,
        label: &clean_label,
        device_name: &card.device_name,
        ed25519: &ed25519,
        x25519: &x25519,
        addrs: &card.addrs,
        enrolled_unix: now,
    })?;
    let rec = lock_peers(inner)
        .get_guardian(&card.endpoint_id)?
        .ok_or(Error::Untrusted)?;
    Ok(guardian_summary(rec))
}

pub(crate) fn list_guardians(inner: &Inner) -> Result<Vec<GuardianSummary>> {
    Ok(lock_peers(inner)
        .list_guardians()?
        .into_iter()
        .map(guardian_summary)
        .collect())
}

pub(crate) fn list_guarded_vaults(inner: &Inner) -> Result<Vec<GuardedVaultSummary>> {
    Ok(lock_peers(inner)
        .list_guarded_vaults()?
        .into_iter()
        .map(|row| GuardedVaultSummary {
            owner_ed25519_hex: row.owner_ed25519_hex,
            owner_label: row.owner_label,
            size_bytes: row.size_bytes,
            updated_unix: row.updated_unix,
        })
        .collect())
}

pub(crate) fn delete_guarded_vault(inner: &Inner, owner_ed25519_hex: &str) -> Result<()> {
    if let Some(record) = lock_peers(inner).remove_guarded_vault(owner_ed25519_hex)? {
        let path = inner.guardian_dir.join(&record.blob_filename);
        let _ = fs::remove_file(path);
    }
    Ok(())
}

pub(crate) fn create_guardian_restore_qr(inner: &Inner, owner_ed25519_hex: &str) -> Result<String> {
    let record = lock_peers(inner)
        .get_guarded_vault(owner_ed25519_hex)?
        .ok_or(Error::Untrusted)?;
    let token = random_token()?;
    let expires = unix_now()?.saturating_add(GUARDIAN_RESTORE_TTL_SECS);
    lock_peers(inner).issue_guardian_restore_token(&token, owner_ed25519_hex, expires)?;
    let payload = GuardianRestorePayload {
        kind: GUARDIAN_RESTORE_KIND.into(),
        guardian_endpoint_id: inner.endpoint.id().to_string(),
        guardian_addrs: select_pairing_addrs(&inner.endpoint.addr()),
        guardian_name: inner.device_name.clone(),
        owner_ed25519: record.owner_ed25519_hex,
        owner_label: record.owner_label,
        restore_token: token,
        expires_unix: expires,
    };
    serde_json::to_string(&payload).map_err(|_| Error::Protocol)
}

pub(crate) async fn push_all_guardians(inner: &Arc<Inner>) -> Result<Vec<GuardianPushResult>> {
    let guardians = lock_peers(inner).list_guardians()?;
    if guardians.is_empty() {
        return Ok(Vec::new());
    }

    let inner_export = Arc::clone(inner);
    let (owner_ed25519, owner_label, blob, timestamp_unix, signature) =
        tokio::task::spawn_blocking(move || -> Result<_> {
            let store = lock_store(&inner_export);
            let identity = store.identity()?;
            let blob = store.export_auto_backup()?;
            if blob.len() > MAX_GUARDIAN_BLOB_BYTES {
                return Err(Error::FrameTooLarge);
            }
            let ts = unix_now()?;
            let digest = sha256(&blob);
            let msg = store_blob_message(&identity.ed25519, ts, &digest);
            let sig = store.sign_message(&msg)?;
            Ok((
                identity.ed25519,
                inner_export.device_name.clone(),
                blob,
                ts,
                sig.to_vec(),
            ))
        })
        .await
        .map_err(|err| net(format!("tâche sauvegarde gardien : {err}")))??;

    let blob_len = blob.len() as u64;
    let mut results = Vec::with_capacity(guardians.len());
    for guardian in guardians {
        let req = GuardianRequest::Store {
            owner_ed25519,
            owner_label: owner_label.clone(),
            timestamp_unix,
            signature: signature.clone(),
            blob: blob.clone(),
        };
        match send_guardian_request(inner, &guardian, &req).await {
            Ok(GuardianResponse::Ok) => {
                let _ = lock_peers(inner).record_guardian_push(
                    &guardian.endpoint_id,
                    Some(timestamp_unix),
                    Some(blob_len),
                    None,
                );
                results.push(GuardianPushResult {
                    endpoint_id: guardian.endpoint_id,
                    label: guardian.label,
                    ok: true,
                    bytes: Some(blob_len),
                    error: None,
                });
            }
            Ok(GuardianResponse::Error { message }) => {
                let _ = lock_peers(inner).record_guardian_push(
                    &guardian.endpoint_id,
                    None,
                    None,
                    Some(&message),
                );
                results.push(GuardianPushResult {
                    endpoint_id: guardian.endpoint_id,
                    label: guardian.label,
                    ok: false,
                    bytes: None,
                    error: Some(message),
                });
            }
            Ok(GuardianResponse::Blob { .. }) => {
                let msg = "réponse inattendue du gardien".to_string();
                let _ = lock_peers(inner).record_guardian_push(
                    &guardian.endpoint_id,
                    None,
                    None,
                    Some(&msg),
                );
                results.push(GuardianPushResult {
                    endpoint_id: guardian.endpoint_id,
                    label: guardian.label,
                    ok: false,
                    bytes: None,
                    error: Some(msg),
                });
            }
            Err(err) => {
                let msg = err.to_string();
                let _ = lock_peers(inner).record_guardian_push(
                    &guardian.endpoint_id,
                    None,
                    None,
                    Some(&msg),
                );
                results.push(GuardianPushResult {
                    endpoint_id: guardian.endpoint_id,
                    label: guardian.label,
                    ok: false,
                    bytes: None,
                    error: Some(msg),
                });
            }
        }
    }
    Ok(results)
}

pub(crate) async fn revoke_guardian(inner: &Arc<Inner>, endpoint_id: &str) -> Result<()> {
    let existing = lock_peers(inner).get_guardian(endpoint_id)?;
    if let Some(guardian) = existing {
        // Best-effort signed remote wipe on the guardian before removing locally.
        if let Ok((owner_ed25519, ts, sig)) = (|| -> Result<_> {
            let store = lock_store(inner);
            let id = store.identity()?;
            let ts = unix_now()?;
            let msg = delete_blob_message(&id.ed25519, ts);
            let sig = store.sign_message(&msg)?;
            Ok((id.ed25519, ts, sig.to_vec()))
        })() {
            let req = GuardianRequest::Delete {
                owner_ed25519,
                timestamp_unix: ts,
                signature: sig,
            };
            let _ = send_guardian_request(inner, &guardian, &req).await;
        }
        let _ = lock_peers(inner).remove_guardian(endpoint_id)?;
    }
    Ok(())
}

/// Runs on a brand-new device (with no local vault yet) to download an encrypted `.lvbk`
/// backup directly from a trusted guardian peer using their one-time restore QR payload.
pub async fn fetch_backup_from_guardian(restore_qr: &str, mode: SyncMode) -> Result<Vec<u8>> {
    let payload = parse_guardian_restore_qr(restore_qr)?;
    let owner_ed25519 = decode_public_key(&payload.owner_ed25519)?;
    let addr = build_endpoint_addr(&payload.guardian_endpoint_id, &payload.guardian_addrs)?;

    let endpoint = match &mode {
        SyncMode::Relay => Endpoint::builder(presets::N0)
            .relay_mode(RelayMode::Default)
            .bind()
            .await
            .map_err(net)?,
        SyncMode::LocalOnly | SyncMode::CustomRelay(_) => Endpoint::builder(presets::Minimal)
            .relay_mode(relay_mode(&mode))
            .bind()
            .await
            .map_err(net)?,
    };

    let fetch_res = async {
        let conn = tokio::time::timeout(CONNECT_TIMEOUT, endpoint.connect(addr, ALPN_GUARDIAN))
            .await
            .map_err(|_| net("délai de connexion au proche gardien"))?
            .map_err(net)?;
        let (mut send, mut recv) = conn.open_bi().await.map_err(net)?;
        let req = GuardianRequest::Fetch {
            owner_ed25519,
            restore_token: payload.restore_token,
        };
        tokio::time::timeout(GUARDIAN_EXCHANGE_TIMEOUT, async {
            write_frame(&mut send, &req, WireCodec::PostcardV2).await?;
            let _ = send.finish();
            let resp: GuardianResponse = read_frame(&mut recv, WireCodec::PostcardV2).await?;
            match resp {
                GuardianResponse::Blob { bytes } => {
                    Store::inspect_backup(&bytes)?;
                    Ok(bytes)
                }
                GuardianResponse::Error { message } => Err(Error::Net(message)),
                GuardianResponse::Ok => Err(Error::Protocol),
            }
        })
        .await
        .map_err(|_| net("délai de récupération dépassé"))?
    }
    .await;

    endpoint.close().await;
    fetch_res
}

pub(crate) async fn handle_guardian_connection(
    inner: Arc<Inner>,
    conn: iroh::endpoint::Connection,
) -> Result<()> {
    let (mut send, mut recv) = conn.accept_bi().await.map_err(net)?;
    let req: GuardianRequest = read_frame(&mut recv, WireCodec::PostcardV2).await?;
    let resp = match req {
        GuardianRequest::Store {
            owner_ed25519,
            owner_label,
            timestamp_unix,
            signature,
            blob,
        } => handle_store_blob(
            &inner,
            owner_ed25519,
            owner_label,
            timestamp_unix,
            &signature,
            &blob,
        ),
        GuardianRequest::Delete {
            owner_ed25519,
            timestamp_unix,
            signature,
        } => handle_delete_blob(&inner, owner_ed25519, timestamp_unix, &signature),
        GuardianRequest::Fetch {
            owner_ed25519,
            restore_token,
        } => handle_fetch_blob(&inner, owner_ed25519, &restore_token),
    };
    write_frame(&mut send, &resp, WireCodec::PostcardV2).await?;
    let _ = send.finish();
    let _ = conn.closed().await;
    Ok(())
}

fn handle_store_blob(
    inner: &Inner,
    owner_ed25519: [u8; 32],
    owner_label: String,
    timestamp_unix: u64,
    signature: &[u8],
    blob: &[u8],
) -> GuardianResponse {
    if blob.is_empty() || blob.len() > MAX_GUARDIAN_BLOB_BYTES {
        return GuardianResponse::Error {
            message: "taille de sauvegarde refusée".into(),
        };
    }
    if Store::inspect_backup(blob).is_err() {
        return GuardianResponse::Error {
            message: "format de sauvegarde LVBK invalide".into(),
        };
    }
    let Ok(sig_arr) = <[u8; 64]>::try_from(signature) else {
        return GuardianResponse::Error {
            message: "signature invalide".into(),
        };
    };
    let digest = sha256(blob);
    let msg = store_blob_message(&owner_ed25519, timestamp_unix, &digest);
    if verify_signature(&owner_ed25519, &msg, &sig_arr).is_err() {
        return GuardianResponse::Error {
            message: "signature de dépôt rejetée".into(),
        };
    }
    let owner_hex = encode_public_key(&owner_ed25519);
    let filename = format!("{owner_hex}.lvbk");
    if let Err(err) = write_atomic_blob(&inner.guardian_dir, &filename, blob) {
        return GuardianResponse::Error {
            message: err.to_string(),
        };
    }
    let clean_label = if owner_label.trim().is_empty() {
        "Proche LocalVault".to_string()
    } else {
        owner_label.trim().chars().take(80).collect()
    };
    let now = unix_now().unwrap_or(timestamp_unix);
    if let Err(err) = lock_peers(inner).upsert_guarded_vault(
        &owner_hex,
        &clean_label,
        &filename,
        blob.len() as u64,
        now,
    ) {
        return GuardianResponse::Error {
            message: err.to_string(),
        };
    }
    inner
        .change_tx
        .send_modify(|rev| *rev = rev.saturating_add(1));
    GuardianResponse::Ok
}

fn handle_delete_blob(
    inner: &Inner,
    owner_ed25519: [u8; 32],
    timestamp_unix: u64,
    signature: &[u8],
) -> GuardianResponse {
    let Ok(sig_arr) = <[u8; 64]>::try_from(signature) else {
        return GuardianResponse::Error {
            message: "signature invalide".into(),
        };
    };
    let msg = delete_blob_message(&owner_ed25519, timestamp_unix);
    if verify_signature(&owner_ed25519, &msg, &sig_arr).is_err() {
        return GuardianResponse::Error {
            message: "signature de révocation rejetée".into(),
        };
    }
    let owner_hex = encode_public_key(&owner_ed25519);
    if let Err(err) = delete_guarded_vault(inner, &owner_hex) {
        return GuardianResponse::Error {
            message: err.to_string(),
        };
    }
    inner
        .change_tx
        .send_modify(|rev| *rev = rev.saturating_add(1));
    GuardianResponse::Ok
}

fn handle_fetch_blob(
    inner: &Inner,
    owner_ed25519: [u8; 32],
    restore_token: &str,
) -> GuardianResponse {
    let owner_hex = encode_public_key(&owner_ed25519);
    let now = match unix_now() {
        Ok(ts) => ts,
        Err(err) => {
            return GuardianResponse::Error {
                message: err.to_string(),
            };
        }
    };
    let allowed = lock_peers(inner)
        .take_guardian_restore_token(restore_token, &owner_hex, now)
        .unwrap_or(false);
    if !allowed {
        return GuardianResponse::Error {
            message: "jeton de restauration expiré ou invalide".into(),
        };
    }
    let record = match lock_peers(inner).get_guarded_vault(&owner_hex) {
        Ok(Some(rec)) => rec,
        _ => {
            return GuardianResponse::Error {
                message: "sauvegarde introuvable chez ce gardien".into(),
            };
        }
    };
    let path = inner.guardian_dir.join(&record.blob_filename);
    match fs::read(&path) {
        Ok(bytes) => GuardianResponse::Blob { bytes },
        Err(err) => GuardianResponse::Error {
            message: format!("lecture sauvegarde impossible : {err}"),
        },
    }
}

async fn send_guardian_request(
    inner: &Inner,
    guardian: &GuardianRecord,
    req: &GuardianRequest,
) -> Result<GuardianResponse> {
    let addr = build_endpoint_addr(&guardian.endpoint_id, &guardian.addrs)?;
    let conn = tokio::time::timeout(CONNECT_TIMEOUT, inner.endpoint.connect(addr, ALPN_GUARDIAN))
        .await
        .map_err(|_| net("délai de connexion au proche gardien"))?
        .map_err(net)?;
    let (mut send, mut recv) = conn.open_bi().await.map_err(net)?;
    tokio::time::timeout(GUARDIAN_EXCHANGE_TIMEOUT, async {
        write_frame(&mut send, req, WireCodec::PostcardV2).await?;
        let _ = send.finish();
        read_frame::<GuardianResponse>(&mut recv, WireCodec::PostcardV2).await
    })
    .await
    .map_err(|_| net("délai d'échange avec le proche gardien"))?
}

fn write_atomic_blob(dir: &Path, filename: &str, bytes: &[u8]) -> Result<()> {
    fs::create_dir_all(dir).map_err(|err| Error::Db(err.to_string()))?;
    let tmp = dir.join(format!(".tmp-{}.lvbk", Uuid::new_v4()));
    let final_path = dir.join(filename);
    let write_res = (|| -> std::io::Result<()> {
        let mut f = File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(Error::Db(err.to_string()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    if let Err(err) = fs::rename(&tmp, &final_path) {
        let _ = fs::remove_file(&tmp);
        return Err(Error::Db(err.to_string()));
    }
    Ok(())
}

fn store_blob_message(owner_ed25519: &[u8; 32], timestamp_unix: u64, digest: &[u8; 32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(28 + 32 + 8 + 32);
    out.extend_from_slice(b"localvault-guardian-store-v1");
    out.extend_from_slice(owner_ed25519);
    out.extend_from_slice(&timestamp_unix.to_be_bytes());
    out.extend_from_slice(digest);
    out
}

fn delete_blob_message(owner_ed25519: &[u8; 32], timestamp_unix: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(29 + 32 + 8);
    out.extend_from_slice(b"localvault-guardian-delete-v1");
    out.extend_from_slice(owner_ed25519);
    out.extend_from_slice(&timestamp_unix.to_be_bytes());
    out
}

fn guardian_summary(rec: GuardianRecord) -> GuardianSummary {
    GuardianSummary {
        endpoint_id: rec.endpoint_id,
        label: rec.label,
        device_name: rec.device_name,
        enrolled_unix: rec.enrolled_unix,
        last_pushed_unix: rec.last_pushed_unix,
        last_blob_bytes: rec.last_blob_bytes,
        last_error: rec.last_error,
    }
}
