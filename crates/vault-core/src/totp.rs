use totp_rs::Totp;
#[cfg(test)]
use totp_rs::Secret;

use crate::error::{Error, Result};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TotpCode {
    pub code: String,
    pub seconds_remaining: u64,
    pub period: u64,
}

pub fn totp_now(uri: &str) -> Result<TotpCode> {
    let totp = Totp::from_url_unchecked(uri).map_err(|err| Error::Totp(err.to_string()))?;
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
