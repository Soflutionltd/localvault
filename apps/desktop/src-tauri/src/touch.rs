use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use robius_authentication::{
    AndroidText, BiometricStrength, Context, PolicyBuilder, Text, WindowsText,
};
use security_framework::passwords::{
    PasswordOptions, delete_generic_password, generic_password, set_generic_password,
};
use tokio::sync::oneshot;
use vault_native_host::localvault_dir;
use zeroize::Zeroizing;

const SERVICE: &str = "com.localvault.desktop";
const ACCOUNT: &str = "master-password";

fn marker_path() -> PathBuf {
    localvault_dir().join("touchid.enabled")
}

pub fn is_enabled() -> bool {
    marker_path().exists()
}

pub fn store_password(password: &str) -> Result<(), String> {
    let _ = delete_generic_password(SERVICE, ACCOUNT);
    set_generic_password(SERVICE, ACCOUNT, password.as_bytes()).map_err(|err| err.to_string())?;
    let marker = marker_path();
    if let Some(parent) = marker.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(marker, b"1");
    Ok(())
}

pub fn clear_password() {
    let _ = delete_generic_password(SERVICE, ACCOUNT);
    let _ = std::fs::remove_file(marker_path());
}

pub async fn load_password(
    allow_biometrics: bool,
    allow_device_password: bool,
) -> Result<Zeroizing<String>, String> {
    if !allow_biometrics && !allow_device_password {
        return Err("déverrouillage par appareil désactivé dans les réglages".to_string());
    }
    authenticate(allow_biometrics, allow_device_password).await?;
    let options = PasswordOptions::new_generic_password(SERVICE, ACCOUNT);
    let mut bytes = match generic_password(options) {
        Ok(bytes) => bytes,
        Err(_) => {
            let _ = std::fs::remove_file(marker_path());
            return Err("aucun mot de passe enregistré pour Touch ID".to_string());
        }
    };
    let text = String::from_utf8(bytes.clone())
        .map_err(|_| "mot de passe Touch ID illisible".to_string())?;
    bytes.fill(0);
    Ok(Zeroizing::new(text))
}

async fn authenticate(allow_biometrics: bool, allow_device_password: bool) -> Result<(), String> {
    let mut builder = PolicyBuilder::new();
    if allow_biometrics {
        builder = builder.biometrics(Some(BiometricStrength::Strong));
    }
    if allow_device_password {
        builder = builder.password(true);
    }
    let policy = builder
        .build()
        .ok_or_else(|| "authentification système indisponible".to_string())?;
    let text = Text {
        android: AndroidText {
            title: "LocalVault",
            subtitle: None,
            description: None,
        },
        apple: "ouvrir LocalVault",
        windows: WindowsText::new_truncated("LocalVault", "Ouvrir le coffre"),
    };
    let (tx, rx) = oneshot::channel::<Result<(), String>>();
    let sender = Arc::new(Mutex::new(Some(tx)));
    Context::new(())
        .authenticate(text, &policy, move |result| {
            let outcome = result.map_err(|_| "authentification annulée".to_string());
            if let Ok(mut slot) = sender.lock()
                && let Some(tx) = slot.take()
            {
                let _ = tx.send(outcome);
            }
        })
        .map_err(|_| "authentification système indisponible".to_string())?;
    rx.await
        .map_err(|_| "authentification système interrompue".to_string())?
}
