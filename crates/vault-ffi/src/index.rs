use std::path::Path;

use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::VaultError;

pub const INDEX_MAGIC: &[u8] = b"LVIX";
const AAD: &[u8] = b"localvault-index-v1";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct IndexEntry {
    pub id: String,
    pub domain: String,
    pub username: String,
    pub password: String,
    pub totp_secret: Option<String>,
}

pub fn write_index(directory: &Path, key: &[u8], entries: &[IndexEntry]) -> Result<(), VaultError> {
    if key.len() != 32 {
        return Err(VaultError::Message {
            message: "clé d'index invalide".into(),
        });
    }
    std::fs::create_dir_all(directory).map_err(|err| VaultError::Message { message: err.to_string() })?;
    let mut nonce = [0u8; 12];
    getrandom::fill(&mut nonce).map_err(|_| VaultError::Message {
        message: "entropie indisponible".into(),
    })?;
    let plain = serde_json::to_vec(entries).map_err(|err| VaultError::Message { message: err.to_string() })?;
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| VaultError::Message {
        message: "clé d'index invalide".into(),
    })?;
    let body = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload { msg: &plain, aad: AAD },
        )
        .map_err(|_| VaultError::Message {
            message: "chiffrement de l'index impossible".into(),
        })?;
    let mut file = Vec::with_capacity(4 + 1 + nonce.len() + body.len());
    file.extend_from_slice(INDEX_MAGIC);
    file.push(1);
    file.extend_from_slice(&nonce);
    file.extend_from_slice(&body);
    let path = directory.join("autofill.idx");
    std::fs::write(&path, &file).map_err(|err| VaultError::Message { message: err.to_string() })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&path)
            .map_err(|err| VaultError::Message { message: err.to_string() })?
            .permissions();
        perms.set_mode(0o600);
        std::fs::set_permissions(&path, perms).map_err(|err| VaultError::Message { message: err.to_string() })?;
    }
    let _ = Zeroizing::new(plain);
    Ok(())
}

#[cfg(test)]
pub fn read_index(bytes: &[u8], key: &[u8]) -> Result<Vec<IndexEntry>, VaultError> {
    if key.len() != 32 || bytes.len() < 4 + 1 + 12 + 16 || &bytes[..4] != INDEX_MAGIC || bytes[4] != 1 {
        return Err(VaultError::Message {
            message: "index illisible".into(),
        });
    }
    let nonce = &bytes[5..17];
    let body = &bytes[17..];
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| VaultError::Message {
        message: "clé d'index invalide".into(),
    })?;
    let plain = cipher
        .decrypt(Nonce::from_slice(nonce), Payload { msg: body, aad: AAD })
        .map_err(|_| VaultError::Message {
            message: "index illisible".into(),
        })?;
    serde_json::from_slice(&plain).map_err(|_| VaultError::Message {
        message: "index illisible".into(),
    })
}
