mod codec;
mod crypto;
mod error;
mod hlc;
mod import_csv;
mod kdf;
mod model;
mod password;
mod store;
mod totp;

pub use error::{Error, Result};
pub use kdf::KdfParams;
pub use model::{
    ApplyReport, Conflict, CustomField, IdentityPublic, Item, ItemDraft, ItemKind, Role,
    SyncBundle, VaultInfo, VaultKind, Watermark,
};
pub use password::{generate_password, PasswordOptions};
pub use store::Store;
pub use totp::{totp_now, TotpCode};

pub fn encode_public_key(bytes: &[u8]) -> String {
    codec::encode_hex(bytes)
}

pub fn decode_public_key(text: &str) -> Result<[u8; 32]> {
    codec::decode_fixed(text)
}

#[cfg(test)]
mod tests;
