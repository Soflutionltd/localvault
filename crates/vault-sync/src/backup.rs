use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{Error, Result};
use crate::{Inner, lock_store};

const BACKUP_SUBDIR: &str = "backups";
const BACKUP_PREFIX: &str = "localvault-";
const BACKUP_EXT: &str = "lvbk";
pub const DEFAULT_KEEP_SNAPSHOTS: usize = 5;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderBackupEntry {
    pub filename: String,
    pub path: String,
    pub size_bytes: u64,
    pub modified_unix: u64,
}

/// Writes an atomic LVBK v2 snapshot into `<root_dir>/backups/localvault-<epoch_ms>.lvbk`
/// and rotates older snapshots so the latest `keep_count` snapshots remain intact.
pub(crate) fn write_auto_backup_to_folder(
    inner: &Inner,
    root_dir: &Path,
    keep_count: usize,
) -> Result<FolderBackupEntry> {
    let bytes = lock_store(inner).export_auto_backup()?;
    let backup_dir = root_dir.join(BACKUP_SUBDIR);
    fs::create_dir_all(&backup_dir).map_err(|err| Error::Db(err.to_string()))?;

    let now_ms = unix_now_ms();
    let filename = format!("{BACKUP_PREFIX}{now_ms:016}.lvbk");
    let final_path = backup_dir.join(&filename);
    let tmp_path = backup_dir.join(format!(".tmp-{}.lvbk", Uuid::new_v4()));

    let write_res = (|| -> std::io::Result<()> {
        let mut file = File::create(&tmp_path)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(Error::Db(err.to_string()));
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600));
    }

    if let Err(err) = fs::rename(&tmp_path, &final_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(Error::Db(err.to_string()));
    }

    rotate_backups(&backup_dir, keep_count.max(1));

    Ok(FolderBackupEntry {
        filename,
        path: final_path.display().to_string(),
        size_bytes: bytes.len() as u64,
        modified_unix: now_ms / 1000,
    })
}

/// Lists all `.lvbk` snapshots inside `<root_dir>/backups/`, newest first.
pub fn list_folder_backups(root_dir: &Path) -> Vec<FolderBackupEntry> {
    let backup_dir = root_dir.join(BACKUP_SUBDIR);
    let Ok(entries) = fs::read_dir(&backup_dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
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
        if path.extension().and_then(|e| e.to_str()) != Some(BACKUP_EXT) {
            continue;
        }
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        let modified_unix = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        out.push(FolderBackupEntry {
            filename: name.to_string(),
            path: path.display().to_string(),
            size_bytes: meta.len(),
            modified_unix,
        });
    }
    out.sort_by(|a, b| b.filename.cmp(&a.filename));
    out
}

fn rotate_backups(backup_dir: &Path, keep_count: usize) {
    let Ok(entries) = fs::read_dir(backup_dir) else {
        return;
    };
    let mut managed: Vec<(String, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with(BACKUP_PREFIX) && name.ends_with(".lvbk") {
            managed.push((name.to_string(), path));
        }
    }
    managed.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, old_path) in managed.into_iter().skip(keep_count) {
        let _ = fs::remove_file(old_path);
    }
}

fn unix_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
