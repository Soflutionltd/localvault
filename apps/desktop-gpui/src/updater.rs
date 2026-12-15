//! Update check of the Rust app, on the same contract as the shipped app's Tauri updater: the
//! manifest `latest.json` of the latest GitHub release, and an archive signed with minisign.
//!
//! Checks for GPUI packages, verifies their contents and opens the platform installer
//! only after the user has asked for it.

use std::collections::BTreeMap;
use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use minisign_verify::{PublicKey, Signature};
use serde::Deserialize;

/// Must stay the endpoint of `plugins.updater.endpoints` in `apps/desktop/src-tauri/tauri.conf.json`.
pub const MANIFEST_URL: &str =
    "https://github.com/Soflutionltd/localvault/releases/latest/download/latest.json";

/// The minisign public key of LocalVault's releases, as `plugins.updater.pubkey` writes it in
/// `apps/desktop/src-tauri/tauri.conf.json` (base64 of the minisign public key file).
pub const PUBLIC_KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDJGRDI4M0EzMUEyQ0NGRTYKUldUbXp5d2FvNFBTTHgyTHVjVnZJU3hjcXBpemVLVkd3aHl5SEhrSXRQaU04QVp5NE9RRGU0MHUK";

/// Archives are only ever taken from the releases of LocalVault's own repository: the manifest
/// is not signed, so it must not be able to send the download anywhere else.
const DOWNLOAD_PREFIX: &str = "https://github.com/Soflutionltd/localvault/releases/download/";

const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);

/// Why an update could not be checked or its archive was refused.
#[derive(Debug, PartialEq, Eq)]
pub enum UpdateError {
    /// The manifest could not be fetched.
    Network(String),
    /// The manifest is not the JSON the release script writes.
    Manifest(String),
    /// A version is not `major.minor.patch`.
    Version(String),
    /// The manifest has no archive for this kind of computer.
    NoPlatform(String),
    /// The archive would come from somewhere else than LocalVault's releases.
    ForeignUrl(String),
    /// The public key or the signature is not readable minisign.
    Encoding,
    /// The bytes are not the ones the publisher signed.
    BadSignature,
    /// The signature is valid but was made for another version (an older archive replayed).
    OtherVersion { expected: String, signed: Option<String> },
}

impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Network(_) => write!(f, "Impossible de vérifier les mises à jour."),
            Self::Manifest(_) => write!(f, "Manifeste de mise à jour illisible."),
            Self::Version(version) => write!(f, "Numéro de version illisible : {version}"),
            Self::NoPlatform(platform) => {
                write!(f, "Aucune mise à jour publiée pour cet ordinateur ({platform}).")
            }
            Self::ForeignUrl(url) => write!(f, "Adresse de mise à jour refusée : {url}"),
            Self::Encoding => write!(f, "Signature de mise à jour illisible."),
            Self::BadSignature => write!(f, "La signature de la mise à jour est invalide."),
            Self::OtherVersion { expected, signed } => match signed {
                Some(signed) => write!(
                    f,
                    "La mise à jour est signée pour la version {signed}, pas pour la version {expected}."
                ),
                None => write!(
                    f,
                    "La signature de la mise à jour ne dit pas pour quelle version elle a été faite (attendue : {expected})."
                ),
            },
        }
    }
}

impl std::error::Error for UpdateError {}

/// One archive of the manifest.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PlatformEntry {
    /// The content of the archive's `.sig` file (base64 of a minisign signature).
    pub signature: String,
    pub url: String,
}

/// `latest.json`, as `apps/desktop/scripts/release.sh` and `.github/workflows/release.yml` write it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Manifest {
    pub version: String,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub pub_date: Option<String>,
    pub platforms: BTreeMap<String, PlatformEntry>,
}

/// A newer version this computer can install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvailableUpdate {
    pub version: String,
    pub current_version: String,
    pub notes: Option<String>,
    /// Where the signed archive is.
    pub url: String,
    /// The signature the archive must carry, to give to [`verify_archive`].
    pub signature: String,
}

/// The key of this computer in the manifest (`darwin-aarch64`, `windows-x86_64`, `linux-x86_64`…),
/// named like Tauri's updater names them so one manifest serves both apps.
pub fn platform_key() -> String {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    format!("{os}-{}", std::env::consts::ARCH)
}

pub fn parse_manifest(text: &str) -> Result<Manifest, UpdateError> {
    serde_json::from_str(text).map_err(|err| UpdateError::Manifest(err.to_string()))
}

fn parse_version(text: &str) -> Result<semver::Version, UpdateError> {
    semver::Version::parse(text.trim_start_matches('v'))
        .map_err(|_| UpdateError::Version(text.to_string()))
}

/// What the manifest offers to `platform` running `current_version`: nothing when the manifest is
/// not newer, an error when it is newer but cannot be trusted or has nothing for this computer.
pub fn available_update(
    manifest: &Manifest,
    current_version: &str,
    platform: &str,
) -> Result<Option<AvailableUpdate>, UpdateError> {
    let current = parse_version(current_version)?;
    let offered = parse_version(&manifest.version)?;
    if offered <= current {
        return Ok(None);
    }
    let entry = manifest
        .platforms
        .get(platform)
        .ok_or_else(|| UpdateError::NoPlatform(platform.to_string()))?;
    if !entry.url.starts_with(DOWNLOAD_PREFIX) {
        return Err(UpdateError::ForeignUrl(entry.url.clone()));
    }
    Ok(Some(AvailableUpdate {
        version: offered.to_string(),
        current_version: current.to_string(),
        notes: manifest.notes.clone().filter(|notes| !notes.trim().is_empty()),
        url: entry.url.clone(),
        signature: entry.signature.clone(),
    }))
}

fn decode_text(encoded: &str) -> Result<String, UpdateError> {
    let bytes = STANDARD.decode(encoded.trim()).map_err(|_| UpdateError::Encoding)?;
    String::from_utf8(bytes).map_err(|_| UpdateError::Encoding)
}

/// The version a signature was made for: the `version:` field of its trusted comment, which
/// `tauri signer sign --app-version` writes and the signature itself covers.
fn signed_version(signature: &Signature) -> Option<&str> {
    signature
        .trusted_comment()
        .split('\t')
        .find_map(|field| field.strip_prefix("version:"))
}

/// Checks `archive` against `signature` (the manifest's field) with the minisign public key
/// `public_key` (base64 of a key file), and that the signature was made for `version`.
pub fn verify_archive_with(
    public_key: &str,
    archive: &[u8],
    signature: &str,
    version: &str,
) -> Result<(), UpdateError> {
    let key = PublicKey::decode(&decode_text(public_key)?).map_err(|_| UpdateError::Encoding)?;
    let signature =
        Signature::decode(&decode_text(signature)?).map_err(|_| UpdateError::Encoding)?;
    // Legacy (not pre-hashed) signatures are refused: Tauri's signer never makes them.
    key.verify(archive, &signature, false).map_err(|_| UpdateError::BadSignature)?;
    let expected = parse_version(version)?;
    let signed = signed_version(&signature);
    let same = signed
        .and_then(|signed| semver::Version::parse(signed).ok())
        .is_some_and(|signed| signed == expected);
    if !same {
        return Err(UpdateError::OtherVersion {
            expected: expected.to_string(),
            signed: signed.map(str::to_string),
        });
    }
    Ok(())
}

/// Checks a downloaded archive with LocalVault's own key before anything is installed from it.
pub fn verify_archive(archive: &[u8], signature: &str, version: &str) -> Result<(), UpdateError> {
    verify_archive_with(PUBLIC_KEY, archive, signature, version)
}

/// Reads the manifest at `url`, past GitHub's cache: `releases/latest/download` is served from a
/// CDN that keeps the previous manifest for minutes after a release.
pub async fn fetch_manifest(url: &str) -> Result<Manifest, UpdateError> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or(0);
    let separator = if url.contains('?') { '&' } else { '?' };
    let client = client(REQUEST_TIMEOUT)?;
    let response = client
        .get(format!("{url}{separator}ts={stamp}"))
        .header("Cache-Control", "no-cache")
        .header("Pragma", "no-cache")
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|err| UpdateError::Network(err.to_string()))?;
    let bytes = bounded(response, 1024 * 1024).await?;
    parse_manifest(std::str::from_utf8(&bytes).map_err(|_| UpdateError::Encoding)?)
}

/// Asks LocalVault's releases whether a version newer than `current_version` exists for this
/// computer. Must run on a tokio runtime, never on the window's thread.
pub async fn check_for_update(current_version: &str) -> Result<Option<AvailableUpdate>, UpdateError> {
    let manifest = fetch_manifest(MANIFEST_URL).await?;
    let (target, ext) = package();
    gpui_offer(&manifest, current_version, &platform_key(), target, ext)
}

fn client(timeout: Duration) -> Result<reqwest::Client, UpdateError> {
    reqwest::Client::builder()
        .timeout(timeout)
        .user_agent(concat!("LocalVault-GPUI/", env!("CARGO_PKG_VERSION")))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            let url = attempt.url();
            if attempt.previous().len() < 5
                && url.scheme() == "https"
                && url.port().is_none()
                && matches!(url.host_str(), Some("github.com" | "release-assets.githubusercontent.com" | "objects.githubusercontent.com"))
            {
                attempt.follow()
            } else {
                attempt.error("redirection refusée")
            }
        }))
        .build()
        .map_err(|_| UpdateError::Network("connexion impossible".into()))
}

async fn bounded(mut response: reqwest::Response, limit: usize) -> Result<Vec<u8>, UpdateError> {
    let too_large = || UpdateError::Network("fichier trop volumineux".into());
    if response.content_length().is_some_and(|size| size > limit as u64) {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| UpdateError::Network("téléchargement interrompu".into()))? {
        if chunk.len() > limit - bytes.len() {
            return Err(too_large());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

// The two generations share latest.json, never an installer. A signed filename also
// prevents replaying a genuine Tauri archive as a GPUI installer of the same version.
fn package() -> (&'static str, &'static str) {
    if cfg!(target_os = "macos") {
        ("darwin-universal", "dmg")
    } else if cfg!(windows) {
        let msi = std::env::current_exe().is_ok_and(|exe| exe.with_file_name("installed-by-msi").is_file());
        ("windows-x86_64", if msi { "msi" } else { "exe" })
    } else if std::env::var_os("APPIMAGE").is_some() {
        ("linux-x86_64", "AppImage")
    } else {
        ("linux-x86_64", "deb")
    }
}

fn filename(version: &str, target: &str, ext: &str) -> String {
    format!("LocalVault-GPUI-{version}-{target}.{ext}")
}

fn gpui_offer(manifest: &Manifest, current: &str, platform: &str, target: &str, ext: &str) -> Result<Option<AvailableUpdate>, UpdateError> {
    let key = format!("gpui-{platform}-{ext}");
    if !manifest.platforms.contains_key(&key) {
        return Ok(None);
    }
    let Some(offer) = available_update(manifest, current, &key)? else { return Ok(None) };
    let version = parse_version(&offer.version)?;
    let name = filename(&offer.version, target, ext);
    if !version.pre.is_empty() || !version.build.is_empty()
        || offer.url != format!("{DOWNLOAD_PREFIX}v{version}/{name}")
    {
        return Err(UpdateError::ForeignUrl(offer.url));
    }
    check_filename(&offer.signature, &name)?;
    Ok(Some(offer))
}

fn check_filename(encoded: &str, name: &str) -> Result<(), UpdateError> {
    let signature = Signature::decode(&decode_text(encoded)?).map_err(|_| UpdateError::Encoding)?;
    if signature.trusted_comment().split('\t').find_map(|part| part.strip_prefix("file:")) != Some(name) {
        return Err(UpdateError::BadSignature);
    }
    Ok(())
}

pub(crate) fn check() -> Result<Option<AvailableUpdate>, String> {
    crate::vault::runtime()?.block_on(check_for_update(env!("CARGO_PKG_VERSION"))).map_err(|err| err.to_string())
}

static CHECKED: std::sync::OnceLock<Option<AvailableUpdate>> = std::sync::OnceLock::new();

pub(crate) fn cached() -> Option<AvailableUpdate> {
    CHECKED.get().cloned().flatten()
}

pub(crate) fn check_once() -> Option<AvailableUpdate> {
    CHECKED.get_or_init(|| check().ok().flatten()).clone()
}

pub(crate) fn download(offer: AvailableUpdate) -> Result<Installer, String> {
    let (target, ext) = package();
    let name = filename(&offer.version, target, ext);
    let bytes = crate::vault::runtime()?.block_on(async {
        if offer.url != format!("{DOWNLOAD_PREFIX}v{}/{name}", offer.version)
            || parse_version(&offer.version)? <= parse_version(env!("CARGO_PKG_VERSION"))?
        {
            return Err(UpdateError::BadSignature);
        }
        let response = client(Duration::from_secs(300))?.get(&offer.url).send().await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|_| UpdateError::Network("téléchargement impossible".into()))?;
        let bytes = bounded(response, 512 * 1024 * 1024).await?;
        verify_archive(&bytes, &offer.signature, &offer.version)?;
        check_filename(&offer.signature, &name)?;
        Ok(bytes)
    }).map_err(|err| match err {
        UpdateError::Network(_) => "Impossible de télécharger la mise à jour.".to_string(),
        _ => err.to_string(),
    })?;
    stage(&bytes, &name, ext).map_err(|_| "Impossible d’enregistrer la mise à jour.".to_string())
}

pub(crate) struct Installer {
    directory: tempfile::TempDir,
    path: std::path::PathBuf,
}

fn stage(bytes: &[u8], name: &str, ext: &str) -> std::io::Result<Installer> {
    use std::io::Write as _;
    let directory = tempfile::Builder::new().prefix("LocalVault-").tempdir()?;
    let path = directory.path().join(name);
    let mut file = std::fs::File::create_new(&path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    #[cfg(unix)]
    if ext == "AppImage" {
        use std::os::unix::fs::PermissionsExt as _;
        file.set_permissions(std::fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    let _ = ext;
    Ok(Installer { directory, path })
}

impl Installer {
    // Only the live settings page can hand off a verified download. Closing the page
    // or locking the vault before completion drops the temporary directory.
    pub(crate) fn open(self) -> Result<(), String> {
        use std::process::Command;
        let result = if cfg!(windows) && self.path.extension().is_some_and(|ext| ext == "msi") {
            Command::new("msiexec.exe").arg("/i").arg(&self.path).spawn()
        } else if cfg!(windows) {
            Command::new(&self.path).spawn()
        } else if cfg!(target_os = "macos") {
            Command::new("/usr/bin/open").arg(&self.path).spawn()
        } else {
            let item = if self.path.extension().is_some_and(|ext| ext == "AppImage") {
                self.directory.path()
            } else {
                &self.path
            };
            Command::new("xdg-open").arg(item).spawn()
        };
        let mut child = result.map_err(|_| "Impossible d’ouvrir la mise à jour.".to_string())?;
        let _ = self.directory.keep();
        std::thread::spawn(move || { let _ = child.wait(); });
        Ok(())
    }
}


#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use super::*;

    /// A key made for these tests alone (`cargo tauri signer generate`); its private half was
    /// thrown away once the two signatures below were made.
    const TEST_KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDhEMTA2Q0U1ODdBOTE4QUYKUldTdkdLbUg1V3dRalQ5ZUJBdVBpQzNqOEczUVp3TUl5WWRmUjZrUXZORDdTRzJoUld1aEgxY3AK";
    const PAYLOAD: &[u8] = b"LocalVault update fixture\n";
    /// `cargo tauri signer sign --app-version 9.9.9` of [`PAYLOAD`].
    const SIGNED_FOR_9_9_9: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVTdkdLbUg1V3dRalhVL2ZxQi9MZ2ZZYm10S1pCSmVVRjRNZFlxWWxvZURWZHRCMEJueXhiYytmN0YvNEYvczZWaFliU0Y1WG11ZE9tT1gvME9JVWhaYnljaWNHamlkUEFZPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk3MjgzOTIzCWZpbGU6cGF5bG9hZC5iaW4JdmVyc2lvbjo5LjkuOQpFanNaZXc1dTBqYWY1L2I5OEVSQnZmU3BxWlowSzB4bk4rUGVVdjgyaXJhNkpJUWlSQVltL1h3WGtHNElLbHpPeGZMa0NLMDdUMTVTU0pib1JWNm1EZz09Cg==";
    /// `cargo tauri signer sign` of the same bytes, without a version.
    const SIGNED_WITHOUT_VERSION: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVTdkdLbUg1V3dRamVvYXRqdXJCczlVZTVnSVljOHNOOXFBZjFqTkprZjJUTGJzUk4vLzloaUN1VVZ5bG5VVnJmS3dwaUEyOERHWXpJVWR2cnliM1dFZjhGQ3oxQ3oxQ3dnPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk3MjgzOTIzCWZpbGU6cGF5bG9hZC1ub3ZlcnNpb24uYmluCnJPM3VEL0huZjE3WUljeU1hQkpxaHlKa21jTGNKQm9KR25abUJ3djlLaEdNc3NpdVFzc1JBVXhtUGdaZWlLdEpDdWZRcmY2UkJ1aGlsRVJ6bDhiWURBPT0K";

    fn manifest(version: &str, url: &str) -> Manifest {
        let text = format!(
            r#"{{
              "version": "{version}",
              "notes": "Corrections de synchronisation.",
              "pub_date": "2026-12-14T13:37:37Z",
              "platforms": {{
                "darwin-aarch64": {{ "signature": "{SIGNED_FOR_9_9_9}", "url": "{url}" }},
                "darwin-x86_64": {{ "signature": "{SIGNED_FOR_9_9_9}", "url": "{url}" }}
              }}
            }}"#
        );
        parse_manifest(&text).expect("a manifest like the release script writes")
    }

    const ARCHIVE_URL: &str =
        "https://github.com/Soflutionltd/localvault/releases/download/v9.9.9/LocalVault.app.tar.gz";

    #[test]
    fn the_key_is_the_one_the_shipped_app_trusts() {
        let config = include_str!("../../desktop/src-tauri/tauri.conf.json");
        let config: serde_json::Value = serde_json::from_str(config).expect("tauri.conf.json");
        let updater = &config["plugins"]["updater"];
        assert_eq!(updater["pubkey"], PUBLIC_KEY);
        assert_eq!(updater["endpoints"][0], MANIFEST_URL);
        let key = decode_text(PUBLIC_KEY).expect("base64 of a key file");
        assert!(PublicKey::decode(&key).is_ok());
    }

    #[test]
    fn a_newer_manifest_offers_the_archive_of_this_platform() {
        let offer = available_update(&manifest("9.9.9", ARCHIVE_URL), "0.1.15", "darwin-aarch64")
            .expect("a usable manifest")
            .expect("a newer version");
        assert_eq!(offer.version, "9.9.9");
        assert_eq!(offer.current_version, "0.1.15");
        assert_eq!(offer.url, ARCHIVE_URL);
        assert_eq!(offer.signature, SIGNED_FOR_9_9_9);
        assert_eq!(offer.notes.as_deref(), Some("Corrections de synchronisation."));
    }

    #[test]
    fn the_same_or_an_older_manifest_offers_nothing() {
        let same = manifest("0.1.15", ARCHIVE_URL);
        assert_eq!(available_update(&same, "0.1.15", "darwin-aarch64"), Ok(None));
        assert_eq!(available_update(&same, "0.2.0", "darwin-aarch64"), Ok(None));
        // Compared as versions, not as text: 0.1.9 is older than 0.1.15.
        assert_eq!(available_update(&manifest("0.1.9", ARCHIVE_URL), "0.1.15", "darwin-aarch64"), Ok(None));
        // Nothing for this platform is only a problem once there is something to install.
        assert_eq!(available_update(&same, "0.1.15", "linux-x86_64"), Ok(None));
    }

    #[test]
    fn a_newer_manifest_without_this_platform_or_from_elsewhere_is_refused() {
        assert_eq!(
            available_update(&manifest("9.9.9", ARCHIVE_URL), "0.1.15", "linux-x86_64"),
            Err(UpdateError::NoPlatform("linux-x86_64".into()))
        );
        for foreign in [
            "https://exemple.fr/LocalVault.app.tar.gz",
            "http://github.com/Soflutionltd/localvault/releases/download/v9.9.9/LocalVault.app.tar.gz",
            "https://github.com/Soflutionltd/autre/releases/download/v9.9.9/LocalVault.app.tar.gz",
        ] {
            assert_eq!(
                available_update(&manifest("9.9.9", foreign), "0.1.15", "darwin-aarch64"),
                Err(UpdateError::ForeignUrl(foreign.into()))
            );
        }
        assert_eq!(
            available_update(&manifest("neuf", ARCHIVE_URL), "0.1.15", "darwin-aarch64"),
            Err(UpdateError::Version("neuf".into()))
        );
    }

    #[test]
    fn a_manifest_that_is_not_the_expected_json_is_refused() {
        assert!(matches!(parse_manifest("<html>Not Found</html>"), Err(UpdateError::Manifest(_))));
        assert!(matches!(parse_manifest(r#"{"version":"1.0.0"}"#), Err(UpdateError::Manifest(_))));
    }

    #[test]
    fn legacy_packages_mismatched_names_and_foreign_paths_are_not_updates() {
        let mut feed = manifest("9.9.9", ARCHIVE_URL);
        let offer = |feed: &Manifest| gpui_offer(feed, "0.1.16", "darwin-aarch64", "darwin-universal", "dmg");
        assert_eq!(offer(&feed), Ok(None));
        let key = "gpui-darwin-aarch64-dmg";
        feed.platforms.insert(key.into(), feed.platforms["darwin-aarch64"].clone());
        assert!(matches!(offer(&feed), Err(UpdateError::ForeignUrl(_))));
        feed.platforms.get_mut(key).unwrap().url = format!("{DOWNLOAD_PREFIX}v9.9.9/LocalVault-GPUI-9.9.9-darwin-universal.dmg");
        assert_eq!(offer(&feed), Err(UpdateError::BadSignature));
        assert_eq!(check_filename(SIGNED_FOR_9_9_9, "payload.bin"), Ok(()));
        assert_eq!(check_filename(SIGNED_FOR_9_9_9, "payload.exe"), Err(UpdateError::BadSignature));
    }

    #[test]
    fn abandoning_a_download_removes_the_installer() {
        let installer = stage(PAYLOAD, "payload.bin", "bin").unwrap();
        let path = installer.path.clone();
        assert_eq!(std::fs::read(&path).unwrap(), PAYLOAD);
        drop(installer);
        assert!(!path.exists());
    }

    #[test]
    fn the_signed_archive_is_accepted_for_its_version_only() {
        assert_eq!(verify_archive_with(TEST_KEY, PAYLOAD, SIGNED_FOR_9_9_9, "9.9.9"), Ok(()));
        assert_eq!(
            verify_archive_with(TEST_KEY, PAYLOAD, SIGNED_FOR_9_9_9, "10.0.0"),
            Err(UpdateError::OtherVersion { expected: "10.0.0".into(), signed: Some("9.9.9".into()) })
        );
        assert_eq!(
            verify_archive_with(TEST_KEY, PAYLOAD, SIGNED_WITHOUT_VERSION, "9.9.9"),
            Err(UpdateError::OtherVersion { expected: "9.9.9".into(), signed: None })
        );
    }

    #[test]
    fn changed_bytes_another_key_or_garbage_are_refused() {
        let mut changed = PAYLOAD.to_vec();
        changed[0] ^= 1;
        assert_eq!(
            verify_archive_with(TEST_KEY, &changed, SIGNED_FOR_9_9_9, "9.9.9"),
            Err(UpdateError::BadSignature)
        );
        // LocalVault's own key did not sign the fixture.
        assert_eq!(verify_archive(PAYLOAD, SIGNED_FOR_9_9_9, "9.9.9"), Err(UpdateError::BadSignature));
        assert_eq!(
            verify_archive_with(TEST_KEY, PAYLOAD, "pas une signature", "9.9.9"),
            Err(UpdateError::Encoding)
        );
        assert_eq!(
            verify_archive_with("pas une clé", PAYLOAD, SIGNED_FOR_9_9_9, "9.9.9"),
            Err(UpdateError::Encoding)
        );
    }

    #[test]
    fn the_platform_key_is_named_like_tauri_names_it() {
        let key = platform_key();
        let (os, arch) = key.split_once('-').expect("os-arch");
        assert!(["darwin", "windows", "linux"].contains(&os), "{key}");
        assert_eq!(arch, std::env::consts::ARCH);
    }

    /// Serves one HTTP answer on this computer and hands back the request it received.
    fn serve_once(status: &'static str, body: String) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
        let address = listener.local_addr().expect("its address");
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("one request");
            let mut request = Vec::new();
            let mut chunk = [0u8; 1024];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                let read = stream.read(&mut chunk).expect("the request");
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&chunk[..read]);
            }
            let answer = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(answer.as_bytes()).expect("the answer");
            String::from_utf8_lossy(&request).into_owned()
        });
        (format!("http://{address}/latest.json"), server)
    }

    fn block_on<T>(future: impl Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime")
            .block_on(future)
    }

    #[test]
    fn the_manifest_is_fetched_past_the_cache() {
        let body = format!(
            r#"{{"version":"9.9.9","platforms":{{"linux-x86_64":{{"signature":"{SIGNED_FOR_9_9_9}","url":"{ARCHIVE_URL}"}}}}}}"#
        );
        let (url, server) = serve_once("200 OK", body);
        let fetched = block_on(fetch_manifest(&url)).expect("the manifest");
        assert_eq!(fetched.version, "9.9.9");
        assert_eq!(fetched.notes, None);
        assert_eq!(fetched.platforms["linux-x86_64"].url, ARCHIVE_URL);
        let request = server.join().expect("the server").to_ascii_lowercase();
        assert!(request.starts_with("get /latest.json?ts="), "{request}");
        assert!(request.contains("cache-control: no-cache"), "{request}");
        assert!(request.contains("pragma: no-cache"), "{request}");
    }

    #[test]
    fn a_missing_manifest_is_a_network_error() {
        let (url, server) = serve_once("404 Not Found", "Not Found".into());
        assert!(matches!(block_on(fetch_manifest(&url)), Err(UpdateError::Network(_))));
        server.join().expect("the server");
    }
}
