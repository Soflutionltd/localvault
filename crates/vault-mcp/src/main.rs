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
    let _ = std::fs::write(mcp_pub_path(), &pub_hex);
    let mut args = std::env::args().skip(1);
    let profile = match args.next().as_deref() {
        Some("--agent-profile") => {
            Some(args.next().filter(|v| valid_profile(v)).unwrap_or_else(|| {
                eprintln!("Invalid agent profile");
                std::process::exit(2)
            }))
        }
        None => None,
        Some(_) => {
            eprintln!("Unexpected option");
            std::process::exit(2)
        }
    };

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

        let listing = message["method"] == "tools/list";
        let response = handle_rpc(message, |mut request| {
            let profile=profile.as_deref();
            let peer=&pub_hex;
            let slot = &mut client;
            let secret = &key;
            async move {
                let project=matches!(request["cmd"].as_str(),Some("project_run"|"project_list"));
                if let Some(name)=profile {
                    if !project {return Err("This agent profile only supports project actions".into());}
                    sign_profile(name,peer,&mut request)?;
                }
                let fingerprint=if project {
                    Some(request["proof"]["key"].as_str().unwrap_or(peer).chars().take(16).collect::<String>())
                } else {None};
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
                    Ok(mut reply) => {
                        if reply["ok"] == false && let Some(id) = fingerprint {
                            reply["error"]=json!(format!("Check Developer > Agents and verify the connector fingerprint {id}."));
                        }
                        Ok(reply)
                    },
                    Err(_) if request["cmd"]=="project_run" => {
                        *slot=None;
                        Err("Action status unknown. Check activity before retrying.".into())
                    }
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

        if let Some(mut reply) = response {
            if profile.is_some()
                && listing
                && let Some(tools) = reply["result"]["tools"].as_array_mut()
            {
                tools.retain(|tool| {
                    matches!(
                        tool["name"].as_str(),
                        Some("project_actions" | "run_project_action")
                    )
                });
            }
            if write_line(&mut stdout, &reply).await.is_err() {
                break;
            }
        }
    }
}

async fn write_line(stdout: &mut tokio::io::Stdout, value: &Value) -> std::io::Result<()> {
    let mut line = serde_json::to_string(value).unwrap_or_else(|_| "{}".into());
    line.push('\n');
    stdout.write_all(line.as_bytes()).await?;
    stdout.flush().await
}

fn valid_profile(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

#[cfg(target_os = "macos")]
fn sign_profile(name: &str, peer: &str, request: &mut Value) -> Result<(), String> {
    use security_framework::passwords::{get_generic_password, set_generic_password};
    use zeroize::Zeroizing;
    const SERVICE: &str = "com.localvault.mcp.project-profile";
    let unavailable = "Agent profile unavailable";
    let seed = match get_generic_password(SERVICE, name) {
        Ok(bytes) => Zeroizing::new(bytes),
        Err(error) if error.code() == -25300 => {
            let mut fresh = Zeroizing::new(vec![0u8; 32]);
            getrandom::fill(&mut fresh).map_err(|_| unavailable)?;
            set_generic_password(SERVICE, name, &fresh).map_err(|_| unavailable)?;
            fresh
        }
        Err(_) => return Err(unavailable.into()),
    };
    vault_native_host::project_identity::sign(
        request,
        peer,
        seed.as_slice().try_into().map_err(|_| unavailable)?,
    )
}
#[cfg(not(target_os = "macos"))]
fn sign_profile(_: &str, _: &str, _: &mut Value) -> Result<(), String> {
    Err("Named project connectors require macOS".into())
}
