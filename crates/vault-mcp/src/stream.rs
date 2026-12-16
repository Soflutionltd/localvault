//! Single-use attachment delivery to a local build process on macOS.
//! Connect before requesting access so that a replaced path cannot redirect the reply.
use base64::Engine as _;
use nix::unistd::{geteuid, getpeereid};
use serde_json::{Value, json};
use std::io::{Read as _, Write as _};
use std::os::unix::fs::{FileTypeExt as _, MetadataExt as _};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;
use zeroize::Zeroizing;

const MAX_BYTES: usize = 5 * 1024 * 1024;
const HELLO: &[u8] = b"LocalVault attachment v1\n";

pub fn schema() -> Value {
    json!({
        "name":"stream_attachment",
        "description":"Deliver one attachment directly to a waiting same-user macOS receiver in memory. Requires attachment access. Returns only a receipt. The receiver must listen on a private Unix socket named attachment.sock and send the LocalVault attachment v1 greeting followed by LF.",
        "annotations":{"readOnlyHint":true,"openWorldHint":false},
        "inputSchema":{"type":"object","properties":{
            "item_id":{"type":"string","format":"uuid"},
            "attachment_id":{"type":"string","format":"uuid"},
            "socket":{"type":"string","description":"Absolute canonical path under a private directory (0700)."}
        },"required":["item_id","attachment_id","socket"],"additionalProperties":false}
    })
}

pub fn prepare(args: &Value) -> Result<(Value, UnixStream), &'static str> {
    let item = args["item_id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("Missing item ID")?;
    let attachment = args["attachment_id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("Missing attachment ID")?;
    let path = Path::new(args["socket"].as_str().ok_or("Missing socket")?);
    let parent = path.parent().ok_or("Invalid socket")?;
    let dir = parent
        .symlink_metadata()
        .map_err(|_| "Missing private directory")?;
    let socket = path.symlink_metadata().map_err(|_| "Missing receiver")?;
    let uid = geteuid();
    if path.file_name() != Some("attachment.sock".as_ref())
        || path.canonicalize().as_deref().ok() != Some(path)
        || !dir.is_dir()
        || dir.uid() != uid.as_raw()
        || dir.mode() & 0o777 != 0o700
        || !socket.file_type().is_socket()
        || socket.uid() != uid.as_raw()
    {
        return Err("Expected a private local attachment socket");
    }
    let mut channel = UnixStream::connect(path).map_err(|_| "Receiver unavailable")?;
    if getpeereid(&channel).map_err(|_| "Unknown peer")?.0 != uid {
        return Err("Receiver is not the current user");
    }
    let timeout = Some(Duration::from_secs(3));
    channel
        .set_read_timeout(timeout)
        .map_err(|_| "Receiver timeout setup failed")?;
    channel
        .set_write_timeout(timeout)
        .map_err(|_| "Receiver timeout setup failed")?;
    let mut greeting = [0; HELLO.len()];
    channel
        .read_exact(&mut greeting)
        .map_err(|_| "Missing receiver greeting")?;
    if greeting != HELLO {
        return Err("Unexpected receiver greeting");
    }
    Ok((
        json!({"cmd":"mcp_get_attachment","client":"mcp","id":1,
        "item_id":item,"attachment_id":attachment}),
        channel,
    ))
}

pub fn deliver(mut channel: UnixStream, mut reply: Value) -> Result<Value, &'static str> {
    let Value::String(encoded) = reply["data_b64"].take() else {
        return Err("Missing attachment");
    };
    let encoded = Zeroizing::new(encoded);
    let size = reply["size"]
        .as_u64()
        .filter(|n| *n <= MAX_BYTES as u64)
        .ok_or("Invalid attachment size")?;
    if encoded.len() != (size as usize).div_ceil(3) * 4 {
        return Err("Invalid encoded length");
    }
    let bytes = Zeroizing::new(
        base64::engine::general_purpose::STANDARD
            .decode(encoded.as_bytes())
            .map_err(|_| "Invalid attachment")?,
    );
    if bytes.len() as u64 != size {
        return Err("Invalid attachment length");
    }
    channel
        .write_all(&bytes)
        .map_err(|_| "Receiver disconnected")?;
    Ok(json!({"delivered":true,"size":size}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;
    use std::os::unix::net::UnixListener;

    #[test]
    fn only_a_private_receiver_gets_bytes() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().canonicalize().unwrap();
        let path = root.join("attachment.sock");
        let args = json!({"item_id":"item","attachment_id":"attachment","socket":path});
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        let listener = UnixListener::bind(&path).unwrap();
        let receiver = std::thread::spawn(move || {
            let (mut client, _) = listener.accept().unwrap();
            client.write_all(HELLO).unwrap();
            let mut payload = Vec::new();
            client.read_to_end(&mut payload).unwrap();
            payload
        });
        let (request, stream) = prepare(&args).unwrap();
        assert_eq!(request["cmd"], "mcp_get_attachment");
        assert!(request.get("socket").is_none());
        let receipt = deliver(stream, json!({"size":3,"data_b64":"YWJj"})).unwrap();
        assert_eq!(receipt, json!({"delivered":true,"size":3}));
        assert_eq!(receiver.join().unwrap(), b"abc");
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(prepare(&args).is_err());
    }

    #[test]
    fn does_not_send_malformed_payloads() {
        let (stream, mut reader) = UnixStream::pair().unwrap();
        assert!(deliver(stream, json!({"size":2,"data_b64":"YWJj"})).is_err());
        assert_eq!(reader.read(&mut [0]).unwrap(), 0);
    }
}
