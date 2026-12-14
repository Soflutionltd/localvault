//! Opens `otpauth://` links (Safari "Set Up Verification Code", QR code links) in LocalVault.
//!
//! The link is kept here until the UI takes it, so a link that arrives while the vault is
//! locked is handled right after the user unlocks.

use std::sync::Mutex;

use percent_encoding::percent_decode_str;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, Url};
use tauri_plugin_deep_link::DeepLinkExt;

const LINK_EVENT: &str = "otpauth-link";

#[derive(Default)]
pub struct PendingOtpauthLink(Mutex<Option<String>>);

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct OtpauthLink {
    pub uri: String,
    pub issuer: String,
    pub account: String,
}

/// Validates an `otpauth://totp/...` link and reads the issuer and account from it.
pub fn parse_otpauth_link(raw: &str) -> Result<OtpauthLink, String> {
    let uri = raw.trim();
    if uri.to_ascii_lowercase().starts_with("otpauth-migration:") {
        return Err(
            "Export Google Authenticator détecté : utilisez l'import Google Authenticator dans Réglages."
                .into(),
        );
    }
    let invalid = || "Ce lien 2FA n'est pas valide.".to_string();
    let url = Url::parse(uri).map_err(|_| invalid())?;
    if url.scheme() != "otpauth" {
        return Err(invalid());
    }
    match url.host_str() {
        Some(host) if host.eq_ignore_ascii_case("totp") => {}
        Some(host) if host.eq_ignore_ascii_case("hotp") => {
            return Err("Ce lien utilise un code par compteur (HOTP), non pris en charge.".into());
        }
        _ => return Err(invalid()),
    }
    vault_core::totp_now(uri)
        .map_err(|_| "Ce lien 2FA ne contient pas de clé valide.".to_string())?;

    let label = percent_decode_str(url.path().trim_start_matches('/'))
        .decode_utf8_lossy()
        .into_owned();
    let (label_issuer, account) = match label.split_once(':') {
        Some((issuer, account)) => (issuer.trim().to_string(), account.trim().to_string()),
        None => (String::new(), label.trim().to_string()),
    };
    let issuer = url
        .query_pairs()
        .find(|(key, _)| key.eq_ignore_ascii_case("issuer"))
        .map(|(_, value)| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or(label_issuer);

    Ok(OtpauthLink {
        uri: uri.to_string(),
        issuer,
        account,
    })
}

/// On Windows and Linux a link starts a second process: the single-instance plugin hands it
/// to the running app (deep-link feature) and brings its window forward.
pub fn builder() -> tauri::Builder<tauri::Wry> {
    let builder = tauri::Builder::default();
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
        crate::show_main_window(app);
        crate::engine::invitation_file::receive_args(
            &crate::tauri_host::TauriHost::new(app.clone()),
            &argv,
        );
    }));
    builder
}

/// Registers the deep-link listener and picks up a link that launched the app.
pub fn listen(app: &AppHandle) {
    let handle = app.clone();
    app.deep_link()
        .on_open_url(move |event| receive(&handle, event.urls()));
    if let Ok(Some(urls)) = app.deep_link().get_current() {
        receive(app, urls);
    }
}

fn receive(app: &AppHandle, urls: Vec<Url>) {
    let Some(url) = urls
        .into_iter()
        .rev()
        .find(|url| matches!(url.scheme(), "otpauth" | "otpauth-migration"))
    else {
        return;
    };
    *app.state::<PendingOtpauthLink>()
        .0
        .lock()
        .unwrap_or_else(|err| err.into_inner()) = Some(url.to_string());
    crate::show_main_window(app);
    let _ = app.emit(LINK_EVENT, ());
}

/// Hands the pending link to the UI once, after it has checked the vault is unlocked.
#[tauri::command]
pub fn take_otpauth_link(
    pending: tauri::State<'_, PendingOtpauthLink>,
) -> Result<Option<OtpauthLink>, String> {
    let taken = pending
        .0
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .take();
    taken.as_deref().map(parse_otpauth_link).transpose()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "JBSWY3DPEHPK3PXP";

    #[test]
    fn reads_issuer_and_account_from_label_and_query() {
        let uri =
            format!("otpauth://totp/GitHub:alice%40example.com?secret={SECRET}&issuer=GitHub");
        let link = parse_otpauth_link(&uri).expect("valid link");
        assert_eq!(link.issuer, "GitHub");
        assert_eq!(link.account, "alice@example.com");
        assert_eq!(link.uri, uri);
    }

    #[test]
    fn issuer_parameter_wins_over_label_prefix() {
        let uri = format!("otpauth://totp/Old%20Name:bob?secret={SECRET}&issuer=New%20Name");
        let link = parse_otpauth_link(&uri).expect("valid link");
        assert_eq!(link.issuer, "New Name");
        assert_eq!(link.account, "bob");
    }

    #[test]
    fn label_without_issuer_keeps_account_only() {
        let link = parse_otpauth_link(&format!("otpauth://totp/carol?secret={SECRET}"))
            .expect("valid link");
        assert_eq!(link.issuer, "");
        assert_eq!(link.account, "carol");
    }

    #[test]
    fn refuses_google_authenticator_export() {
        let err = parse_otpauth_link("otpauth-migration://offline?data=AAAA").unwrap_err();
        assert!(err.contains("Google Authenticator"));
    }

    #[test]
    fn refuses_hotp_missing_secret_and_other_schemes() {
        assert!(
            parse_otpauth_link(&format!("otpauth://hotp/x?secret={SECRET}&counter=1")).is_err()
        );
        assert!(parse_otpauth_link("otpauth://totp/x?issuer=Y").is_err());
        assert!(parse_otpauth_link("otpauth://totp/x?secret=not*base32").is_err());
        assert!(parse_otpauth_link(&format!("https://example.com/?secret={SECRET}")).is_err());
    }
}
