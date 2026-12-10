use totp_rs::{Algorithm, Secret, Totp};
use url::Url;
use zeroize::Zeroizing;

use crate::error::{Error, Result};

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
