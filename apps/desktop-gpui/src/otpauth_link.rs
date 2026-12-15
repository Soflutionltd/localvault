//! `otpauth://` links (Safari "Set Up Verification Code", QR code links) handed to LocalVault by
//! the system. Same rules and same answers as `otpauth_link.rs` of the shipped app.

/// A two-factor link that was checked: what to store, and what it says it is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OtpauthLink {
    pub uri: String,
    pub issuer: String,
    pub account: String,
}

impl Drop for OtpauthLink {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.uri.zeroize();
    }
}

/// True for what the system may hand over as a two-factor link.
pub fn is_link(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    lower.starts_with("otpauth:") || lower.starts_with("otpauth-migration:")
}

/// `%41` becomes `A`; anything that is not an escape stays as it is.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let escape = (bytes[index] == b'%')
            .then(|| text.get(index + 1..index + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match escape {
            Some(byte) => {
                decoded.push(byte);
                index += 3;
            }
            None => {
                decoded.push(bytes[index]);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

/// Validates an `otpauth://totp/...` link and reads the issuer and the account from it.
pub fn parse_otpauth_link(raw: &str) -> Result<OtpauthLink, String> {
    let uri = raw.trim();
    if uri.to_ascii_lowercase().starts_with("otpauth-migration:") {
        return Err("Export Google Authenticator détecté : utilisez l'import Google Authenticator dans Réglages.".into());
    }
    let invalid = || "Ce lien 2FA n'est pas valide.".to_string();
    let rest = uri.get(..10).filter(|scheme| scheme.eq_ignore_ascii_case("otpauth://")).map(|_| &uri[10..]).ok_or_else(invalid)?;
    let (host, after) = rest.split_once('/').unwrap_or((rest.split('?').next().unwrap_or(rest), ""));
    let host = host.split('?').next().unwrap_or(host);
    if host.eq_ignore_ascii_case("hotp") {
        return Err("Ce lien utilise un code par compteur (HOTP), non pris en charge.".into());
    }
    if !host.eq_ignore_ascii_case("totp") {
        return Err(invalid());
    }
    vault_core::totp_now(uri).map_err(|_| "Ce lien 2FA ne contient pas de clé valide.".to_string())?;

    let (path, query) = after.split_once('?').unwrap_or((after, rest.split_once('?').map_or("", |(_, query)| query)));
    let label = percent_decode(path);
    let (label_issuer, account) = match label.split_once(':') {
        Some((issuer, account)) => (issuer.trim().to_string(), account.trim().to_string()),
        None => (String::new(), label.trim().to_string()),
    };
    let issuer = query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(key, _)| key.eq_ignore_ascii_case("issuer"))
        .map(|(_, value)| percent_decode(&value.replace('+', " ")).trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or(label_issuer);
    Ok(OtpauthLink { uri: uri.to_string(), issuer, account })
}

/// `otpauthMatchKey()`: what is left of a name to compare it with another.
pub fn match_key(value: &str) -> String {
    value.to_lowercase().chars().filter(char::is_ascii_alphanumeric).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "JBSWY3DPEHPK3PXP";

    #[test]
    fn reads_issuer_and_account_from_label_and_query() {
        let uri = format!("otpauth://totp/Exemple:camille%40exemple.fr?secret={SECRET}&issuer=Exemple");
        let link = parse_otpauth_link(&uri).expect("valid link");
        assert_eq!((link.issuer.as_str(), link.account.as_str()), ("Exemple", "camille@exemple.fr"));
        assert_eq!(link.uri, uri);
    }

    #[test]
    fn issuer_parameter_wins_over_label_prefix() {
        let uri = format!("otpauth://totp/Old%20Name:camille?secret={SECRET}&issuer=New%20Name");
        let link = parse_otpauth_link(&uri).expect("valid link");
        assert_eq!((link.issuer.as_str(), link.account.as_str()), ("New Name", "camille"));
    }

    #[test]
    fn label_without_issuer_keeps_account_only() {
        let link = parse_otpauth_link(&format!("otpauth://totp/camille?secret={SECRET}")).expect("valid link");
        assert_eq!((link.issuer.as_str(), link.account.as_str()), ("", "camille"));
    }

    #[test]
    fn refuses_google_authenticator_export() {
        let err = parse_otpauth_link("otpauth-migration://offline?data=AAAA").unwrap_err();
        assert!(err.contains("Google Authenticator"));
    }

    #[test]
    fn refuses_hotp_missing_secret_and_other_schemes() {
        assert!(parse_otpauth_link(&format!("otpauth://hotp/x?secret={SECRET}&counter=1")).is_err());
        assert!(parse_otpauth_link("otpauth://totp/x?issuer=Y").is_err());
        assert!(parse_otpauth_link("otpauth://totp/x?secret=not*base32").is_err());
        assert!(parse_otpauth_link(&format!("https://exemple.fr/?secret={SECRET}")).is_err());
        assert!(parse_otpauth_link("otp").is_err());
    }

    #[test]
    fn names_compare_without_case_spaces_or_signs() {
        assert_eq!(match_key("Exemple.fr — Compte"), "exemplefrcompte");
        assert!(is_link(" OTPAUTH://totp/x"));
        assert!(!is_link("https://exemple.fr"));
    }
}
