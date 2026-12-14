use std::fs;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;

const MAX_CAPTURE_BYTES: usize = 16 * 1024 * 1024;
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

#[derive(Debug, PartialEq, Eq)]
pub enum CaptureOutcome {
    Captured(String),
    Cancelled,
}

struct TempCaptureFile {
    path: PathBuf,
}

impl TempCaptureFile {
    fn new() -> Self {
        let name = format!("localvault-qr-capture-{}.png", uuid::Uuid::new_v4());
        Self {
            path: std::env::temp_dir().join(name),
        }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempCaptureFile {
    fn drop(&mut self) {
        if self.path.exists() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn encode_captured_png(bytes: &[u8]) -> Result<String, String> {
    if bytes.is_empty() {
        return Err("Capture vide.".into());
    }
    if bytes.len() > MAX_CAPTURE_BYTES {
        return Err("La zone capturée est trop volumineuse (16 Mo maximum).".into());
    }
    if bytes.len() < PNG_SIGNATURE.len() || bytes[..8] != PNG_SIGNATURE {
        return Err("La capture d'écran n'est pas une image PNG valide.".into());
    }
    Ok(format!("data:image/png;base64,{}", BASE64.encode(bytes)))
}

fn read_captured_file(path: &Path) -> Result<CaptureOutcome, String> {
    if !path.exists() {
        return Ok(CaptureOutcome::Cancelled);
    }
    let meta = fs::metadata(path).map_err(|err| err.to_string())?;
    if meta.len() == 0 {
        return Ok(CaptureOutcome::Cancelled);
    }
    if meta.len() > MAX_CAPTURE_BYTES as u64 {
        return Err("La zone capturée est trop volumineuse (16 Mo maximum).".into());
    }
    let bytes = fs::read(path).map_err(|err| err.to_string())?;
    encode_captured_png(&bytes).map(CaptureOutcome::Captured)
}

/// Launch the OS native interactive region capture tool (supports multi-monitor setups).
/// Must be called from a blocking thread (`tokio::task::spawn_blocking`).
pub fn capture_interactive_region() -> Result<CaptureOutcome, String> {
    #[cfg(target_os = "macos")]
    {
        let tmp = TempCaptureFile::new();
        let output = std::process::Command::new("/usr/sbin/screencapture")
            .args(["-i", "-s", "-x"])
            .arg(tmp.path())
            .output()
            .map_err(|err| format!("Impossible de lancer la capture d'écran macOS : {err}"))?;

        if !tmp.path().exists() {
            if output.status.success() {
                return Ok(CaptureOutcome::Cancelled);
            }
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            if stderr.is_empty() {
                return Ok(CaptureOutcome::Cancelled);
            }
            return Err(format!(
                "Capture d'écran impossible ({stderr}). Vérifiez l'autorisation « Enregistrement de l'écran » dans Réglages Système ou importez un fichier image."
            ));
        }

        read_captured_file(tmp.path())
    }

    #[cfg(target_os = "windows")]
    {
        let tmp = TempCaptureFile::new();
        let dest = tmp.path().to_string_lossy().replace('\'', "''");
        let script = format!(
            r#"
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
$beforeKey = ''
if ([System.Windows.Forms.Clipboard]::ContainsImage()) {{
  $img0 = [System.Windows.Forms.Clipboard]::GetImage()
  if ($img0 -ne $null) {{
    $ms0 = New-Object System.IO.MemoryStream
    $img0.Save($ms0, [System.Drawing.Imaging.ImageFormat]::Png)
    $beforeKey = [Convert]::ToBase64String($ms0.ToArray())
    $ms0.Dispose()
    $img0.Dispose()
  }}
}}
Start-Process 'ms-screenclip:'
$deadline = (Get-Date).AddSeconds(60)
while ((Get-Date) -lt $deadline) {{
  Start-Sleep -Milliseconds 250
  if ([System.Windows.Forms.Clipboard]::ContainsImage()) {{
    $img = [System.Windows.Forms.Clipboard]::GetImage()
    if ($img -ne $null) {{
      $ms = New-Object System.IO.MemoryStream
      $img.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
      $bytes = $ms.ToArray()
      $curKey = [Convert]::ToBase64String($bytes)
      $ms.Dispose()
      $img.Dispose()
      if ($curKey -ne $beforeKey -and $bytes.Length -gt 0) {{
        [System.IO.File]::WriteAllBytes('{dest}', $bytes)
        try {{ [System.Windows.Forms.Clipboard]::Clear() }} catch {{}}
        exit 0
      }}
    }}
  }}
}}
exit 2
"#
        );
        let status = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-STA",
                "-WindowStyle",
                "Hidden",
                "-Command",
                &script,
            ])
            .status()
            .map_err(|err| format!("Impossible d'ouvrir l'outil Capture d'écran Windows : {err}"))?;

        if !tmp.path().exists() {
            if status.code() == Some(2) || status.success() {
                return Ok(CaptureOutcome::Cancelled);
            }
            return Err("Capture d'écran Windows interrompue.".into());
        }
        read_captured_file(tmp.path())
    }

    #[cfg(target_os = "linux")]
    {
        let tmp = TempCaptureFile::new();
        let path_str = tmp.path().to_string_lossy().to_string();

        // 1. Wayland slurp + grim
        if let Ok(slurp) = std::process::Command::new("slurp").output() {
            if !slurp.status.success() {
                return Ok(CaptureOutcome::Cancelled);
            }
            let region = String::from_utf8_lossy(&slurp.stdout).trim().to_string();
            if region.is_empty() {
                return Ok(CaptureOutcome::Cancelled);
            }
            let grim = std::process::Command::new("grim")
                .args(["-g", &region, &path_str])
                .status();
            if let Ok(st) = grim
                && st.success()
            {
                return read_captured_file(tmp.path());
            }
        }

        // 2. Standard desktop environment interactive region tools
        let candidates: &[(&str, &[&str])] = &[
            ("gnome-screenshot", &["-a", "-f", &path_str]),
            ("spectacle", &["-b", "-r", "-n", "-o", &path_str]),
            ("xfce4-screenshooter", &["-r", "-s", &path_str]),
            ("maim", &["-s", &path_str]),
            ("scrot", &["-s", &path_str]),
        ];
        for (bin, args) in candidates {
            match std::process::Command::new(bin).args(*args).status() {
                Ok(_) => return read_captured_file(tmp.path()),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
                Err(err) => return Err(format!("Impossible de lancer {bin} : {err}")),
            }
        }

        Err("Aucun outil de capture de zone trouvé (slurp/grim, gnome-screenshot, spectacle, maim ou scrot). Importez un fichier image ou collez la capture.".into())
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        Err("Capture d'écran interactive non prise en charge sur ce système.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TINY_PNG_B64: &str =
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";

    #[test]
    fn encodes_valid_png_and_rejects_invalid_bytes() {
        let png = BASE64.decode(TINY_PNG_B64).expect("valid b64");
        let encoded = encode_captured_png(&png).expect("valid png");
        assert!(encoded.starts_with("data:image/png;base64,"));

        assert!(encode_captured_png(&[]).is_err());
        assert!(encode_captured_png(b"<svg></svg>").is_err());
    }

    #[test]
    fn temp_capture_file_cleans_up_automatically_on_drop() {
        let path = {
            let tmp = TempCaptureFile::new();
            let png = BASE64.decode(TINY_PNG_B64).expect("valid b64");
            fs::write(tmp.path(), &png).expect("write tmp");
            assert!(tmp.path().exists());
            let outcome = read_captured_file(tmp.path()).expect("read captured");
            assert!(matches!(outcome, CaptureOutcome::Captured(_)));
            tmp.path().to_path_buf()
        };
        assert!(!path.exists());
    }
}
