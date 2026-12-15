use zeroize::Zeroizing;

// Every way of opening an account (window, browser, recovery and settings) must agree
// on the service and marker. The demo has a third service of its own.
#[cfg(feature = "gpui-unlock")]
pub const SERVICE: &str = "com.localvault.desktop.gpui";
#[cfg(not(feature = "gpui-unlock"))]
pub const SERVICE: &str = "com.localvault.desktop";

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn credential_account(account_id: &str) -> String {
    if account_id.is_empty() || account_id == crate::settings::PRIMARY_ACCOUNT_ID {
        "master-password".into()
    } else {
        format!("master-password-{account_id}")
    }
}

#[cfg(feature = "gpui-unlock")]
pub(crate) fn gpui_marker_dir() -> std::path::PathBuf {
    vault_native_host::localvault_dir().join("gpui-touch")
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn marker_path_for(account_id: &str) -> std::path::PathBuf {
    #[cfg(not(feature = "gpui-unlock"))]
    let root = vault_native_host::localvault_dir();
    let primary = account_id.is_empty() || account_id == crate::settings::PRIMARY_ACCOUNT_ID;
    #[cfg(feature = "gpui-unlock")]
    {
        // Keep account IDs out of paths, including on case-insensitive file systems.
        let id = if primary { "primary".to_owned() } else { hex::encode(account_id) };
        gpui_marker_dir().join(format!("{id}.enabled"))
    }
    #[cfg(not(feature = "gpui-unlock"))]
    if primary {
        root.join("touchid.enabled")
    } else {
        root.join(format!("touchid.{account_id}.enabled"))
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn write_marker(account_id: &str) -> Result<(), String> {
    let marker = marker_path_for(account_id);
    if let Some(parent) = marker.parent() {
        std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    std::fs::write(marker, b"1").map_err(|err| err.to_string())
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn remove_marker(account_id: &str) -> Result<(), String> {
    match std::fs::remove_file(marker_path_for(account_id)) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err.to_string()),
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::sync::{Arc, Mutex};

    use robius_authentication::{
        AndroidText, BiometricStrength, Context, Error as AuthError, Policy, PolicyBuilder, Text,
        WindowsText,
    };
    use security_framework::passwords::{
        PasswordOptions, delete_generic_password, generic_password, set_generic_password,
    };
    use tokio::sync::oneshot;
    use zeroize::Zeroizing;

    use super::{SERVICE, credential_account, marker_path_for};
    const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;

    pub fn is_enabled_for(account_id: &str) -> bool {
        marker_path_for(account_id).exists()
    }

    pub fn store_password_for(account_id: &str, password: &str) -> Result<(), String> {
        let key = credential_account(account_id);
        set_generic_password(SERVICE, &key, password.as_bytes()).map_err(|err| err.to_string())?;
        if let Err(err) = super::write_marker(account_id) {
            clear_password_for(account_id)?;
            return Err(err);
        }
        Ok(())
    }

    pub fn clear_password_for(account_id: &str) -> Result<(), String> {
        let key = credential_account(account_id);
        match delete_generic_password(SERVICE, &key) {
            Ok(()) => {}
            Err(err) if err.code() == ERR_SEC_ITEM_NOT_FOUND => {}
            Err(err) => return Err(err.to_string()),
        }
        super::remove_marker(account_id)
    }

    pub fn read_keychain_password_for(account_id: &str) -> Result<Zeroizing<String>, String> {
        let key = credential_account(account_id);
        let options = PasswordOptions::new_generic_password(SERVICE, &key);
        let mut bytes = match generic_password(options) {
            Ok(bytes) => bytes,
            Err(err) if err.code() == ERR_SEC_ITEM_NOT_FOUND => {
                super::remove_marker(account_id)?;
                return Err(
                    "Aucun mot de passe enregistré pour Touch ID. Déverrouillez une fois avec votre mot de passe."
                        .to_string(),
                );
            }
            Err(err) => {
                return Err(format!(
                    "Impossible de lire le Trousseau ({}) : {}. Saisissez votre mot de passe pour réenregistrer Touch ID.",
                    err.code(),
                    err
                ));
            }
        };
        let text = String::from_utf8(bytes.clone())
            .map_err(|_| "Mot de passe Touch ID illisible.".to_string())?;
        bytes.fill(0);
        Ok(Zeroizing::new(text))
    }

    pub async fn load_password_for(
        account_id: &str,
        allow_biometrics: bool,
        allow_device_password: bool,
    ) -> Result<Zeroizing<String>, String> {
        if !allow_biometrics && !allow_device_password {
            return Err("Déverrouillage avec l'appareil désactivé dans les réglages.".to_string());
        }
        authenticate(allow_biometrics, allow_device_password).await?;
        read_keychain_password_for(account_id)
    }

    pub(super) fn build_policy(allow_biometrics: bool, allow_device_password: bool) -> Option<Policy> {
        if !allow_biometrics && !allow_device_password {
            return None;
        }
        let mut builder = PolicyBuilder::new().companion(false);
        if allow_biometrics {
            builder = builder
                .biometrics(Some(BiometricStrength::Strong))
                .password(allow_device_password);
        } else {
            // On Apple platforms, robius-authentication maps password-only to None;
            // DeviceOwnerAuthentication (biometrics + password) is the only system policy
            // that allows unlocking with the macOS session password.
            builder = builder
                .biometrics(Some(BiometricStrength::Strong))
                .password(true);
        }
        builder.build()
    }

    pub(super) fn format_auth_error(err: AuthError) -> String {
        match err {
            AuthError::UserCanceled | AuthError::AppCanceled | AuthError::SystemCanceled => {
                "Touch ID annulé. Saisissez votre mot de passe.".to_string()
            }
            AuthError::UserFallback => "Saisissez votre mot de passe.".to_string(),
            AuthError::Authentication => {
                "Empreinte non reconnue. Réessayez ou saisissez votre mot de passe.".to_string()
            }
            AuthError::Exhausted => {
                "Touch ID est temporairement verrouillé après trop d'essais. Saisissez votre mot de passe."
                    .to_string()
            }
            AuthError::NotEnrolled | AuthError::NotConfigured => {
                "Aucune empreinte Touch ID enregistrée sur cet appareil.".to_string()
            }
            AuthError::Unavailable | AuthError::BiometryDisconnected | AuthError::NotPaired => {
                "Touch ID n'est pas disponible sur cet appareil (vérifiez le capteur ou activez le mot de passe Mac dans Réglages > Sécurité)."
                    .to_string()
            }
            AuthError::NotInteractive => {
                "L'invite Touch ID ne peut pas s'afficher en arrière-plan. Cliquez sur la fenêtre LocalVault et réessayez."
                    .to_string()
            }
            AuthError::PasscodeNotSet => {
                "Aucun mot de passe système n'est configuré sur cet appareil.".to_string()
            }
            other => format!("Échec de l'authentification système : {other}."),
        }
    }

    async fn authenticate(
        allow_biometrics: bool,
        allow_device_password: bool,
    ) -> Result<(), String> {
        authenticate_for("déverrouiller LocalVault", allow_biometrics, allow_device_password).await
    }

    /// Asks for Touch ID (or the macOS session password) to approve an action, without reading the keychain.
    pub async fn confirm_presence(reason: &str) -> Result<(), String> {
        authenticate_for(reason, true, true).await
    }

    async fn authenticate_for(
        reason: &str,
        allow_biometrics: bool,
        allow_device_password: bool,
    ) -> Result<(), String> {
        let policy = build_policy(allow_biometrics, allow_device_password)
            .ok_or_else(|| "Authentification système indisponible.".to_string())?;
        let text = Text {
            android: AndroidText {
                title: "LocalVault",
                subtitle: None,
                description: None,
            },
            apple: reason,
            windows: WindowsText::new_truncated("LocalVault", "Ouvrir le coffre"),
        };
        let (tx, rx) = oneshot::channel::<Result<(), String>>();
        let sender = Arc::new(Mutex::new(Some(tx)));
        Context::new(())
            .authenticate(text, &policy, move |result| {
                let outcome = result.map_err(format_auth_error);
                if let Ok(mut slot) = sender.lock()
                    && let Some(tx) = slot.take()
                {
                    let _ = tx.send(outcome);
                }
            })
            .map_err(format_auth_error)?;
        rx.await
            .map_err(|_| "Authentification système interrompue.".to_string())?
    }
}

#[cfg(target_os = "windows")]
mod imp {
    use std::sync::{Arc, Mutex};

    use keyring::Entry;
    use robius_authentication::{
        AndroidText, BiometricStrength, Context, Error as AuthError, Policy, PolicyBuilder, Text,
        WindowsText,
    };
    use tokio::sync::oneshot;
    use zeroize::Zeroizing;

    use super::{SERVICE, credential_account, marker_path_for};

    pub fn is_enabled_for(account_id: &str) -> bool {
        marker_path_for(account_id).exists()
    }

    pub fn store_password_for(account_id: &str, password: &str) -> Result<(), String> {
        let key = credential_account(account_id);
        let entry = Entry::new(SERVICE, &key).map_err(|err| err.to_string())?;
        entry.set_password(password).map_err(|err| err.to_string())?;
        if let Err(err) = super::write_marker(account_id) {
            clear_password_for(account_id)?;
            return Err(err);
        }
        Ok(())
    }

    pub fn clear_password_for(account_id: &str) -> Result<(), String> {
        let key = credential_account(account_id);
        let entry = Entry::new(SERVICE, &key).map_err(|err| err.to_string())?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => {}
            Err(err) => return Err(err.to_string()),
        }
        super::remove_marker(account_id)
    }

    fn format_auth_error(err: AuthError) -> String {
        match err {
            AuthError::UserCanceled | AuthError::AppCanceled | AuthError::SystemCanceled => {
                "Windows Hello annulé. Saisissez votre mot de passe.".to_string()
            }
            AuthError::UserFallback => "Saisissez votre mot de passe.".to_string(),
            AuthError::Authentication => {
                "Vérification Windows Hello refusée. Réessayez ou saisissez votre mot de passe."
                    .to_string()
            }
            AuthError::Exhausted => {
                "Windows Hello est temporairement verrouillé après trop d'essais. Saisissez votre mot de passe."
                    .to_string()
            }
            AuthError::NotEnrolled | AuthError::NotConfigured => {
                "Windows Hello n'est pas configuré sur ce PC (Paramètres Windows > Comptes > Options de connexion)."
                    .to_string()
            }
            AuthError::Unavailable | AuthError::BiometryDisconnected | AuthError::NotPaired => {
                "Windows Hello est indisponible sur ce PC. Saisissez votre mot de passe."
                    .to_string()
            }
            other => format!("Échec Windows Hello : {other}."),
        }
    }

    async fn authenticate() -> Result<(), String> {
        authenticate_for("Déverrouiller votre coffre").await
    }

    /// Asks for Windows Hello to approve an action, without reading the credential store.
    pub async fn confirm_presence(reason: &str) -> Result<(), String> {
        authenticate_for(reason).await
    }

    async fn authenticate_for(reason: &str) -> Result<(), String> {
        // On Windows, robius-authentication requires both biometrics and password fallback enabled
        // because Windows Hello always allows PIN / Windows credentials fallback.
        let policy: Policy = PolicyBuilder::new()
            .biometrics(Some(BiometricStrength::Strong))
            .password(true)
            .build()
            .ok_or_else(|| "Windows Hello indisponible.".to_string())?;
        let text = Text {
            android: AndroidText {
                title: "LocalVault",
                subtitle: None,
                description: None,
            },
            apple: "déverrouiller LocalVault",
            windows: WindowsText::new_truncated("LocalVault", reason),
        };
        let (tx, rx) = oneshot::channel::<Result<(), String>>();
        let sender = Arc::new(Mutex::new(Some(tx)));
        Context::new(())
            .authenticate(text, &policy, move |result| {
                let outcome = result.map_err(format_auth_error);
                if let Ok(mut slot) = sender.lock()
                    && let Some(tx) = slot.take()
                {
                    let _ = tx.send(outcome);
                }
            })
            .map_err(format_auth_error)?;
        rx.await
            .map_err(|_| "Authentification Windows Hello interrompue.".to_string())?
    }

    pub async fn load_password_for(
        account_id: &str,
        allow_biometrics: bool,
        allow_device_password: bool,
    ) -> Result<Zeroizing<String>, String> {
        if !allow_biometrics && !allow_device_password {
            return Err("Déverrouillage avec l'appareil désactivé dans les réglages.".to_string());
        }
        authenticate().await?;
        let key = credential_account(account_id);
        let entry = Entry::new(SERVICE, &key).map_err(|err| err.to_string())?;
        match entry.get_password() {
            Ok(secret) => Ok(Zeroizing::new(secret)),
            Err(keyring::Error::NoEntry) => {
                super::remove_marker(account_id)?;
                Err(
                    "Aucun mot de passe enregistré pour Windows Hello. Déverrouillez une fois avec votre mot de passe."
                        .to_string(),
                )
            }
            Err(err) => Err(format!(
                "Impossible de lire le Gestionnaire d'informations d'identification Windows : {err}."
            )),
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod imp {
    use zeroize::Zeroizing;

    pub fn is_enabled_for(_account_id: &str) -> bool {
        false
    }

    pub fn store_password_for(_account_id: &str, _password: &str) -> Result<(), String> {
        Err("Le déverrouillage biométrique système est pris en charge sur macOS et Windows.".to_string())
    }

    pub fn clear_password_for(_account_id: &str) -> Result<(), String> {
        Ok(())
    }

    pub async fn load_password_for(
        _account_id: &str,
        _allow_biometrics: bool,
        _allow_device_password: bool,
    ) -> Result<Zeroizing<String>, String> {
        Err("Utilisez votre mot de passe pour déverrouiller LocalVault sur cet appareil.".to_string())
    }

    pub async fn confirm_presence(_reason: &str) -> Result<(), String> {
        Err("Aucune confirmation système (Touch ID, Windows Hello) sur cet appareil : désactivez la confirmation des actions de l'agent dans Réglages > Sécurité pour les autoriser.".to_string())
    }
}

pub fn is_supported() -> bool {
    cfg!(any(target_os = "macos", target_os = "windows"))
}

pub fn platform_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Touch ID sur ce Mac"
    } else if cfg!(target_os = "windows") {
        "Windows Hello sur ce PC"
    } else {
        ""
    }
}

pub fn short_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Touch ID"
    } else if cfg!(target_os = "windows") {
        "Windows Hello"
    } else {
        ""
    }
}

pub fn os_name() -> &'static str {
    std::env::consts::OS
}

pub fn is_enabled_for(account_id: &str) -> bool {
    imp::is_enabled_for(account_id)
}

pub fn store_password_for(account_id: &str, password: &str) -> Result<(), String> {
    imp::store_password_for(account_id, password)
}

pub fn clear_password_for(account_id: &str) -> Result<(), String> {
    imp::clear_password_for(account_id)
}

pub async fn load_password_for(
    account_id: &str,
    allow_biometrics: bool,
    allow_device_password: bool,
) -> Result<Zeroizing<String>, String> {
    imp::load_password_for(account_id, allow_biometrics, allow_device_password).await
}

/// Asks the person at the computer to approve an action (Touch ID, Windows Hello); `reason` completes the system
/// prompt ("LocalVault veut <reason>" on macOS).
pub async fn confirm_presence(reason: &str) -> Result<(), String> {
    imp::confirm_presence(reason).await
}

#[cfg(target_os = "macos")]
pub fn read_keychain_password_for(account_id: &str) -> Result<Zeroizing<String>, String> {
    imp::read_keychain_password_for(account_id)
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use robius_authentication::Error as AuthError;

    use super::imp::{build_policy, format_auth_error};

    #[test]
    fn policy_builder_covers_all_combinations() {
        assert!(build_policy(false, false).is_none());
        assert!(build_policy(true, true).is_some());
        assert!(build_policy(true, false).is_some());
        assert!(build_policy(false, true).is_some());
    }

    #[test]
    fn format_auth_error_produces_clear_messages() {
        assert!(format_auth_error(AuthError::UserCanceled).contains("annulé"));
        assert!(format_auth_error(AuthError::Unavailable).contains("disponible"));
        assert!(format_auth_error(AuthError::NotInteractive).contains("arrière-plan"));
    }
}
