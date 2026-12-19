mod codec;
mod crypto;
mod error;
mod hlc;
mod import_1pux;
mod import_csv;
mod import_cxf;
mod import_gauth;
mod kdf;
mod listing;
mod migration;
mod model;
mod passkey;
mod password;
pub mod security;
mod store;
pub mod tfa_directory;
mod totp;
mod vault_icon;

pub use vault_icon::{is_vault_art, vault_icon_slug};

pub use error::{Error, Result};

/// Encrypts a small secret the app keeps on this device under a key of its own: the result
/// carries its random nonce.
pub fn seal_local(key: &[u8; 32], aad: &[u8], plain: &[u8]) -> Result<Vec<u8>> {
    let nonce = crypto::random_bytes::<24>()?;
    let mut sealed = nonce.to_vec();
    sealed.extend(crypto::aead_encrypt(key, &nonce, aad, plain)?);
    Ok(sealed)
}

/// Thirty-two random bytes, for a key the app keeps on this device.
pub fn random_secret() -> Result<zeroize::Zeroizing<[u8; 32]>> {
    Ok(zeroize::Zeroizing::new(crypto::random_bytes::<32>()?))
}

/// Opens what [`seal_local`] encrypted with the same key and context.
pub fn open_local(key: &[u8; 32], aad: &[u8], sealed: &[u8]) -> Result<Vec<u8>> {
    if sealed.len() < 24 {
        return Err(Error::Corrupt);
    }
    let (nonce, cipher_text) = sealed.split_at(24);
    let nonce: [u8; 24] = nonce.try_into().map_err(|_| Error::Corrupt)?;
    crypto::aead_decrypt(key, &nonce, aad, cipher_text)
}
pub use import_1pux::{
    OnePuxImportMode, OnePuxImportReport, OnePuxPreview, OnePuxVaultPreview,
    preview_1password_1pux_bytes, preview_1password_1pux_file,
};
pub use import_csv::{
    CsvImportReport, CsvPreview, preview_csv_file, preview_csv_text, read_csv_or_zip_file,
};
pub use import_cxf::{
    CxfDeferrals, CxfExportResult, CxfImportReport, CxfPreview, preview_cxf_file, preview_cxf_json,
};
pub use import_gauth::{
    GoogleAuthBatch, GoogleAuthDecision, GoogleAuthEntry, GoogleAuthImportReport, GoogleAuthMatch,
    MoveTotpReport, normalize_single_totp_qr, parse_google_auth_qr,
};
pub use kdf::KdfParams;
pub use listing::{CardNetwork, ListLine, card_network, card_number, field_value, list_line, masked_card_number};
pub use migration::passkey_creation_seconds;
pub use model::{
    AUTOFILL_RULE_KIND, ApplyReport, Attachment, Conflict, CustomField, IdentityPublic, Item,
    ItemDraft, ItemKind, MAX_ATTACHMENT_BYTES, MemberInfo, Passkey, Role, SSO_PROVIDER_KIND,
    STRICT_HOST_MATCH_KIND, SyncBundle, GuardSyncBundle, TransfersSyncBundle, VaultDetailsRecord, VaultAccess, AgentAccess, AppKind, VAULT_NAME_MAX_CHARS, VAULT_DESCRIPTION_MAX_CHARS, VAULT_ICON_MAX_BYTES, AccountGuardRecord, TRANSFER_DELAY_MS, LegacySyncBundle, TransferRecord,
    TransferState, VaultInfo, VaultKind, VaultTransfer, Watermark, clean_login_url,
    guess_mime_from_name, member_email, normalize_host,
};
pub use passkey::{
    COSE_ALG_ES256, PasskeyAssertRequest, PasskeyAssertionOutput, PasskeyCreateRequest,
    PasskeyRegistrationOutput, decode_b64_flexible, encode_b64url, generate_passkey,
    normalize_rp_id, rp_id_matches_origin, sign_assertion,
};
pub use password::{PasswordOptions, generate_password};
pub use security::{
    ActivityEvent, AlertSeverity, SecurityAlert, SecurityAlertCounts, SecurityAlertKind,
    SecurityAuditReport, audit_items, compute_alert_counts, compute_security_score,
    hibp_prefix_and_suffix, is_insecure_http_url, is_very_weak_password, is_weak_password,
    parse_hibp_range_response, sha1_hex_upper,
};
pub use store::{AppleVaultRoute, AppleVaultTarget, ItemAction, ItemEvent, ItemOrigin, ItemPlatform, AgentVaultKeys, AgentVaultReader, BackupInfo, DeviceCode, Store};
pub use tfa_directory::{
    PASSKEYS_DIRECTORY_ATTRIBUTION, TFA_DIRECTORY_ATTRIBUTION, TFA_DIRECTORY_TOTP_URL,
    TfaDirectoryMatch, bundled_domain_count, lookup_passkey_support, lookup_tfa_support,
    parse_tfa_directory_v4_totp_json,
};
pub use totp::{TotpCode, build_totp_otpauth_uri, generate_totp_secret, totp_now};

pub fn encode_public_key(bytes: &[u8]) -> String {
    codec::encode_hex(bytes)
}

pub fn encode_signature(bytes: &[u8; 64]) -> String {
    codec::encode_hex(bytes)
}

pub fn decode_signature(text: &str) -> Result<[u8; 64]> {
    codec::decode_fixed(text)
}

pub fn verify_signature(ed25519: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> Result<()> {
    crypto::verify(ed25519, message, signature)
}

pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    use sha2::Digest;
    let mut hasher = sha2::Sha256::new();
    hasher.update(bytes);
    hasher.finalize().into()
}

pub fn verify_endpoint(
    ed25519: &[u8; 32],
    device_name: &str,
    endpoint_id: &str,
    x25519: &[u8; 32],
    signature: &[u8; 64],
) -> Result<()> {
    crypto::verify(
        ed25519,
        &model::endpoint_message(device_name, endpoint_id, x25519, ed25519),
        signature,
    )
}

pub fn decode_public_key(text: &str) -> Result<[u8; 32]> {
    codec::decode_fixed(text)
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod admin_tests;

#[cfg(feature = "test-utils")]
pub use totp::totp_for_base32_at;
