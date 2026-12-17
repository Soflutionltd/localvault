use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use vault_mcp::handle_rpc;
use vault_native_host::{
    IpcClient, load_or_create_host_key, mcp_key_path, mcp_pub_path, public_key_of, socket_path,
};

#[tokio::main]
async fn main() {
    let key = match load_or_create_host_key(&mcp_key_path()) {
        Ok(key) => key,
        Err(err) => {
            eprintln!("vault-mcp: unable to load MCP key: {err}");
            std::process::exit(1);
        }
    };
    let pub_hex: String = public_key_of(&key)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let _ = std::fs::write(mcp_pub_path(), pub_hex);

    let mut client: Option<IpcClient> = None;
    let stdin = BufReader::new(tokio::io::stdin());
    let mut lines = stdin.lines();
    let mut stdout = tokio::io::stdout();

    while let Ok(Some(line)) = lines.next_line().await {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let message: Value = match serde_json::from_str(trimmed) {
            Ok(value) => value,
            Err(_) => {
                let err = json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": { "code": -32700, "message": "Invalid JSON" }
                });
                if write_line(&mut stdout, &err).await.is_err() {
                    break;
                }
                continue;
            }
        };

        let response = handle_rpc(message, |request| {
            let slot = &mut client;
            let secret = &key;
            async move {
                let budget = request_budget(&request);
                let mut connection = slot.take();
                let exchange = async {
                    let mut reused = connection.is_some();
                    loop {
                        if connection.is_none() {
                            let path = socket_path();
                            #[cfg(target_os = "macos")]
                            if !path.exists() {
                                start_local_service().await?;
                            }
                            connection = Some(IpcClient::connect(&path, secret).await
                                .map_err(|error| format!("LocalVault connection failed ({error})"))?);
                        }
                        let active = connection.as_mut().ok_or("Missing LocalVault session")?;
                        match active.call(&request).await {
                            Ok(reply) => return Ok(reply),
                            Err(vault_native_host::IpcError::Io(_)) if reused && replay_safe(&request) => {
                                // A stale connection can be replaced once for reads only.
                                connection = None;
                                reused = false;
                            }
                            Err(error) => return Err(format!("LocalVault IPC error ({error}). Verify the outcome before retrying.")),
                        }
                    }
                };
                // A late frame must never become the next request's reply.
                let reply = bounded_exchange(budget, exchange).await?;
                *slot = connection;
                Ok(reply)
            }
        })
        .await;

        if let Some(reply) = response
            && write_line(&mut stdout, &reply).await.is_err()
        {
            break;
        }
    }
}

async fn write_line(stdout: &mut tokio::io::Stdout, value: &Value) -> std::io::Result<()> {
    let mut line = serde_json::to_string(value).unwrap_or_else(|_| "{}".into());
    line.push('\n');
    stdout.write_all(line.as_bytes()).await?;
    stdout.flush().await
}

fn replay_safe(request: &Value) -> bool {
    matches!(
        request["cmd"].as_str(),
        Some("vaults" | "list_items" | "search" | "mcp_get_attachment")
    )
}

fn request_budget(request: &Value) -> std::time::Duration {
    // The local attachment receiver closes its stream after ten seconds.
    std::time::Duration::from_secs(match request["cmd"].as_str() {
        Some("mcp_get_attachment") => 8,
        Some("vaults" | "list_items" | "search") => 15,
        _ => 100,
    })
}

async fn bounded_exchange(
    budget: std::time::Duration,
    operation: impl std::future::Future<Output = Result<Value, String>>,
) -> Result<Value, String> {
    tokio::time::timeout(budget, operation).await.map_err(|_| {
        "LocalVault did not respond. Session dropped. Verify the outcome before retrying."
            .to_owned()
    })?
}

#[cfg(target_os = "macos")]
async fn start_local_service() -> Result<(), String> {
    tokio::task::spawn_blocking(|| {
        let app = "/Applications/LocalVault.app";
        let requirement = r#"-R=anchor apple generic and certificate leaf[subject.OU] = TB8CC687M3 and identifier "com.localvault.desktop""#;
        let run = |program: &str, args: &[&str]| {
            std::process::Command::new(program).args(args)
                .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null())
                .status().is_ok_and(|status| status.success())
        };
        if !run("/usr/bin/codesign", &["--verify", "--strict", requirement, app]) {
            return Err("Cannot verify the installed LocalVault app".to_owned());
        }
        if !run("/usr/bin/open", &["-gj", app]) {
            return Err("Could not start the LocalVault service".to_owned());
        }
        Ok(())
    }).await.map_err(|_| "LocalVault startup failed".to_owned())??;
    for _ in 0..30 {
        if socket_path().exists() {
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    Err("LocalVault service unavailable".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stalled_exchange_expires_and_next_one_completes() {
        let budget = std::time::Duration::from_millis(20);
        assert!(
            bounded_exchange(budget, std::future::pending())
                .await
                .is_err()
        );
        let reply = bounded_exchange(budget, async { Ok(json!(42)) }).await;
        assert_eq!(reply, Ok(json!(42)));
    }

    #[test]
    fn only_known_reads_are_replayable() {
        let attachment = json!({"cmd":"mcp_get_attachment"});
        assert!(replay_safe(&attachment));
        assert!(request_budget(&attachment) < std::time::Duration::from_secs(10));
        for cmd in [
            "mcp_set_password",
            "mcp_create_item",
            "mcp_delete_item",
            "reveal",
            "unknown",
        ] {
            assert!(!replay_safe(&json!({"cmd":cmd})));
        }
    }
}
