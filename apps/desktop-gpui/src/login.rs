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
