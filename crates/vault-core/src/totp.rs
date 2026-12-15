use totp_rs::{Algorithm, Secret, Totp};
use url::Url;
use zeroize::{Zeroize, Zeroizing};

use crate::crypto::random_bytes;
use crate::error::{Error, Result};

const BASE32_ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TotpCode {
    pub code: String,
    pub seconds_remaining: u64,
    pub period: u64,
}

/// Lenient RFC 4648 Base32 decoder (case-insensitive, ignores spaces, hyphens and `=` padding).
fn decode_base32_lenient(input: &str) -> Result<Zeroizing<Vec<u8>>> {
    let mut out = Zeroizing::new(Vec::with_capacity((input.len() * 5) / 8 + 1));
    let mut buffer: u32 = 0;
    let mut bits: u8 = 0;

    for ch in input.chars() {
        if ch.is_whitespace() || ch == '-' || ch == '=' {
            continue;
        }
        let val: u32 = match ch.to_ascii_uppercase() {
            'A'..='Z' => (ch.to_ascii_uppercase() as u32) - ('A' as u32),
            '2'..='7' => (ch as u32) - ('2' as u32) + 26,
            _ => return Err(Error::Totp("caractère Base32 invalide dans la clé 2FA".into())),
        };
        buffer = (buffer << 5) | val;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((buffer >> bits) & 0xFF) as u8);
        }
    }

    if out.is_empty() {
        return Err(Error::Totp("clé secrète 2FA vide".into()));
    }
    Ok(out)
}

fn parse_algorithm(raw: &str) -> Algorithm {
    match raw
        .trim()
        .to_ascii_uppercase()
        .replace('-', "")
        .as_str()
    {
        "SHA256" => Algorithm::SHA256,
        "SHA512" => Algorithm::SHA512,
        _ => Algorithm::SHA1,
    }
}

fn parse_totp_lenient(uri: &str) -> Result<Totp> {
    let trimmed = uri.trim();
    if trimmed.is_empty() {
        return Err(Error::Totp("clé 2FA vide".into()));
    }

    // Fast path: raw Base32 secret without otpauth:// prefix
    if !trimmed.to_ascii_lowercase().starts_with("otpauth://") {
        let secret = decode_base32_lenient(trimmed)?;
        return Ok(totp_rs::Builder::new()
            .with_secret(Secret::new(secret.as_slice().to_vec().into_boxed_slice()))
            .with_algorithm(Algorithm::SHA1)
            .with_digits(6)
            .with_step_duration(30)
            .build_noncompliant());
    }

    // Parse otpauth:// URL tolerating unescaped spaces or `#` in the label, IssuerMismatch,
    // lowercase algorithm, spaces/hyphens/lowercase in secret, or non-standard padding from
    // 1Password / Microsoft exports.
    let safe_url = if let Some(q_pos) = trimmed.find('?') {
        let (head, query) = trimmed.split_at(q_pos);
        let safe_head = head.replace(' ', "%20").replace('#', "%23");
        let safe_query = query.replace(' ', "%20");
        format!("{safe_head}{safe_query}")
    } else {
        trimmed.replace(' ', "%20").replace('#', "%23")
    };
    let mut secret_raw: Option<String> = None;
    let mut algorithm = Algorithm::SHA1;
    let mut digits: u8 = 6;
    let mut period: u64 = 30;

    if let Ok(parsed) = Url::parse(&safe_url) {
        for (key, value) in parsed.query_pairs() {
            match key.to_ascii_lowercase().as_str() {
                "secret" => secret_raw = Some(value.into_owned()),
                "algorithm" => algorithm = parse_algorithm(&value),
                "digits" => {
                    if let Ok(d) = value.trim().parse::<u8>()
                        && (4..=8).contains(&d)
                    {
                        digits = d;
                    }
                }
                "period" => {
                    if let Ok(p) = value.trim().parse::<u64>()
                        && p > 0
                    {
                        period = p;
                    }
                }
                _ => {}
            }
        }
    }

    if secret_raw.is_none()
        && let Some(q_pos) = trimmed.find('?')
    {
        let query = &trimmed[q_pos + 1..];
        for pair in query.split('&') {
            if let Some((raw_k, raw_v)) = pair.split_once('=') {
                let key = raw_k.trim().to_ascii_lowercase();
                let val = raw_v.trim().replace("%20", " ").replace('+', " ");
                match key.as_str() {
                    "secret" if !val.trim().is_empty() => secret_raw = Some(val),
                    "algorithm" => algorithm = parse_algorithm(&val),
                    "digits" => {
                        if let Ok(d) = val.trim().parse::<u8>()
                            && (4..=8).contains(&d)
                        {
                            digits = d;
                        }
                    }
                    "period" => {
                        if let Ok(p) = val.trim().parse::<u64>()
                            && p > 0
                        {
                            period = p;
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    let secret_str = secret_raw.ok_or_else(|| Error::Totp("paramètre secret manquant".into()))?;
    let secret_bytes = decode_base32_lenient(&secret_str)?;

    Ok(totp_rs::Builder::new()
        .with_secret(Secret::new(
            secret_bytes.as_slice().to_vec().into_boxed_slice(),
        ))
        .with_algorithm(algorithm)
        .with_digits(digits)
        .with_step_duration(period)
        .build_noncompliant())
}

pub fn totp_now(uri: &str) -> Result<TotpCode> {
    let totp = parse_totp_lenient(uri)?;
    Ok(TotpCode {
        code: totp.generate_current().to_string(),
        seconds_remaining: totp.ttl(),
        period: totp.step(),
    })
}

/// Extracts and normalizes the Base32 secret from a TOTP URI or raw secret for duplicate detection.
pub(crate) fn extract_totp_secret_normalized(uri: &str) -> Option<String> {
    let trimmed = uri.trim();
    if trimmed.is_empty() {
        return None;
    }
    let raw_secret = if !trimmed.to_ascii_lowercase().starts_with("otpauth://") {
        trimmed.to_string()
    } else {
        let mut found = None;
        if let Some(q_pos) = trimmed.find('?') {
            for pair in trimmed[q_pos + 1..].split('&') {
                if let Some((k, v)) = pair.split_once('=')
                    && k.trim().eq_ignore_ascii_case("secret")
                {
                    let val = v.trim().replace("%20", "").replace('+', "");
                    if !val.is_empty() {
                        found = Some(val);
                        break;
                    }
                }
            }
        }
        found?
    };
    let bytes = decode_base32_lenient(&raw_secret).ok()?;
    Some(encode_base32(&bytes))
}

/// Encodes raw bytes into uppercase RFC 4648 Base32 without padding.
pub fn encode_base32(bytes: &[u8]) -> String {
    let mut out = String::with_capacity((bytes.len() * 8).div_ceil(5));
    let mut buffer: u32 = 0;
    let mut bits: u8 = 0;
    for &byte in bytes {
        buffer = (buffer << 8) | u32::from(byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            let idx = ((buffer >> bits) & 0x1f) as usize;
            out.push(BASE32_ALPHABET[idx] as char);
        }
    }
    if bits > 0 {
        let idx = ((buffer << (5 - bits)) & 0x1f) as usize;
        out.push(BASE32_ALPHABET[idx] as char);
    }
    out
}

/// Generates a fresh 160-bit cryptographic Base32 TOTP secret (32 uppercase chars).
pub fn generate_totp_secret() -> Result<Zeroizing<String>> {
    let mut raw = random_bytes::<20>()?;
    let encoded = Zeroizing::new(encode_base32(&raw));
    raw.zeroize();
    Ok(encoded)
}

fn percent_encode_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        let is_unreserved = byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b'_' | b'.' | b'~');
        if is_unreserved {
            out.push(*byte as char);
        } else {
            out.push_str(&format!("%{:02X}", byte));
        }
    }
    out
}

/// Builds a standard `otpauth://totp/...` URI compatible with Google Authenticator, Apple Passwords, and Authy.
pub fn build_totp_otpauth_uri(issuer: &str, account_label: &str, secret_base32: &str) -> String {
    let clean_issuer = issuer.trim();
    let issuer_val = if clean_issuer.is_empty() {
        "LocalVault"
    } else {
        clean_issuer
    };
    let clean_label = account_label.trim();
    let label_val = if clean_label.is_empty() {
        "Compte"
    } else {
        clean_label
    };
    let enc_issuer = percent_encode_component(issuer_val);
    let enc_label = percent_encode_component(label_val);
    let clean_secret: String = secret_base32
        .chars()
        .filter(|ch| !ch.is_whitespace() && *ch != '-' && *ch != '=')
        .map(|ch| ch.to_ascii_uppercase())
        .collect();
    format!(
        "otpauth://totp/{enc_issuer}:{enc_label}?secret={clean_secret}&issuer={enc_issuer}&algorithm=SHA1&digits=6&period=30"
    )
}

fn constant_time_eq_bytes(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Verifies a 6-digit TOTP code against `secret_base32` at `now_unix` with a ±1 step (±30 s) window
/// and strict anti-replay (`matched_step > last_used_step`).
pub fn verify_totp_code(
    secret_base32: &str,
    code: &str,
    now_unix: u64,
    last_used_step: Option<u64>,
) -> Result<Option<u64>> {
    let normalized: String = code
        .chars()
        .filter(|ch| !ch.is_whitespace() && *ch != '-')
        .collect();
    if normalized.len() != 6 || !normalized.bytes().all(|b| b.is_ascii_digit()) {
        return Ok(None);
    }
    let secret_bytes = decode_base32_lenient(secret_base32)?;
    let totp = totp_rs::Builder::new()
        .with_secret(Secret::new(
            secret_bytes.as_slice().to_vec().into_boxed_slice(),
        ))
        .with_algorithm(Algorithm::SHA1)
        .with_digits(6)
        .with_step_duration(30)
        .build_noncompliant();

    let current_step = now_unix / 30;
    let min_step = current_step.saturating_sub(1);
    let max_step = current_step.saturating_add(1);
    for step in min_step..=max_step {
        if let Some(last) = last_used_step
            && step <= last
        {
            continue;
        }
        let expected = totp.generate(step.saturating_mul(30)).to_string();
        if constant_time_eq_bytes(expected.as_bytes(), normalized.as_bytes()) {
            return Ok(Some(step));
        }
    }
    Ok(None)
}

#[cfg(test)]
pub fn totp_at(secret_ascii: &str, digits: u8, timestamp: u64) -> Result<String> {
    let totp = totp_rs::Builder::new()
        .with_secret(Secret::new(secret_ascii.as_bytes().to_vec().into_boxed_slice()))
        .with_digits(digits)
        .with_step_duration(30)
        .build()
        .map_err(|err| Error::Totp(err.to_string()))?;
    Ok(totp.generate(timestamp).to_string())
}

#[cfg(any(test, feature = "test-utils"))]
pub fn totp_for_base32_at(secret_base32: &str, timestamp: u64) -> Result<String> {
    let secret_bytes = decode_base32_lenient(secret_base32)?;
    let totp = totp_rs::Builder::new()
        .with_secret(Secret::new(
            secret_bytes.as_slice().to_vec().into_boxed_slice(),
        ))
        .with_algorithm(Algorithm::SHA1)
        .with_digits(6)
        .with_step_duration(30)
        .build_noncompliant();
    Ok(totp.generate(timestamp).to_string())
}
