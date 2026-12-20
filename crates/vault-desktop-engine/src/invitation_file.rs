//! Invitation files (`.localvault`): opening one in LocalVault, and preparing the email that
//! carries one.
//!
//! An opened file is kept here until the UI takes it, so a file opened while LocalVault is
//! locked, or before any account exists, is handled once the person is signed in.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::Value;

use crate::host::Host;

pub const INVITATION_EXTENSION: &str = "localvault";
const INVITATION_EVENT: &str = "invitation-file";
/// An invitation file is a few kilobytes; anything much larger is not one.
const MAX_INVITATION_BYTES: u64 = 64 * 1024;

static PENDING: Mutex<Option<String>> = Mutex::new(None);

fn is_invitation_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case(INVITATION_EXTENSION))
}

fn read_invitation(path: &Path) -> Option<String> {
    let size = std::fs::metadata(path).ok()?.len();
    if size > MAX_INVITATION_BYTES {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// Do not replace an invitation while its confirmation is still on screen.
pub(crate) fn stage_local(path: &Path, replace_later: bool) -> Result<(), String> {
    use std::io::Read;
    let invalid = "Fichier d’invitation illisible.";
    if !path.is_absolute() || !is_invitation_path(path) || !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return Err(invalid.into());
    }
    let file = std::fs::File::open(path).map_err(|_| invalid)?;
    let mut text = String::new();
    file.take(MAX_INVITATION_BYTES + 1).read_to_string(&mut text).map_err(|_| invalid)?;
    if text.len() as u64 > MAX_INVITATION_BYTES {
        return Err(invalid.into());
    }
    vault_sync::parse_invitation(&text).map_err(|err| err.to_string())?;
    let mut pending = PENDING.lock().unwrap_or_else(|err| err.into_inner());
    if !replace_later && pending.as_ref().is_some_and(|previous| previous != &text) {
        return Err("Une autre invitation est en attente.".into());
    }
    *pending = Some(text);
    Ok(())
}

/// Keeps the last invitation file among `paths` and tells the UI.
pub fn receive_paths(host: &dyn Host, paths: impl IntoIterator<Item = PathBuf>) {
    let Some(text) = paths
        .into_iter()
        .filter(|path| is_invitation_path(path))
        .filter_map(|path| read_invitation(&path))
        .last()
    else {
        return;
    };
    *PENDING.lock().unwrap_or_else(|err| err.into_inner()) = Some(text);
    host.show_main_window();
    host.emit(INVITATION_EVENT, Value::Null);
}

/// Files opened on Windows and Linux arrive as arguments of the process.
pub fn receive_args(host: &dyn Host, args: &[String]) {
    receive_paths(host, args.iter().skip(1).map(PathBuf::from));
}

/// The invitation file waiting to be handled, without taking it.
pub fn pending() -> Option<String> {
    PENDING.lock().unwrap_or_else(|err| err.into_inner()).clone()
}

/// Takes the invitation file waiting to be handled.
pub fn take() -> Option<String> {
    PENDING.lock().unwrap_or_else(|err| err.into_inner()).take()
}

/// Forgets the waiting invitation file.
pub fn dismiss() {
    let _ = take();
}

pub(crate) fn file_name_for(vault_name: &str) -> String {
    let clean: String = vault_name
        .chars()
        .map(|ch| {
            if ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            {
                ' '
            } else {
                ch
            }
        })
        .collect();
    let clean = clean.trim().trim_matches('.');
    let clean = if clean.is_empty() { "LocalVault" } else { clean };
    format!("Invitation {clean}.{INVITATION_EXTENSION}")
}

/// Keep the file association when the user edits the proposed name. Never
/// overwrite an earlier invitation or follow an existing destination symlink.
pub(crate) fn save_copy(mut path: PathBuf, contents: &str) -> std::io::Result<String> {
    use std::io::Write;
    if !is_invitation_path(&path) {
        path.add_extension(INVITATION_EXTENSION);
    }
    let name = path.file_name().and_then(|name| name.to_str())
        .filter(|name| !name.chars().any(char::is_control))
        .ok_or(std::io::ErrorKind::InvalidInput)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&path)?;
    if let Err(error) = file.write_all(contents.as_bytes()).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = std::fs::remove_file(&path);
        return Err(error);
    }
    Ok(name.to_owned())
}

/// Writes the invitation file where the mail app can attach it, in a folder of its own.
pub fn write_outgoing(vault_name: &str, token_hint: &str, contents: &str) -> Result<PathBuf, String> {
    let short: String = token_hint
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(12)
        .collect();
    let root = std::env::temp_dir().join("LocalVault invitations");
    forget_old_invitation_files(&root);
    let dir = root.join(short);
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    // Only this user may read an invitation: it lets its holder ask to join the vault.
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder
        .create(&dir)
        .map_err(|err| format!("Dossier d'invitation impossible à créer : {err}"))?;
    let path = dir.join(file_name_for(vault_name));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options
        .open(&path)
        .map_err(|err| format!("Fichier d'invitation impossible à écrire : {err}"))?;
    std::io::Write::write_all(&mut file, contents.as_bytes())
        .map_err(|err| format!("Fichier d'invitation impossible à écrire : {err}"))?;
    Ok(path)
}

/// Removes the invitation files written more than a week ago: they have expired.
fn forget_old_invitation_files(root: &Path) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    let week = std::time::Duration::from_secs(vault_sync::INVITATION_TTL_SECS);
    for entry in entries.flatten() {
        let old = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age > week);
        if old {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Opens a new message in the default mail app with the invitation attached. Nothing is sent:
/// the person checks it and sends it from their own address.
pub fn compose_email(
    host: &dyn Host,
    to: &str,
    subject: &str,
    body: &str,
    attachment: &Path,
) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let (tx, rx) = std::sync::mpsc::channel();
        let (to, subject, body, attachment) = (
            to.to_string(),
            subject.to_string(),
            body.to_string(),
            attachment.to_path_buf(),
        );
        host.run_on_main_thread(Box::new(move || {
            let outcome = macos_mail_compose::compose(&[&to], &subject, &body, &[&attachment]);
            let _ = tx.send(outcome);
        }))?;
        match rx.recv().map_err(|err| err.to_string())? {
            Ok(()) => Ok(()),
            Err(macos_mail_compose::ComposeError::NoMailApp) => Err(
                "Aucune application de messagerie n'est configurée sur ce Mac".into(),
            ),
            Err(_) => Err("La messagerie n'a pas pu ouvrir le message".into()),
        }
    }
    #[cfg(target_os = "linux")]
    {
        let _ = host;
        let mut child = std::process::Command::new("xdg-email")
            .arg("--subject")
            .arg(subject)
            .arg("--body")
            .arg(body)
            .arg("--attach")
            .arg(attachment)
            .arg(to)
            .spawn()
            .map_err(|_| "xdg-email est introuvable : installez xdg-utils".to_string())?;
        // The mail app stays open as long as the person writes: never wait for it.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        // Windows has no reliable way to attach a file to a new message in every mail app: the
        // message opens without it, and the file is shown in Explorer, ready to drag in.
        let _ = host;
        crate::open_url_in_os(&mailto_url(to, subject, body))?;
        crate::open_path_in_os(attachment, true)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = (host, to, subject, body, attachment);
        Err("Messagerie indisponible sur ce système".into())
    }
}

pub(crate) fn mailto_url(to: &str, subject: &str, body: &str) -> String {
    use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
    format!(
        "mailto:{}?subject={}&body={}",
        utf8_percent_encode(to, NON_ALPHANUMERIC),
        utf8_percent_encode(subject, NON_ALPHANUMERIC),
        utf8_percent_encode(&body.replace('\n', "\r\n"), NON_ALPHANUMERIC),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_never_escape_their_folder() {
        assert_eq!(file_name_for("Famille"), "Invitation Famille.localvault");
        let name = file_name_for("../a/b:c");
        assert!(!name.contains('/') && !name.contains(':'), "{name}");
        assert!(name.ends_with(".localvault"));
        assert_eq!(file_name_for("..."), "Invitation LocalVault.localvault");
    }

    #[test]
    fn manual_copy_preserves_contents_and_never_replaces_an_existing_file() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&dir).unwrap();
        let name = save_copy(dir.join("Invite"), "signed invitation").unwrap();
        assert_eq!(name, "Invite.localvault");
        let path = dir.join(name);
        assert_eq!(save_copy(path.clone(), "other").unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "signed invitation");
        #[cfg(unix)]
        {
            use std::os::unix::fs::{PermissionsExt, symlink};
            assert_eq!(path.metadata().unwrap().permissions().mode() & 0o077, 0);
            let link = dir.join("Link.localvault");
            symlink(&path, &link).unwrap();
            assert!(save_copy(link, "other").is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "signed invitation");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn mail_links_keep_every_character() {
        let url = mailto_url("bob@example.com", "Rejoindre « Famille »", "a & b\nc");
        assert!(url.starts_with("mailto:bob%40example%2Ecom?subject="), "{url}");
        assert_eq!(url.matches('&').count(), 1, "{url}");
        assert!(!url.contains(' '), "{url}");
    }

    #[test]
    fn only_localvault_files_are_taken() {
        assert!(is_invitation_path(Path::new("/x/Invitation.LocalVault")));
        assert!(!is_invitation_path(Path::new("/x/notes.txt")));
    }
}
