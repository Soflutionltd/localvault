use std::sync::{Arc, Mutex};

use robius_authentication::{
    AndroidText, BiometricStrength, Context, PolicyBuilder, Text, WindowsText,
};
use security_framework::passwords::{
    PasswordOptions, delete_generic_password, generic_password, set_generic_password,
};
use tokio::sync::oneshot;
use zeroize::Zeroizing;

const SERVICE: &str = "com.localvault.desktop";
const ACCOUNT: &str = "master-password";

pub fn store_password(password: &str) -> Result<(), String> {
    let _ = delete_generic_password(SERVICE, ACCOUNT);
    set_generic_password(SERVICE, ACCOUNT, password.as_bytes()).map_err(|err| err.to_string())
}

pub async fn load_password() -> Result<Zeroizing<String>, String> {
    authenticate().await?;
    let options = PasswordOptions::new_generic_password(SERVICE, ACCOUNT);
    let mut bytes = generic_password(options)
        .map_err(|_| "aucun mot de passe enregistré pour Touch ID".to_string())?;
    let text = String::from_utf8(bytes.clone())
        .map_err(|_| "mot de passe Touch ID illisible".to_string())?;
    bytes.fill(0);
    Ok(Zeroizing::new(text))
}

async fn authenticate() -> Result<(), String> {
    let policy = PolicyBuilder::new()
        .biometrics(Some(BiometricStrength::Strong))
        .password(true)
        .build()
        .ok_or_else(|| "Touch ID indisponible".to_string())?;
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
            let outcome = result.map_err(|_| "authentification Touch ID annulée".to_string());
            if let Ok(mut slot) = sender.lock()
                && let Some(tx) = slot.take()
            {
                let _ = tx.send(outcome);
            }
        })
        .map_err(|_| "Touch ID indisponible".to_string())?;
    rx.await
        .map_err(|_| "authentification Touch ID interrompue".to_string())?
}
