use security_framework::access_control::{ProtectionMode, SecAccessControl};
use security_framework::passwords::{
    AccessControlOptions, PasswordOptions, delete_generic_password, generic_password,
    set_generic_password_options,
};
use zeroize::Zeroizing;

const SERVICE: &str = "com.localvault.desktop";
const ACCOUNT: &str = "master-password";

pub fn store_password(password: &str) -> Result<(), String> {
    let _ = delete_generic_password(SERVICE, ACCOUNT);
    let access = SecAccessControl::create_with_protection(
        Some(ProtectionMode::AccessibleWhenUnlockedThisDeviceOnly),
        AccessControlOptions::BIOMETRY_CURRENT_SET.bits(),
    )
    .map_err(|err| err.to_string())?;
    let mut options = PasswordOptions::new_generic_password(SERVICE, ACCOUNT);
    options.set_access_control(access);
    set_generic_password_options(password.as_bytes(), options).map_err(|err| err.to_string())
}

pub fn load_password() -> Result<Zeroizing<String>, String> {
    let options = PasswordOptions::new_generic_password(SERVICE, ACCOUNT);
    let mut bytes = generic_password(options).map_err(|err| err.to_string())?;
    let text = String::from_utf8(bytes.clone())
        .map_err(|_| "mot de passe Touch ID illisible".to_string())?;
    bytes.fill(0);
    Ok(Zeroizing::new(text))
}
