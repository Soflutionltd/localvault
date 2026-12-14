//! When Touch ID or the password of this computer may stand in for the password of an account.

use super::settings::Settings;

pub struct DeviceUnlockPolicy {
    pub allowed: bool,
    pub allow_biometrics: bool,
    pub allow_mac_password: bool,
    pub reason: Option<String>,
}

pub fn evaluate_device_unlock(
    settings: &Settings,
    has_keychain_secret: bool,
    master_unlocked_this_run: bool,
    now_epoch: u64,
) -> DeviceUnlockPolicy {
    if !has_keychain_secret {
        return DeviceUnlockPolicy {
            allowed: false,
            allow_biometrics: false,
            allow_mac_password: false,
            reason: None,
        };
    }
    if settings.unlock_with_device == "never" {
        return DeviceUnlockPolicy {
            allowed: false,
            allow_biometrics: false,
            allow_mac_password: false,
            reason: Some("Déverrouillage avec l'appareil désactivé dans les réglages.".into()),
        };
    }
    if !settings.unlock_with_touch_id && !settings.unlock_with_mac_password {
        return DeviceUnlockPolicy {
            allowed: false,
            allow_biometrics: false,
            allow_mac_password: false,
            reason: Some("Touch ID et mot de passe Mac sont désactivés dans Sécurité.".into()),
        };
    }
    if settings.unlock_with_device == "after_master" && !master_unlocked_this_run {
        return DeviceUnlockPolicy {
            allowed: false,
            allow_biometrics: false,
            allow_mac_password: false,
            reason: Some("Saisissez votre mot de passe une première fois pour activer Touch ID sur cette session.".into()),
        };
    }
    if settings.require_master_password_days > 0 {
        let max_age = u64::from(settings.require_master_password_days).saturating_mul(86_400);
        if settings.last_master_unlock_epoch == 0
            || now_epoch.saturating_sub(settings.last_master_unlock_epoch) >= max_age
        {
            return DeviceUnlockPolicy {
                allowed: false,
                allow_biometrics: false,
                allow_mac_password: false,
                reason: Some("Vérification périodique : saisissez votre mot de passe.".into()),
            };
        }
    }
    DeviceUnlockPolicy {
        allowed: true,
        allow_biometrics: settings.unlock_with_touch_id,
        allow_mac_password: settings.unlock_with_mac_password,
        reason: None,
    }
}
