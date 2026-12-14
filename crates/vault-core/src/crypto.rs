use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use hkdf::Hkdf;
use sha2::Sha256;
use rand_core::OsRng;
use x25519_dalek::{EphemeralSecret, PublicKey, StaticSecret};
use zeroize::Zeroize;

use crate::error::{Error, Result};
use crate::kdf::zeroize_key;

pub fn random_bytes<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).map_err(|_| Error::Entropy)?;
    Ok(bytes)
}

pub fn aead_encrypt(key: &[u8; 32], nonce: &[u8; 24], aad: &[u8], plain: &[u8]) -> Result<Vec<u8>> {
    let cipher = XChaCha20Poly1305::new(key.into());
    cipher
        .encrypt(
            XNonce::from_slice(nonce),
            Payload {
                msg: plain,
                aad,
            },
        )
        .map_err(|_| Error::Crypto("chiffrement".into()))
}

pub fn aead_decrypt(key: &[u8; 32], nonce: &[u8; 24], aad: &[u8], cipher_text: &[u8]) -> Result<Vec<u8>> {
    let cipher = XChaCha20Poly1305::new(key.into());
    cipher
        .decrypt(
            XNonce::from_slice(nonce),
            Payload {
                msg: cipher_text,
                aad,
            },
        )
        .map_err(|_| Error::Corrupt)
}

pub fn generate_identity() -> Result<(SigningKey, StaticSecret)> {
    let seed = random_bytes::<32>()?;
    let signing = SigningKey::from_bytes(&seed);
    let mut exchange_seed = random_bytes::<32>()?;
    let exchange = StaticSecret::from(exchange_seed);
    exchange_seed.zeroize();
    Ok((signing, exchange))
}

pub fn x25519_public(secret: &StaticSecret) -> [u8; 32] {
    PublicKey::from(secret).to_bytes()
}

pub fn ed25519_public(signing: &SigningKey) -> [u8; 32] {
    signing.verifying_key().to_bytes()
}

pub fn sign(signing: &SigningKey, message: &[u8]) -> [u8; 64] {
    signing.sign(message).to_bytes()
}

pub fn verify(public: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> Result<()> {
    let key = VerifyingKey::from_bytes(public).map_err(|_| Error::BadSignature)?;
    let sig = Signature::from_bytes(signature);
    key.verify(message, &sig).map_err(|_| Error::BadSignature)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WrappedDek {
    pub ephemeral_pub: [u8; 32],
    pub nonce: [u8; 24],
    pub ciphertext: Vec<u8>,
}

pub fn wrap_dek(
    dek: &[u8; 32],
    recipient: &[u8; 32],
    vault_id: &[u8; 16],
    key_version: u32,
) -> Result<WrappedDek> {
    let ephemeral = EphemeralSecret::random_from_rng(OsRng);
    let ephemeral_pub = PublicKey::from(&ephemeral);
    let recipient_key = PublicKey::from(*recipient);
    let shared = ephemeral.diffie_hellman(&recipient_key);
    let mut wrapping_key = derive_wrap_key(shared.as_bytes(), vault_id, key_version)?;
    let nonce = random_bytes::<24>()?;
    let ciphertext = aead_encrypt(&wrapping_key, &nonce, wrap_aad(vault_id, key_version).as_slice(), dek);
    zeroize_key(&mut wrapping_key);
    Ok(WrappedDek {
        ephemeral_pub: ephemeral_pub.to_bytes(),
        nonce,
        ciphertext: ciphertext?,
    })
}

pub fn unwrap_dek(
    secret: &StaticSecret,
    wrapped: &WrappedDek,
    vault_id: &[u8; 16],
    key_version: u32,
) -> Result<[u8; 32]> {
    let ephemeral = PublicKey::from(wrapped.ephemeral_pub);
    let shared = secret.diffie_hellman(&ephemeral);
    let mut wrapping_key = derive_wrap_key(shared.as_bytes(), vault_id, key_version)?;
    let plain = aead_decrypt(
        &wrapping_key,
        &wrapped.nonce,
        wrap_aad(vault_id, key_version).as_slice(),
        &wrapped.ciphertext,
    );
    zeroize_key(&mut wrapping_key);
    let plain = plain?;
    if plain.len() != 32 {
        return Err(Error::Corrupt);
    }
    let mut dek = [0u8; 32];
    dek.copy_from_slice(&plain);
    Ok(dek)
}

/// A short secret sealed for one device's exchange key.
pub struct Sealed {
    pub ephemeral_pub: [u8; 32],
    pub nonce: [u8; 24],
    pub ciphertext: Vec<u8>,
}

/// Seals `plain` so only the holder of `recipient`'s exchange key opens it. `context` names
/// what is sealed and binds it: a sealed value never opens under another context.
pub fn seal_for(recipient: &[u8; 32], context: &[u8], plain: &[u8]) -> Result<Sealed> {
    let ephemeral = EphemeralSecret::random_from_rng(OsRng);
    let ephemeral_pub = PublicKey::from(&ephemeral);
    let shared = ephemeral.diffie_hellman(&PublicKey::from(*recipient));
    let mut key = derive_seal_key(shared.as_bytes(), recipient, context)?;
    let nonce = random_bytes::<24>()?;
    let ciphertext = aead_encrypt(&key, &nonce, context, plain);
    zeroize_key(&mut key);
    Ok(Sealed {
        ephemeral_pub: ephemeral_pub.to_bytes(),
        nonce,
        ciphertext: ciphertext?,
    })
}

pub fn open_sealed(secret: &StaticSecret, context: &[u8], sealed: &Sealed) -> Result<Vec<u8>> {
    let recipient = PublicKey::from(secret).to_bytes();
    let shared = secret.diffie_hellman(&PublicKey::from(sealed.ephemeral_pub));
    let mut key = derive_seal_key(shared.as_bytes(), &recipient, context)?;
    let plain = aead_decrypt(&key, &sealed.nonce, context, &sealed.ciphertext);
    zeroize_key(&mut key);
    plain
}

fn derive_seal_key(shared: &[u8], recipient: &[u8; 32], context: &[u8]) -> Result<[u8; 32]> {
    let hk = Hkdf::<Sha256>::new(Some(recipient), shared);
    let mut okm = [0u8; 32];
    hk.expand(context, &mut okm)
        .map_err(|_| Error::Crypto("hkdf".into()))?;
    Ok(okm)
}

fn wrap_aad(vault_id: &[u8; 16], key_version: u32) -> Vec<u8> {
    let mut aad = Vec::with_capacity(4 + 16 + 4);
    aad.extend_from_slice(b"wrap");
    aad.extend_from_slice(vault_id);
    aad.extend_from_slice(&key_version.to_be_bytes());
    aad
}

fn derive_wrap_key(shared: &[u8], vault_id: &[u8; 16], key_version: u32) -> Result<[u8; 32]> {
    let hk = Hkdf::<Sha256>::new(Some(vault_id), shared);
    let mut info = Vec::from(&b"localvault-wrap-v1"[..]);
    info.extend_from_slice(&key_version.to_be_bytes());
    let mut okm = [0u8; 32];
    hk.expand(&info, &mut okm)
        .map_err(|_| Error::Crypto("hkdf".into()))?;
    Ok(okm)
}

pub fn item_aad(vault_id: &[u8; 16], item_id: &[u8; 16], key_version: u32) -> Vec<u8> {
    let mut aad = Vec::with_capacity(16 + 16 + 4);
    aad.extend_from_slice(vault_id);
    aad.extend_from_slice(item_id);
    aad.extend_from_slice(&key_version.to_be_bytes());
    aad
}

const RECOVERY_ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

pub fn derive_recovery_key(raw: &[u8; 20]) -> Result<[u8; 32]> {
    let hk = Hkdf::<Sha256>::new(Some(b"localvault-recovery-salt-v1"), raw);
    let mut okm = [0u8; 32];
    hk.expand(b"localvault-recovery-v1", &mut okm)
        .map_err(|_| Error::Crypto("hkdf".into()))?;
    Ok(okm)
}

pub fn derive_backup_v2_key(identity: &[u8; 64]) -> Result<[u8; 32]> {
    let hk = Hkdf::<Sha256>::new(Some(b"localvault-backup-salt-v2"), identity);
    let mut okm = [0u8; 32];
    hk.expand(b"localvault-backup-key-v2", &mut okm)
        .map_err(|_| Error::Crypto("hkdf".into()))?;
    Ok(okm)
}

pub fn derive_totp_guard_key(identity: &[u8; 64]) -> Result<[u8; 32]> {
    let hk = Hkdf::<Sha256>::new(Some(b"localvault-totp-guard-salt-v1"), identity);
    let mut okm = [0u8; 32];
    hk.expand(b"localvault-totp-guard-key-v1", &mut okm)
        .map_err(|_| Error::Crypto("hkdf".into()))?;
    Ok(okm)
}

pub fn derive_activity_log_key(identity: &[u8; 64]) -> Result<[u8; 32]> {
    let hk = Hkdf::<Sha256>::new(Some(b"localvault-activity-log-salt-v1"), identity);
    let mut okm = [0u8; 32];
    hk.expand(b"localvault-activity-log-key-v1", &mut okm)
        .map_err(|_| Error::Crypto("hkdf".into()))?;
    Ok(okm)
}

/// The key with which an unlocked account opens the other accounts of the same device.
pub fn derive_account_link_key(identity: &[u8; 64]) -> Result<[u8; 32]> {
    let hk = Hkdf::<Sha256>::new(Some(b"localvault-account-link-salt-v1"), identity);
    let mut okm = [0u8; 32];
    hk.expand(b"localvault-account-link-key-v1", &mut okm)
        .map_err(|_| Error::Crypto("hkdf".into()))?;
    Ok(okm)
}

pub fn encode_recovery_code(raw: &[u8; 20]) -> String {
    let mut chars = Vec::with_capacity(32);
    let mut buffer: u32 = 0;
    let mut bits: u32 = 0;
    for &byte in raw {
        buffer = (buffer << 8) | u32::from(byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            let idx = ((buffer >> bits) & 0x1f) as usize;
            chars.push(RECOVERY_ALPHABET[idx] as char);
        }
    }
    let mut formatted = String::from("LV");
    for chunk in chars.chunks(4) {
        formatted.push('-');
        for ch in chunk {
            formatted.push(*ch);
        }
    }
    formatted
}

pub fn decode_recovery_code(code: &str) -> Result<[u8; 20]> {
    let cleaned: String = code
        .trim()
        .to_ascii_uppercase()
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .collect();
    let payload = cleaned.strip_prefix("LV").unwrap_or(&cleaned);
    if payload.len() != 32 {
        return Err(Error::BadPassword);
    }
    let mut out = [0u8; 20];
    let mut out_idx = 0usize;
    let mut buffer: u32 = 0;
    let mut bits: u32 = 0;
    for byte in payload.bytes() {
        let val = RECOVERY_ALPHABET
            .iter()
            .position(|&candidate| candidate == byte)
            .ok_or(Error::BadPassword)? as u32;
        buffer = (buffer << 5) | val;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out[out_idx] = ((buffer >> bits) & 0xff) as u8;
            out_idx += 1;
        }
    }
    if out_idx != 20 {
        return Err(Error::BadPassword);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aead_rejects_wrong_aad_and_tamper() {
        let key = random_bytes::<32>().unwrap();
        let nonce = random_bytes::<24>().unwrap();
        let cipher = aead_encrypt(&key, &nonce, b"aad-1", b"secret").unwrap();
        assert!(aead_decrypt(&key, &nonce, b"aad-2", &cipher).is_err());
        let mut flipped = cipher.clone();
        flipped[0] ^= 0x01;
        assert!(aead_decrypt(&key, &nonce, b"aad-1", &flipped).is_err());
        assert_eq!(
            aead_decrypt(&key, &nonce, b"aad-1", &cipher).unwrap(),
            b"secret"
        );
    }

    #[test]
    fn wrap_roundtrip_and_wrong_recipient() {
        let (_sign, alice) = generate_identity().unwrap();
        let (_sign_b, bob) = generate_identity().unwrap();
        let alice_pub = x25519_public(&alice);
        let dek = random_bytes::<32>().unwrap();
        let vault_id = random_bytes::<16>().unwrap();
        let wrapped = wrap_dek(&dek, &alice_pub, &vault_id, 1).unwrap();
        let opened = unwrap_dek(&alice, &wrapped, &vault_id, 1).unwrap();
        assert_eq!(opened, dek);
        assert!(unwrap_dek(&bob, &wrapped, &vault_id, 1).is_err());
        assert!(unwrap_dek(&alice, &wrapped, &vault_id, 2).is_err());
    }
}
