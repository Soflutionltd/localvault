use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::{DerSignature, SigningKey};
use p256::pkcs8::{DecodePrivateKey as _, EncodePrivateKey as _, EncodePublicKey as _};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::time::{SystemTime, UNIX_EPOCH};
use zeroize::Zeroizing;

use crate::error::{Error, Result};
use crate::model::Passkey;

// A user gesture establishes presence. Only a separate local check establishes verification.
const FLAG_VERIFIED: u8 = 0x04;
const FLAGS_ASSERTION: u8 = 0x01 | 0x08 | 0x10;
const FLAGS_ATTESTED_CREDENTIAL: u8 = FLAGS_ASSERTION | 0x40;
/// Zero AAGUID for "none" attestation (universally accepted without MDS lookup).
const AAGUID_NONE: [u8; 16] = [0u8; 16];
/// COSE algorithm identifier for ES256 (ECDSA w/ SHA-256 on P-256).
pub const COSE_ALG_ES256: i32 = -7;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PasskeyCreateRequest {
    #[serde(skip)]
    pub user_verified: bool,
    pub rp_id: String,
    #[serde(default)]
    pub rp_name: String,
    pub user_name: String,
    #[serde(default)]
    pub user_display_name: String,
    /// Raw user.id bytes encoded as base64url (or standard base64).
    pub user_handle_b64: String,
    /// Browser challenge encoded as base64url (used when `client_data_hash_b64` is absent).
    #[serde(default)]
    pub challenge_b64: String,
    /// Browser origin (e.g. `https://accounts.meta.com`). Optional for native Apple providers.
    #[serde(default)]
    pub origin: String,
    /// Pre-hashed clientDataHash (32 bytes base64/base64url) provided by Apple AuthenticationServices.
    #[serde(default)]
    pub client_data_hash_b64: Option<String>,
    /// Existing credential IDs to reject if already stored for this RP.
    #[serde(default)]
    pub exclude_credential_ids: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PasskeyRegistrationOutput {
    pub credential_id_b64: String,
    pub attestation_object_b64: String,
    pub authenticator_data_b64: String,
    pub public_key_spki_b64: String,
    pub public_key_algorithm: i32,
    pub client_data_json_b64: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PasskeyAssertRequest {
    #[serde(skip)]
    pub user_verified: bool,
    pub rp_id: String,
    #[serde(default)]
    pub challenge_b64: String,
    #[serde(default)]
    pub origin: String,
    /// Pre-hashed 32-byte clientDataHash (used by Apple AuthenticationServices).
    #[serde(default)]
    pub client_data_hash_b64: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PasskeyAssertionOutput {
    pub credential_id_b64: String,
    pub user_handle_b64: String,
    pub authenticator_data_b64: String,
    pub signature_b64: String,
    pub client_data_json_b64: Option<String>,
    pub sign_count: u32,
}

pub fn encode_b64url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn decode_b64_flexible(input: &str) -> Result<Vec<u8>> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    URL_SAFE_NO_PAD
        .decode(trimmed)
        .or_else(|_| URL_SAFE.decode(trimmed))
        .or_else(|_| STANDARD_NO_PAD.decode(trimmed))
        .or_else(|_| STANDARD.decode(trimmed))
        .map_err(|_| Error::Message("données base64 de passkey invalides".into()))
}

pub fn normalize_rp_id(raw: &str) -> String {
    raw.trim().trim_end_matches('.').to_ascii_lowercase()
}

/// Validates that `rp_id` is either identical to `origin`'s host or a valid domain suffix of it.
pub fn rp_id_matches_origin(rp_id: &str, origin: &str) -> bool {
    let rp = normalize_rp_id(rp_id);
    if rp.is_empty() {
        return false;
    }
    let parsed = match url::Url::parse(origin.trim()) {
        Ok(u) => u,
        Err(_) => return false,
    };
    let scheme = parsed.scheme();
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if scheme != "https" && !(scheme == "http" && (host == "localhost" || host == "127.0.0.1")) {
        return false;
    }
    if host == rp {
        return true;
    }
    // Disallow single-label TLD wildcards (e.g. rp_id = "com") for cross-subdomain matching.
    if !rp.contains('.') {
        return false;
    }
    host.ends_with(&format!(".{rp}"))
}

/// Generates a new ES256 P-256 passkey and WebAuthn attestation payload.
pub fn generate_passkey(req: &PasskeyCreateRequest) -> Result<(Passkey, PasskeyRegistrationOutput)> {
    let rp_id = normalize_rp_id(&req.rp_id);
    if rp_id.is_empty() {
        return Err(Error::Message("rpId manquant pour la passkey".into()));
    }
    if !req.origin.trim().is_empty() && !rp_id_matches_origin(&rp_id, &req.origin) {
        return Err(Error::Message(format!(
            "rpId « {rp_id} » incompatible avec l'origine « {} »",
            req.origin.trim()
        )));
    }

    let mut credential_id = [0u8; 32];
    getrandom::fill(&mut credential_id)
        .map_err(|err| Error::Message(format!("entropie système indisponible : {err}")))?;
    let credential_id_b64 = encode_b64url(&credential_id);

    let signing_key = random_p256_key()?;
    let pkcs8_der = signing_key
        .to_pkcs8_der()
        .map_err(|err| Error::Message(format!("export PKCS#8 impossible : {err}")))?;
    let private_key_pkcs8_b64 = Zeroizing::new(encode_b64url(pkcs8_der.as_bytes()));

    let verifying_key = signing_key.verifying_key();
    let spki_der = verifying_key
        .to_public_key_der()
        .map_err(|err| Error::Message(format!("export clé publique SPKI impossible : {err}")))?;
    let point = verifying_key.to_sec1_point(false);
    let x = point
        .x()
        .ok_or_else(|| Error::Message("coordonnée X de clé publique invalide".into()))?;
    let y = point
        .y()
        .ok_or_else(|| Error::Message("coordonnée Y de clé publique invalide".into()))?;

    let cose_pub_key = encode_cose_es256_public_key(x.as_slice(), y.as_slice());

    let rp_id_hash: [u8; 32] = Sha256::digest(rp_id.as_bytes()).into();
    let mut auth_data = Vec::with_capacity(37 + 16 + 2 + credential_id.len() + cose_pub_key.len());
    auth_data.extend_from_slice(&rp_id_hash);
    auth_data.push(FLAGS_ATTESTED_CREDENTIAL | if req.user_verified { FLAG_VERIFIED } else { 0 });
    auth_data.extend_from_slice(&0u32.to_be_bytes());
    auth_data.extend_from_slice(&AAGUID_NONE);
    auth_data.extend_from_slice(&(credential_id.len() as u16).to_be_bytes());
    auth_data.extend_from_slice(&credential_id);
    auth_data.extend_from_slice(&cose_pub_key);

    let attestation_object = encode_none_attestation_object(&auth_data);

    let client_data_json_b64 = if req.client_data_hash_b64.is_none()
        && !req.challenge_b64.trim().is_empty()
        && !req.origin.trim().is_empty()
    {
        let challenge_bytes = decode_b64_flexible(&req.challenge_b64)?;
        let client_data = build_client_data_json(
            "webauthn.create",
            &encode_b64url(&challenge_bytes),
            req.origin.trim(),
        );
        Some(encode_b64url(client_data.as_bytes()))
    } else {
        None
    };

    let user_handle_bytes = decode_b64_flexible(&req.user_handle_b64)?;
    let user_handle_b64 = encode_b64url(&user_handle_bytes);

    let now_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let passkey = Passkey {
        credential_id: credential_id_b64.clone(),
        rp_id,
        rp_name: req.rp_name.trim().to_string(),
        user_name: req.user_name.trim().to_string(),
        user_display_name: if req.user_display_name.trim().is_empty() {
            req.user_name.trim().to_string()
        } else {
            req.user_display_name.trim().to_string()
        },
        user_handle_b64,
        private_key_pkcs8_b64,
        created_at_unix: Some(now_unix),
        sign_count: 0,
    };

    let output = PasskeyRegistrationOutput {
        credential_id_b64,
        attestation_object_b64: encode_b64url(&attestation_object),
        authenticator_data_b64: encode_b64url(&auth_data),
        public_key_spki_b64: encode_b64url(spki_der.as_bytes()),
        public_key_algorithm: COSE_ALG_ES256,
        client_data_json_b64,
    };

    Ok((passkey, output))
}

/// Signs a WebAuthn assertion with an existing passkey's ES256 private key.
pub fn sign_assertion(
    passkey: &Passkey,
    req: &PasskeyAssertRequest,
) -> Result<PasskeyAssertionOutput> {
    let rp_id = normalize_rp_id(&req.rp_id);
    if rp_id.is_empty() {
        return Err(Error::Message("rpId manquant pour l'authentification passkey".into()));
    }
    let stored_rp = normalize_rp_id(&passkey.rp_id);
    if !stored_rp.is_empty() && stored_rp != rp_id {
        return Err(Error::Message(format!(
            "passkey enregistrée pour « {stored_rp} », incompatible avec « {rp_id} »"
        )));
    }
    if !req.origin.trim().is_empty() && !rp_id_matches_origin(&rp_id, &req.origin) {
        return Err(Error::Message(format!(
            "rpId « {rp_id} » incompatible avec l'origine « {} »",
            req.origin.trim()
        )));
    }

    let signing_key = load_p256_signing_key(passkey.private_key_pkcs8_b64.as_str())?;

    let (client_data_hash, client_data_json_b64): ([u8; 32], Option<String>) =
        if let Some(hash_b64) = req
            .client_data_hash_b64
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            let raw = decode_b64_flexible(hash_b64)?;
            let arr: [u8; 32] = raw.try_into().map_err(|_| {
                Error::Message("clientDataHash invalide (32 octets attendus)".into())
            })?;
            (arr, None)
        } else {
            if req.challenge_b64.trim().is_empty() || req.origin.trim().is_empty() {
                return Err(Error::Message(
                    "challenge et origin (ou clientDataHash) requis".into(),
                ));
            }
            let challenge_bytes = decode_b64_flexible(&req.challenge_b64)?;
            let client_data = build_client_data_json(
                "webauthn.get",
                &encode_b64url(&challenge_bytes),
                req.origin.trim(),
            );
            let hash: [u8; 32] = Sha256::digest(client_data.as_bytes()).into();
            (hash, Some(encode_b64url(client_data.as_bytes())))
        };

    // Multi-device synced passkeys keep sign_count = 0 so concurrent devices never trigger
    // cloned-authenticator errors. Imported keys with non-zero counters still increment.
    let next_sign_count = if passkey.sign_count > 0 {
        passkey.sign_count.saturating_add(1)
    } else {
        0
    };

    let rp_id_hash: [u8; 32] = Sha256::digest(rp_id.as_bytes()).into();
    let mut auth_data = Vec::with_capacity(37);
    auth_data.extend_from_slice(&rp_id_hash);
    auth_data.push(FLAGS_ASSERTION | if req.user_verified { FLAG_VERIFIED } else { 0 });
    auth_data.extend_from_slice(&next_sign_count.to_be_bytes());

    let mut signed_payload = Vec::with_capacity(auth_data.len() + client_data_hash.len());
    signed_payload.extend_from_slice(&auth_data);
    signed_payload.extend_from_slice(&client_data_hash);

    let signature: DerSignature = signing_key.sign(&signed_payload);

    let cred_bytes = decode_b64_flexible(&passkey.credential_id)?;
    let user_handle_bytes = decode_b64_flexible(&passkey.user_handle_b64)?;

    Ok(PasskeyAssertionOutput {
        credential_id_b64: encode_b64url(&cred_bytes),
        user_handle_b64: encode_b64url(&user_handle_bytes),
        authenticator_data_b64: encode_b64url(&auth_data),
        signature_b64: encode_b64url(signature.as_bytes()),
        client_data_json_b64,
        sign_count: next_sign_count,
    })
}

pub(crate) fn validate_transferred_key(key: &crate::model::Passkey) -> Result<()> {
    if key.rp_id.is_empty() || decode_b64_flexible(&key.credential_id)?.is_empty()
        || decode_b64_flexible(&key.user_handle_b64)?.is_empty()
    {
        return Err(Error::Message("Incomplete passkey identifiers.".into()));
    }
    load_p256_signing_key(&key.private_key_pkcs8_b64).map(|_| ())
}

fn load_p256_signing_key(encoded: &str) -> Result<SigningKey> {
    let trimmed = encoded.trim();
    if trimmed.is_empty() {
        return Err(Error::Message(
            "clé privée manquante pour cette passkey".into(),
        ));
    }
    if trimmed.starts_with("-----BEGIN")
        && let Ok(key) = SigningKey::from_pkcs8_pem(trimmed)
    {
        return Ok(key);
    }
    let der = Zeroizing::new(decode_b64_flexible(trimmed)?);
    if let Ok(key) = SigningKey::from_pkcs8_der(&der) {
        return Ok(key);
    }
    if der.len() == 32
        && let Ok(key) = SigningKey::from_slice(&der)
    {
        return Ok(key);
    }
    if let Ok(secret) = p256::SecretKey::from_sec1_der(&der) {
        return Ok(SigningKey::from(secret));
    }
    Err(Error::Message(
        "format de clé privée passkey non pris en charge (ES256 P-256 requis)".into(),
    ))
}

fn build_client_data_json(kind: &str, challenge_b64url: &str, origin: &str) -> String {
    serde_json::json!({
        "type": kind,
        "challenge": challenge_b64url,
        "origin": origin,
        "crossOrigin": false,
    })
    .to_string()
}

/// Encodes a COSE EC2 P-256 public key map in CTAP2 canonical CBOR order:
/// `{ 1: 2 (EC2), 3: -7 (ES256), -1: 1 (P-256), -2: x, -3: y }`.
fn encode_cose_es256_public_key(x: &[u8], y: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(80);
    // Map of 5 entries (major type 5, len 5)
    cbor_write_head(&mut out, 5, 5);
    // 1 -> 2
    cbor_write_uint(&mut out, 1);
    cbor_write_uint(&mut out, 2);
    // 3 -> -7
    cbor_write_uint(&mut out, 3);
    cbor_write_neg(&mut out, -7);
    // -1 -> 1
    cbor_write_neg(&mut out, -1);
    cbor_write_uint(&mut out, 1);
    // -2 -> bstr(x)
    cbor_write_neg(&mut out, -2);
    cbor_write_bytes(&mut out, x);
    // -3 -> bstr(y)
    cbor_write_neg(&mut out, -3);
    cbor_write_bytes(&mut out, y);
    out
}

/// Encodes a WebAuthn `none` attestationObject in CTAP2 canonical CBOR order:
/// `{ "fmt": "none", "attStmt": {}, "authData": bstr(auth_data) }`.
fn encode_none_attestation_object(auth_data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(32 + auth_data.len());
    // Map of 3 entries (CTAP2 canonical key order: length asc, then lex: "fmt" (3), "attStmt" (7), "authData" (8))
    cbor_write_head(&mut out, 5, 3);
    cbor_write_text(&mut out, "fmt");
    cbor_write_text(&mut out, "none");
    cbor_write_text(&mut out, "attStmt");
    cbor_write_head(&mut out, 5, 0);
    cbor_write_text(&mut out, "authData");
    cbor_write_bytes(&mut out, auth_data);
    out
}

fn cbor_write_head(out: &mut Vec<u8>, major: u8, value: u64) {
    let prefix = major << 5;
    if value < 24 {
        out.push(prefix | (value as u8));
    } else if value <= u8::MAX as u64 {
        out.push(prefix | 24);
        out.push(value as u8);
    } else if value <= u16::MAX as u64 {
        out.push(prefix | 25);
        out.extend_from_slice(&(value as u16).to_be_bytes());
    } else if value <= u32::MAX as u64 {
        out.push(prefix | 26);
        out.extend_from_slice(&(value as u32).to_be_bytes());
    } else {
        out.push(prefix | 27);
        out.extend_from_slice(&value.to_be_bytes());
    }
}

fn cbor_write_uint(out: &mut Vec<u8>, value: u64) {
    cbor_write_head(out, 0, value);
}

fn cbor_write_neg(out: &mut Vec<u8>, value: i64) {
    debug_assert!(value < 0);
    cbor_write_head(out, 1, (-1 - value) as u64);
}

fn cbor_write_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    cbor_write_head(out, 2, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

fn cbor_write_text(out: &mut Vec<u8>, text: &str) {
    cbor_write_head(out, 3, text.len() as u64);
    out.extend_from_slice(text.as_bytes());
}

/// A fresh P-256 private key from the system's entropy (a 32-byte draw outside the curve order is
/// drawn again, which happens with odds of about 2^-32).
fn random_p256_key() -> Result<SigningKey> {
    loop {
        let mut seed = Zeroizing::new([0u8; 32]);
        getrandom::fill(seed.as_mut_slice())
            .map_err(|err| Error::Message(format!("entropie système indisponible : {err}")))?;
        if let Ok(key) = SigningKey::from_slice(seed.as_slice()) {
            return Ok(key);
        }
    }
}
