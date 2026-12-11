use std::path::PathBuf;

const SIDECARS: &[&str] = &["vault-mcp", "vault-native-host", "vault-cli"];

fn main() {
    ensure_dev_sidecar_stubs();
    tauri_build::try_build(
        tauri_build::Attributes::new().app_manifest(
            tauri_build::AppManifest::new().commands(&[
                "api",
                "check_for_update",
                "install_update",
                "take_otpauth_link",
            ]),
        ),
    )
    .expect("configuration Tauri");
}

fn ensure_dev_sidecar_stubs() {
    if std::env::var("PROFILE").as_deref() == Ok("release") {
        return;
    }
    let Ok(target) = std::env::var("TARGET") else {
        return;
    };
    let bin_dir = PathBuf::from("binaries");
    let _ = std::fs::create_dir_all(&bin_dir);
    let ext = if target.contains("windows") { ".exe" } else { "" };
    for name in SIDECARS {
        let path = bin_dir.join(format!("{name}-{target}{ext}"));
        if !path.exists() {
            let _ = std::fs::write(path, b"");
        }
    }
}
