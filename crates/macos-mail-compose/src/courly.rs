//! Courly v1. Only a signed Courly process receives the draft. No contents,
//! account identifiers or attachment paths go through command-line arguments.
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

use core_foundation::{base::TCFType, data::CFData};
use security_framework::os::macos::code_signing::{Flags, GuestAttributes, SecCode, SecRequirement};
use std::os::fd::AsRawFd;

// Identify the process at the other end of this exact connection. A PID or
// the socket filename alone would not prove who owns it.
fn trusted_peer(stream: &impl AsRawFd) -> bool {
    let (mut uid, mut gid) = (0, 0);
    // SAFETY: both output pointers are writable and the socket is borrowed.
    if unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) != 0 || uid != libc::geteuid() } {
        return false;
    }
    let mut token = [0u8; 32];
    let mut len = token.len() as libc::socklen_t;
    // SAFETY: the descriptor stays live and len bounds the writable buffer.
    let status = unsafe {
        libc::getsockopt(stream.as_raw_fd(), libc::SOL_LOCAL, libc::LOCAL_PEERTOKEN,
            token.as_mut_ptr().cast(), &mut len)
    };
    if status != 0 || len as usize != token.len() {
        return false;
    }
    let bytes = CFData::from_buffer(&token);
    let mut attrs = GuestAttributes::new();
    attrs.set_audit_token(bytes.as_concrete_TypeRef());
    let Ok(code) = SecCode::copy_guest_with_attribues(None, &attrs, Flags::NONE) else {
        return false;
    };
    let Ok(requirement) = r#"anchor apple generic and identifier "com.soflution.mail" and certificate leaf[subject.OU] = "TB8CC687M3" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists"#.parse::<SecRequirement>() else {
        return false;
    };
    code.check_validity(Flags::NONE, &requirement).is_ok()
}

fn send(mut stream: UnixStream, payload: &[u8]) -> io::Result<()> {
    if payload.is_empty() || payload.len() > 196608 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.write_all(&(payload.len() as u32).to_be_bytes())?;
    stream.write_all(payload)?;
    let mut ack = [0; 4];
    stream.read_exact(&mut ack)?;
    if &ack != b"OPEN" { return Err(io::ErrorKind::InvalidData.into()); }
    Ok(())
}

fn connect(app: &Path, socket: &Path) -> io::Result<UnixStream> {
    let status = std::process::Command::new("/usr/bin/open").arg("-a").arg(app).status()?;
    if !status.success() { return Err(io::ErrorKind::NotConnected.into()); }
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        match UnixStream::connect(socket) {
            Ok(stream) if trusted_peer(&stream) => return Ok(stream),
            Ok(_) => return Err(io::ErrorKind::PermissionDenied.into()),
            Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused)
                && Instant::now() < deadline => std::thread::sleep(Duration::from_millis(150)),
            Err(e) => return Err(e),
        }
    }
}

/// None means Courly isn't installed. Never also open the default composer
/// after a failed acknowledgement: a window might already be open.
pub fn compose(to: &str, subject: &str, body: &str, file: Option<(&str, &str)>) -> Option<io::Result<()>> {
    let home = std::env::home_dir()?;
    let app = [Path::new("/Applications/Courly.app").to_owned(), home.join("Applications/Courly.app")]
        .into_iter().find(|app| app.is_dir())?;
    let socket = home.join("Library/Application Support/com.soflution.mail/lv-draft-v1.sock");
    let attachment = file.map(|(name, contents)| serde_json::json!({"name":name, "contents":contents}));
    let payload = serde_json::json!({"to":to, "subject":subject, "body":body, "attachment":attachment}).to_string();
    Some(connect(&app, &socket).and_then(|stream| send(stream, payload.as_bytes())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_confirmed_window_counts_as_success() {
        for ack in [b"OPEN".as_slice(), b"FAIL", b""] {
            let (client, mut server) = UnixStream::pair().unwrap();
            assert!(!trusted_peer(&client));
            let receiver = std::thread::spawn(move || {
                let mut bytes = [0; 8];
                server.read_exact(&mut bytes).unwrap();
                assert_eq!(&bytes, b"\x00\x00\x00\x04test");
                server.write_all(ack).unwrap();
            });
            assert_eq!(send(client, b"test").is_ok(), ack == b"OPEN");
            receiver.join().unwrap();
        }
    }
}
