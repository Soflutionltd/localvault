//! The installed replacement owns the existing LocalVault login item. A
//! development binary, a demo or a disk image must never redirect it.
use std::path::Path;
use auto_launch::AutoLaunchBuilder;

pub const HIDDEN: &str = "--hidden";

fn installed_mac(exe: &Path, home: Option<&Path>) -> bool {
    const RELATIVE: &str = "Applications/LocalVault.app/Contents/MacOS/localvault";
    exe == Path::new("/").join(RELATIVE) || home.is_some_and(|home| exe == home.join(RELATIVE))
}

fn installed(exe: &Path) -> bool {
    if cfg!(target_os = "macos") {
        return installed_mac(exe, std::env::home_dir().as_deref());
    }
    if cfg!(windows) {
        return ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"].into_iter()
            .filter_map(std::env::var_os)
            .any(|base| exe == Path::new(&base).join("LocalVault/localvault.exe")
                || exe == Path::new(&base).join("Programs/LocalVault/localvault.exe"));
    }
    matches!(exe.to_str(), Some("/usr/bin/localvault" | "/opt/localvault/localvault"))
        || (exe.is_absolute() && exe.extension().is_some_and(|ext| ext == "AppImage")
            && exe.file_stem().and_then(|stem| stem.to_str()).is_some_and(|name| name.starts_with("LocalVault")))
}

/// Native messaging must still work when the AppImage mount disappears.
fn host_path(exe: &Path, image: Option<&Path>, home: &Path) -> std::io::Result<std::path::PathBuf> {
    let source = exe.with_file_name(if cfg!(windows) { "vault-native-host.exe" } else { "vault-native-host" });
    if image.is_none() {
        return Ok(source);
    }
    let dir = home.join(".local/share/localvault/bin");
    std::fs::create_dir_all(&dir)?;
    let mut helper = tempfile::NamedTempFile::new_in(&dir)?;
    std::io::copy(&mut std::fs::File::open(&source)?, &mut helper)?;
    helper.as_file().set_permissions(source.metadata()?.permissions())?;
    helper.as_file().sync_all()?;
    let destination = dir.join("vault-native-host");
    helper.persist(&destination)?;
    Ok(destination)
}

fn preferred_id(manifest: &str) -> Option<String> {
    let json: serde_json::Value = serde_json::from_str(manifest).ok()?;
    json["allowed_origins"].as_array()?.iter().find_map(|origin| {
        let id = origin.as_str()?.strip_prefix("chrome-extension://")?.strip_suffix('/')?;
        (id.len() == 32 && id.bytes().all(|b| (b'a'..=b'p').contains(&b))
            && id != vault_native_host::CHROME_DEV_EXTENSION_ID
            && id != vault_native_host::CHROME_STORE_EXTENSION_ID).then(|| id.to_owned())
    })
}

pub(crate) fn manual_host_path(selected: String) -> Result<String, String> {
    if cfg!(target_os = "linux")
        && let Some(image) = std::env::var_os("APPIMAGE")
        && let Ok(exe) = std::env::current_exe()
        && Path::new(&selected) == exe.with_file_name("vault-native-host")
    {
        let home = std::env::home_dir().ok_or("Dossier personnel introuvable.")?;
        let path = host_path(&exe, Some(Path::new(&image)), &home).map_err(|err| err.to_string())?;
        return path.into_os_string().into_string().map_err(|_| "Chemin de l’hôte illisible.".to_owned());
    }
    Ok(selected)
}

pub fn register_browser(engine: &crate::engine::Engine) -> Result<(), String> {
    if cfg!(debug_assertions) || cfg!(test) || std::env::args_os().any(|arg| arg == "--demo") {
        return Ok(());
    }
    let exe = std::env::current_exe().map_err(|err| err.to_string())?;
    let image = std::env::var_os("APPIMAGE").filter(|_| cfg!(target_os = "linux")).map(std::path::PathBuf::from);
    if !installed(image.as_deref().unwrap_or(&exe)) {
        return Ok(());
    }
    let home = std::env::home_dir().ok_or("Dossier personnel introuvable.")?;
    let host = host_path(&exe, image.as_deref(), &home).map_err(|err| err.to_string())?;
    let manifest = if cfg!(windows) {
        vault_native_host::localvault_dir()
    } else if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Google/Chrome/NativeMessagingHosts")
    } else {
        home.join(".config/google-chrome/NativeMessagingHosts")
    }.join("com.localvault.host.json");
    let extension_id = match std::fs::read_to_string(manifest) {
        Ok(previous) => {
            // Do not replace a working, manually selected host or copy its path to another browser.
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(&previous)
                && let Some(path) = json["path"].as_str().map(Path::new)
                && path != host && path.is_absolute() && path.is_file()
                && path != exe.with_file_name("vault-native-host")
                && preferred_id(&previous).is_some()
            {
                return Ok(());
            }
            preferred_id(&previous)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return Err("Impossible de lire la configuration du navigateur.".into()),
    }.unwrap_or_else(|| vault_native_host::CHROME_STORE_EXTENSION_ID.to_owned());
    engine.run(vault_desktop_engine::Command::InstallHost {
        host_path: host.to_str().ok_or("Chemin de l’hôte illisible.")?.to_owned(),
        extension_id,
    })?;
    Ok(())
}

pub fn apply(enabled: bool) -> Result<(), String> {
    if cfg!(debug_assertions) || cfg!(test) || std::env::args_os().any(|arg| arg == "--demo") {
        return Ok(());
    }
    let exe = if cfg!(target_os = "linux") && let Some(path) = std::env::var_os("APPIMAGE") {
        std::path::PathBuf::from(path)
    } else {
        std::env::current_exe().map_err(|err| format!("ouverture avec la session : {err}"))?
    };
    if !installed(&exe) {
        return Ok(());
    }
    let path = exe.to_str().ok_or("ouverture avec la session : chemin illisible")?;
    let mut builder = AutoLaunchBuilder::new();
    builder.set_app_name("LocalVault").set_app_path(path).set_args(&[HIDDEN]);
    let item = builder.build().map_err(|err| format!("ouverture avec la session : {err}"))?;
    if enabled && cfg!(windows) && item.is_enabled().unwrap_or(false) {
        return Ok(());
    }
    if enabled { item.enable() } else { item.disable() }
        .map_err(|err| format!("ouverture avec la session : {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registration_preserves_the_authorized_custom_extension() {
        let make = |id| vault_native_host::native_manifest(Path::new("vault-native-host"), id).unwrap();
        let custom = "a".repeat(32);
        assert_eq!(preferred_id(&make(&custom)).as_deref(), Some(custom.as_str()));
        assert_eq!(preferred_id(&make(vault_native_host::CHROME_STORE_EXTENSION_ID)), None);
        assert_eq!(preferred_id(r#"{"allowed_origins":["chrome-extension://*/"]}"#), None);
    }

    #[test]
    fn native_host_survives_the_end_of_an_appimage_mount() {
        let home = tempfile::tempdir().unwrap();
        let mount = tempfile::tempdir().unwrap();
        let exe = mount.path().join("localvault");
        let source = host_path(&exe, None, home.path()).unwrap();
        std::fs::write(&source, b"host").unwrap();
        let stable = host_path(&exe, Some(Path::new("/opt/LocalVault.AppImage")), home.path()).unwrap();
        drop(mount);
        assert!(stable.starts_with(home.path()));
        assert_eq!(std::fs::read(stable).unwrap(), b"host");
    }

    #[test]
    fn only_the_installed_replacement_can_own_the_login_item_on_mac() {
        let home = Some(Path::new("/Users/camille"));
        for base in ["/Applications", "/Users/camille/Applications"] {
            assert!(installed_mac(&Path::new(base).join("LocalVault.app/Contents/MacOS/localvault"), home));
        }
        for base in ["/Volumes/LocalVault", "/private/AppTranslocation/Applications", "/tmp", "/Users/other/Applications"] {
            assert!(!installed_mac(&Path::new(base).join("LocalVault.app/Contents/MacOS/localvault"), home));
        }
        assert!(!installed_mac(Path::new("/Applications/LocalVault GPUI.app/Contents/MacOS/localvault"), home));
        assert!(!installed_mac(Path::new("/repo/target/release/localvault-gpui"), home));
    }
}
