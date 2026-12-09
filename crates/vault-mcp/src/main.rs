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
                if slot.is_none() {
                    let connected = IpcClient::connect(&socket_path(), secret)
                        .await
                        .map_err(|err| {
                            format!(
                                "LocalVault desktop app is unreachable or denied MCP access ({err}). Open LocalVault, unlock it, and enable MCP in Settings > Développeur."
                            )
                        })?;
                    *slot = Some(connected);
                }
                let first_try = if let Some(active) = slot.as_mut() {
                    active.call(&request).await
                } else {
                    unreachable!()
                };
                match first_try {
                    Ok(reply) => Ok(reply),
                    Err(_) => {
                        *slot = None;
                        let mut reconnected = IpcClient::connect(&socket_path(), secret)
                            .await
                            .map_err(|err| format!("LocalVault connection lost ({err})"))?;
                        let reply = reconnected
                            .call(&request)
                            .await
                            .map_err(|err| format!("LocalVault IPC error ({err})"))?;
                        *slot = Some(reconnected);
                        Ok(reply)
                    }
                }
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
