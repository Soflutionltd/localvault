use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use rand_core::OsRng;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::Sha256;
use x25519_dalek::{EphemeralSecret, PublicKey, StaticSecret};
use zeroize::Zeroizing;

use crate::error::{Error, Result};

pub const AAD: &[u8] = b"localvault-ipc-v1";

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Handshake {
    Hello {
        static_pub: String,
        ephemeral_pub: String,
    },
    Pending,
    Welcome {
        ephemeral_pub: String,
    },
    Denied,
}

#[derive(Debug, Serialize, Deserialize)]
struct Sealed {
    kind: String,
    nonce: String,
    body: String,
}

pub struct Session {
    pub key: Zeroizing<[u8; 32]>,
}

pub fn host_hello(static_secret: &StaticSecret) -> Result<(Handshake, EphemeralSecret, PublicKey)> {
    let ephemeral = EphemeralSecret::random_from_rng(OsRng);
    let ephemeral_pub = PublicKey::from(&ephemeral);
    let hello = Handshake::Hello {
        static_pub: hex::encode(PublicKey::from(static_secret).as_bytes()),
        ephemeral_pub: hex::encode(ephemeral_pub.as_bytes()),
    };
    Ok((hello, ephemeral, ephemeral_pub))
}

pub fn desktop_welcome() -> Result<(Handshake, EphemeralSecret, PublicKey)> {
    let ephemeral = EphemeralSecret::random_from_rng(OsRng);
    let ephemeral_pub = PublicKey::from(&ephemeral);
    let welcome = Handshake::Welcome {
        ephemeral_pub: hex::encode(ephemeral_pub.as_bytes()),
    };
    Ok((welcome, ephemeral, ephemeral_pub))
}

pub fn session_key(
    shared: &[u8],
    host_static: &[u8; 32],
    host_eph: &[u8; 32],
    desk_eph: &[u8; 32],
) -> Result<Session> {
    let mut salt = Vec::with_capacity(96);
    salt.extend_from_slice(host_static);
    if host_eph <= desk_eph {
        salt.extend_from_slice(host_eph);
        salt.extend_from_slice(desk_eph);
    } else {
        salt.extend_from_slice(desk_eph);
        salt.extend_from_slice(host_eph);
    }
    let hk = Hkdf::<Sha256>::new(Some(&salt), shared);
    let mut key = Zeroizing::new([0u8; 32]);
    hk.expand(AAD, key.as_mut())
        .map_err(|_| Error::Crypto("hkdf".into()))?;
    Ok(Session { key })
}

pub fn seal(session: &Session, value: &Value) -> Result<Value> {
    let plain = serde_json::to_vec(value).map_err(|_| Error::Protocol)?;
    let mut nonce = [0u8; 24];
    getrandom::fill(&mut nonce).map_err(|_| Error::Entropy)?;
    let cipher = XChaCha20Poly1305::new(session.key.as_ref().into());
    let body = cipher
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: &plain,
                aad: AAD,
            },
        )
        .map_err(|_| Error::Crypto("chiffrement".into()))?;
    serde_json::to_value(Sealed {
        kind: "sealed".into(),
        nonce: hex::encode(nonce),
        body: hex::encode(body),
    })
    .map_err(|_| Error::Protocol)
}

pub fn open_sealed(session: &Session, value: &Value) -> Result<Value> {
    let sealed: Sealed = serde_json::from_value(value.clone()).map_err(|_| Error::Protocol)?;
    if sealed.kind != "sealed" {
        return Err(Error::Protocol);
    }
    let nonce = decode_array::<24>(&sealed.nonce)?;
    let body = hex::decode(&sealed.body).map_err(|_| Error::Protocol)?;
    let cipher = XChaCha20Poly1305::new(session.key.as_ref().into());
    let plain = cipher
        .decrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: &body,
                aad: AAD,
            },
        )
        .map_err(|_| Error::Crypto("déchiffrement".into()))?;
    serde_json::from_slice(&plain).map_err(|_| Error::Protocol)
}

pub fn decode_key(text: &str) -> Result<[u8; 32]> {
    decode_array(text)
}

fn decode_array<const N: usize>(text: &str) -> Result<[u8; N]> {
    let bytes = hex::decode(text).map_err(|_| Error::Protocol)?;
    bytes.try_into().map_err(|_| Error::Protocol)
}

pub fn static_public(secret: &StaticSecret) -> [u8; 32] {
    PublicKey::from(secret).to_bytes()
}
