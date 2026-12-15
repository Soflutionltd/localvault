//! What tells this computer from another: its hardware identifier and the name its owner gave it.

/// This computer's own hardware identifier, which a copied vault file does not carry along.
pub fn this_device_id() -> Result<String, String> {
    let id = match machine_uid::get() {
        Ok(id) if !id.trim().is_empty() => Ok(id),
        Ok(_) => keychain_device_id("identifiant matériel vide".into()),
        Err(err) => keychain_device_id(err.to_string()),
    }?;
    // The Rust desktop requires its own first proof, even after a Tauri login.
    Ok(if cfg!(feature = "gpui-unlock") { format!("gpui-v1:{id}") } else { id })
}

/// When the hardware identifier cannot be read (the Mac App Store sandbox may refuse it), a
/// random identifier kept in this Mac's keychain stands in: a vault copied to another Mac
/// still does not find it there.
#[cfg(target_os = "macos")]
fn keychain_device_id(cause: String) -> Result<String, String> {
    use security_framework::passwords::{generic_password, set_generic_password, PasswordOptions};
    const SERVICE: &str = "com.localvault.desktop.device-id";
    const ACCOUNT: &str = "this-device";
    if let Ok(bytes) = generic_password(PasswordOptions::new_generic_password(SERVICE, ACCOUNT))
        && let Ok(id) = String::from_utf8(bytes)
        && id.len() >= 32
    {
        return Ok(id);
    }
    let fresh = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    set_generic_password(SERVICE, ACCOUNT, fresh.as_bytes()).map_err(|err| {
        format!("identifiant de cet ordinateur illisible ({cause}) et trousseau indisponible : {err}")
    })?;
    Ok(fresh)
}

#[cfg(not(target_os = "macos"))]
fn keychain_device_id(cause: String) -> Result<String, String> {
    Err(format!("identifiant de cet ordinateur illisible : {cause}"))
}

pub fn device_name() -> String {
    #[cfg(target_os = "macos")]
    {
        let output = std::process::Command::new("scutil")
            .args(["--get", "ComputerName"])
            .output();
        if let Ok(output) = output {
            let name = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !name.is_empty() {
                return name;
            }
        }
        "Mac".into()
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var("COMPUTERNAME")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Windows".into())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        std::fs::read_to_string("/etc/hostname")
            .ok()
            .or_else(|| std::env::var("HOSTNAME").ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Linux".into())
    }
}
