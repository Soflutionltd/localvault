use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use uuid::Uuid;
use vault_core::{AccountGuardRecord, ApplyReport, SyncBundle, encode_public_key};

use crate::error::{Error, Result};
use crate::{Inner, lock_peers, lock_store};

const DELTA_EXT: &str = "lvdelta";
const DELTA_VERSION: u32 = 1;
const MAX_DELTA_BYTES: u64 = 160 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct DeltaFile {
    version: u32,
    sender_ed25519: String,
    created_unix_ms: u64,
    bundle: SyncBundle,
    /// The account's two-factor state, sealed for each of the sender's own devices.
    #[serde(default)]
    account_guards: Vec<AccountGuardRecord>,
}

/// Performs one atomic pull + push cycle against the configured local/cloud sync folder.
///
/// Works with iCloud Drive, Google Drive, Dropbox, OneDrive, Syncthing, NAS or any synced
/// directory without ever sharing the raw SQLite database file: only immutable end-to-end
/// encrypted `.lvdelta` bundles are exchanged and merged through `vault-core` CRDT rules.
pub(crate) fn sync_folder_once(inner: &Inner) -> Result<ApplyReport> {
    let Some(root_dir) = inner
        .sync_folder
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clone()
    else {
        return Ok(ApplyReport::default());
    };
    let deltas_dir = root_dir.join("deltas");
    fs::create_dir_all(&deltas_dir).map_err(|err| Error::Db(err.to_string()))?;
    let folder_key = root_dir.display().to_string();

    let report = pull_deltas(inner, &folder_key, &deltas_dir)?;
    push_deltas(inner, &folder_key, &deltas_dir)?;
    Ok(report)
}

fn pull_deltas(inner: &Inner, folder_key: &str, deltas_dir: &Path) -> Result<ApplyReport> {
    let entries = fs::read_dir(deltas_dir).map_err(|err| Error::Db(err.to_string()))?;
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        if path.extension().and_then(|e| e.to_str()) != Some(DELTA_EXT) {
            continue;
        }
        files.push((name.to_string(), path));
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut total = ApplyReport::default();
    let mut changed = false;

    for (filename, path) in files {
        let already_applied = lock_peers(inner).is_folder_file_applied(folder_key, &filename)?;
        if already_applied {
            continue;
        }
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        if meta.len() == 0 || meta.len() > MAX_DELTA_BYTES {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            // Cloud provider may still be downloading the file; retry on next tick.
            continue;
        };
        // Legacy JSON is read only. A damaged envelope never falls back to JSON.
        let opened;
        let plain = if bytes.starts_with(b"LVD2") {
            let Ok(result) = lock_store(inner).open_folder_delta(&bytes) else {
                continue;
            };
            opened = result;
            opened.as_slice()
        } else {
            bytes.as_slice()
        };
        let Ok(delta) = serde_json::from_slice::<DeltaFile>(plain) else {
            continue;
        };
        if delta.version != DELTA_VERSION {
            continue;
        }

        {
            // Records for other devices, or not from one of this person's devices, are left;
            // a forged one is skipped like any unreadable delta.
            let mut store = lock_store(inner);
            for guard in &delta.account_guards {
                if store.apply_account_guard(guard).unwrap_or(false) {
                    changed = true;
                }
            }
        }
        let apply_result = lock_store(inner).apply_remote_ops(&delta.bundle);
        match apply_result {
            Ok(rep) => {
                let now = unix_now_secs();
                lock_peers(inner).mark_folder_file_applied(folder_key, &filename, now)?;
                total.applied_ops += rep.applied_ops;
                total.conflicts.extend(rep.conflicts);
                if rep.applied_ops > 0 || !delta.bundle.wrapped_keys.is_empty() {
                    changed = true;
                }
            }
            Err(vault_core::Error::AccessDenied) => {
                // Bundle belongs to a vault we are not yet a member of; skip without failing
                // so it can be applied automatically once membership/wrapped key arrives.
                continue;
            }
            Err(_) => {
                continue;
            }
        }
    }

    if changed {
        inner
            .change_tx
            .send_modify(|rev| *rev = rev.saturating_add(1));
    }
    Ok(total)
}

fn push_deltas(inner: &Inner, folder_key: &str, deltas_dir: &Path) -> Result<()> {
    let marks = lock_peers(inner).folder_marks(folder_key)?;
    let last_meta_hash = lock_peers(inner).folder_meta_hash(folder_key)?;

    let (files, current_marks, meta_hash) = {
        let store = lock_store(inner);
        let vaults = store.member_vaults()?;
        let ids = vaults.iter().map(|v| v.id).collect::<Vec<_>>();
        let current_marks = store.watermarks()?;
        let meta = store.export_ops_since(&ids, &current_marks)?;
        let meta_hash = format!("v2:{}:g{}", compute_meta_hash(&meta), store.account_guard_updated_at()?);
        let changed = last_meta_hash.as_ref() != Some(&meta_hash);
        let mut files = Vec::new();
        for vault in vaults {
            // A new member cannot decrypt old envelopes. Replay signed operations
            // on a membership change, even if the previous folder cursor was current.
            let bundle = store.export_ops_since(&[vault.id], if changed { &[] } else { &marks })?;
            if !changed && bundle.ops.is_empty() {
                continue;
            }
            let mut payload = DeltaFile {
                version: DELTA_VERSION,
                sender_ed25519: encode_public_key(&store.identity()?.ed25519),
                created_unix_ms: unix_now_ms(),
                bundle,
                account_guards: if vault.kind == vault_core::VaultKind::Personal {
                    store.account_guards_for_own_devices()?
                } else {
                    Vec::new()
                },
            };
            // Split long histories at operation boundaries. A single attachment can
            // exceed the old 16 MiB limit, especially with JSON byte arrays.
            let mut size = 0;
            let mut ops = std::mem::take(&mut payload.bundle.ops).into_iter().peekable();
            loop {
                while let Some(op) = ops.peek() {
                    if size > 0 && size + op.payload.len() > 32 * 1024 * 1024 { break; }
                    size += op.payload.len();
                    payload.bundle.ops.extend(ops.next());
                }
                let plain = serde_json::to_vec(&payload).map_err(|_| Error::Protocol)?;
                let bytes = store.seal_folder_delta(vault.id, &plain)?;
                if bytes.len() as u64 > MAX_DELTA_BYTES {
                    return Err(Error::FrameTooLarge);
                }
                files.push(bytes);
                if ops.peek().is_none() { break; }
                payload.bundle.ops.clear();
                size = 0;
            }
        }
        (files, current_marks, meta_hash)
    };
    for bytes in files {
        let id = Uuid::new_v4();
        let filename = format!("{}-{id}.{DELTA_EXT}", unix_now_ms());
        let tmp = deltas_dir.join(format!(".{id}.tmp"));
        let write = || -> std::io::Result<()> {
            let mut file = File::create_new(&tmp)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            fs::rename(&tmp, deltas_dir.join(&filename))
        };
        write().map_err(|err| Error::Db(err.to_string()))?;
        lock_peers(inner).mark_folder_file_applied(folder_key, &filename, unix_now_secs())?;
    }

    let peers = lock_peers(inner);
    peers.set_folder_marks(folder_key, &current_marks)?;
    peers.set_folder_meta_hash(folder_key, &meta_hash)?;
    Ok(())
}

/// Computes a deterministic fingerprint over the bundle's non-op metadata so newly created
/// vaults, member enrollments or key rotations trigger an export even with 0 new ops.
fn compute_meta_hash(bundle: &SyncBundle) -> String {
    let mut parts: Vec<String> = Vec::new();
    for v in &bundle.vaults {
        parts.push(format!("v:{}:{}:{}", v.id, v.key_version, v.name));
    }
    for m in &bundle.members {
        parts.push(format!(
            "m:{}:{}:{:?}:{}",
            m.vault_id,
            encode_public_key(&m.ed25519),
            m.role,
            m.removed
        ));
    }
    for w in &bundle.wrapped_keys {
        parts.push(format!(
            "w:{}:{}:{}",
            w.vault_id,
            w.key_version,
            encode_public_key(&w.member_x25519)
        ));
    }
    for l in &bundle.labels {
        parts.push(format!(
            "l:{}:{}:{}",
            l.vault_id,
            encode_public_key(&l.ed25519),
            l.label
        ));
    }
    for details in &bundle.vault_details {
        parts.push(format!("d:{:?}", details.signature));
    }
    for transfer in &bundle.transfers {
        parts.push(format!("t:{:?}", transfer.signature));
    }
    parts.sort();
    // FNV-1a 64-bit over sorted canonical strings is sufficient for local dirty detection.
    let mut hash: u64 = 0xcbf29ce484222325;
    for part in parts {
        for byte in part.as_bytes() {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
        hash ^= b'\n' as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

fn unix_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

fn unix_now_secs() -> u64 {
    unix_now_ms() / 1000
}
