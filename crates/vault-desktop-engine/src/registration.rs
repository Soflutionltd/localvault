//! Prepare a protected, closed vault before making it visible to the account picker.
use super::*;
use std::fs;

pub(super) fn register(
    state: &AppState,
    account_type: settings::AccountType,
    email: String,
    password: Zeroizing<String>,
    secret: Zeroizing<String>,
    code: String,
) -> Result<Value, String> {
    let email = email.trim();
    let Some((name, domain)) = email.split_once('@') else {
        return Err("Adresse e-mail invalide.".into());
    };
    if name.is_empty() || domain.contains('@') || !domain.contains('.') || email.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("Adresse e-mail invalide.".into());
    }
    if password.chars().count() < 12 {
        return Err("Utilisez au moins 12 caractères.".into());
    }
    let io = |error: std::io::Error| error.to_string();
    let root = localvault_dir();
    fs::create_dir_all(&root).map_err(io)?;
    let lock = fs::OpenOptions::new().create(true).truncate(false).write(true)
        .open(root.join("registration.lock")).map_err(io)?;
    lock.try_lock().map_err(|_| "Une inscription est déjà en cours.")?;
    let mut next = Settings::load().normalized();
    if next.disconnected_accounts.iter().any(|a| a.email.trim().eq_ignore_ascii_case(email) && Path::new(&a.db_path).is_file()) {
        return Err("Ce compte existe déjà sur cet ordinateur. Utilisez « Reconnecter ».".into());
    }
    if next.accounts.iter().any(|a| a.email.trim().eq_ignore_ascii_case(email) && Path::new(&a.db_path).is_file()) {
        return Err("Ce compte existe déjà sur cet appareil. Déverrouillez-le.".into());
    }
    let first = !primary_db_path().try_exists().map_err(io)?
        && next.accounts.iter().all(|a| !Path::new(&a.db_path).exists())
        && next.profile_email.is_empty() && next.accounts.len() == 1;
    let id = if first { PRIMARY_ACCOUNT_ID.to_owned() } else { format!("acc-{}", Uuid::new_v4().simple()) };
    let folder = account_dir(&id);
    let path = folder.join("vault.db");
    if first {
        next.profile_email = email.to_owned();
        next.profile_name = name.to_owned();
        next.accounts[0].db_path = path.display().to_string();
    } else {
        next.accounts.push(AccountRecord {
            id: id.clone(), name: name.to_owned(), email: email.to_owned(), color: "indigo".into(),
            db_path: path.display().to_string(), sync_folder_path: String::new(),
        });
    }
    next.active_account_id = id.clone();
    next.active_collection_id.clear();
    let next = next.normalized();

    // SQLite closes and checkpoints the private database before publication. A hard link
    // fails if a different process created the destination in the meantime.
    let staging = root.join(format!(".signup-{}", Uuid::new_v4()));
    fs::create_dir(&staging).map_err(io)?;
    let result = (|| {
        let staged = staging.join("vault.db");
        {
            let mut store = Store::create_with_account_totp(
                &staged, &password, &KdfParams::default(), &this_device_id()?, &secret, &code,
            ).map_err(|error| match error {
                vault_core::Error::Totp(_) => "Code incorrect ou expiré. Saisissez le nouveau code à six chiffres.".to_owned(),
                other => other.to_string(),
            })?;
            store.set_app(vault_core::AppKind::Desktop);
            ui(store.ensure_personal_vault())?;
        }
        fs::create_dir_all(&folder).map_err(io)?;
        fs::hard_link(&staged, &path).map_err(io)?;
        if let Err(message) = account_type.initialize(&id).and_then(|()| next.save()) {
            fs::remove_file(&path).map_err(io)?;
            return Err(message);
        }
        // Registration already verified a fresh code on this device.
        device::remember_login(&path);
        *state.settings.lock().unwrap_or_else(|e| e.into_inner()) = next;
        Ok(json!({ "created_account_id": id }))
    })();
    let _ = fs::remove_dir_all(&staging);
    result
}
