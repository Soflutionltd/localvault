use std::future::Future;

mod write_tools;
#[cfg(target_os = "macos")]
mod stream;

use serde_json::{Value, json};

const SUPPORTED_VERSIONS: &[&str] = &["2025-03-26", "2024-11-05"];
const DEFAULT_VERSION: &str = "2024-11-05";

pub fn tools_schema() -> Value {
    let mut tools = read_tools_schema();
    if let Some(list) = tools.as_array_mut() {
        list.extend(write_tools::schemas());
        #[cfg(target_os = "macos")]
        list.push(stream::schema());
    }
    tools
}

fn read_tools_schema() -> Value {
    json!([
        {
            "name": "list_vaults",
            "description": "List available vaults in LocalVault (id, name, kind, role).",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        },
        {
            "name": "list_items",
            "description": "List items in LocalVault without exposing passwords. Optionally filter by vault_id, favorites_only, or kind.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "vault_id": {
                        "type": "string",
                        "description": "Optional vault UUID to filter by."
                    },
                    "favorites_only": {
                        "type": "boolean",
                        "description": "When true, return only favorite items."
                    },
                    "kind": {
                        "type": "string",
                        "enum": [
                            "login",
                            "securenote",
                            "card",
                            "identity",
                            "api",
                            "ssh",
                            "server",
                            "database",
                            "wifi",
                            "bank",
                            "license"
                        ],
                        "description": "Optional item category filter."
                    }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "search_items",
            "description": "Search items by title, username, or domain without exposing passwords.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "Search term or domain name."
                    }
                },
                "required": ["query"],
                "additionalProperties": false
            }
        },
        {
            "name": "get_item",
            "description": "Retrieve item details by UUID, subject to MCP permissions. Passwords, notes and custom fields may be withheld independently of the current 2FA code.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "item_id": {
                        "type": "string",
                        "description": "Item UUID returned by list_items or search_items."
                    }
                },
                "required": ["item_id"],
                "additionalProperties": false
            }
        },
        {
            "name": "get_totp",
            "description": "Generate the current 2FA TOTP code for an item.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "item_id": {
                        "type": "string",
                        "description": "Item UUID."
                    }
                },
                "required": ["item_id"],
                "additionalProperties": false
            }
        }
    ])
}

pub async fn handle_rpc<F, Fut>(message: Value, call_ipc: F) -> Option<Value>
where
    F: FnOnce(Value) -> Fut,
    Fut: Future<Output = Result<Value, String>>,
{
    let id = message.get("id").cloned();
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    let params = message.get("params").cloned().unwrap_or_else(|| json!({}));

    if method.starts_with("notifications/") || (id.is_none() && method == "initialized") {
        return None;
    }
    let id = id?;

    match method {
        "initialize" => {
            let requested = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or(DEFAULT_VERSION);
            let version = if SUPPORTED_VERSIONS.contains(&requested) {
                requested
            } else {
                DEFAULT_VERSION
            };
            Some(rpc_ok(
                id,
                json!({
                    "protocolVersion": version,
                    "capabilities": {
                        "tools": {}
                    },
                    "serverInfo": {
                        "name": "localvault",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }),
            ))
        }
        "ping" => Some(rpc_ok(id, json!({}))),
        "tools/list" => Some(rpc_ok(id, json!({ "tools": tools_schema() }))),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Some(rpc_error(id, -32602, "Missing tool name"));
            };
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            #[cfg(target_os = "macos")]
            if name == "stream_attachment" {
                let (request, channel) = match stream::prepare(&args) {
                    Ok(prepared) => prepared,
                    Err(message) => return Some(rpc_ok(id, tool_error(message))),
                };
                let response = match call_ipc(request).await {
                    Ok(reply) if reply["ok"] == true => {
                        match tokio::task::spawn_blocking(move || stream::deliver(channel, reply)).await {
                            Ok(Ok(receipt)) => tool_ok(&receipt),
                            Ok(Err(message)) => tool_error(message),
                            Err(_) => tool_error("Local transfer failed"),
                        }
                    }
                    Ok(reply) => tool_error(reply["error"].as_str().unwrap_or("Attachment access denied")),
                    Err(message) => tool_error(&message),
                };
                return Some(rpc_ok(id, response));
            }
            let ipc_request = match build_ipc_request(name, &args) {
                Ok(req) => req,
                Err(msg) => return Some(rpc_ok(id, tool_error(&msg))),
            };
            match call_ipc(ipc_request).await {
                Ok(reply) => {
                    if reply.get("ok").and_then(Value::as_bool) == Some(false) {
                        let msg = reply
                            .get("error")
                            .and_then(Value::as_str)
                            .unwrap_or("LocalVault error");
                        Some(rpc_ok(id, tool_error(msg)))
                    } else {
                        match write_tools::finish(name, &args, reply) {
                            Ok(done) => Some(rpc_ok(id, tool_ok(&done))),
                            Err(msg) => Some(rpc_ok(id, tool_error(&msg))),
                        }
                    }
                }
                Err(msg) => Some(rpc_ok(id, tool_error(&msg))),
            }
        }
        _ => Some(rpc_error(id, -32601, &format!("Unknown method: {method}"))),
    }
}

fn build_ipc_request(tool_name: &str, args: &Value) -> Result<Value, String> {
    match tool_name {
        "list_vaults" => Ok(json!({
            "id": 1,
            "client": "mcp",
            "cmd": "vaults"
        })),
        "list_items" => Ok(json!({
            "id": 1,
            "client": "mcp",
            "cmd": "list_items",
            "vault_id": args.get("vault_id").and_then(Value::as_str),
            "favorites_only": args.get("favorites_only").and_then(Value::as_bool).unwrap_or(false),
            "kind": args.get("kind").and_then(Value::as_str),
        })),
        "search_items" => {
            let query = args
                .get("query")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| "query is required".to_string())?;
            Ok(json!({
                "id": 1,
                "client": "mcp",
                "cmd": "search",
                "query": query
            }))
        }
        "get_item" => {
            let item_id = args
                .get("item_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| "item_id is required".to_string())?;
            Ok(json!({
                "id": 1,
                "client": "mcp",
                "cmd": "reveal",
                "item_id": item_id
            }))
        }
        "get_totp" => {
            let item_id = args
                .get("item_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| "item_id is required".to_string())?;
            Ok(json!({
                "id": 1,
                "client": "mcp",
                "cmd": "totp",
                "item_id": item_id
            }))
        }
        other => write_tools::build_request(other, args)
            .unwrap_or_else(|| Err(format!("Unknown tool: {other}"))),
    }
}

fn rpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })
}

fn rpc_error(id: Value, code: i32, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}

fn tool_ok(payload: &Value) -> Value {
    let text = serde_json::to_string_pretty(payload).unwrap_or_else(|_| payload.to_string());
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": false
    })
}

fn tool_error(message: &str) -> Value {
    json!({
        "content": [{ "type": "text", "text": message }],
        "isError": true
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn initialize_and_list_tools() {
        let init = handle_rpc(
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "protocolVersion": "2025-03-26" }
            }),
            |_| async { Ok(json!({})) },
        )
        .await
        .unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(init["result"]["serverInfo"]["name"], "localvault");

        let list = handle_rpc(
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
            |_| async { Ok(json!({})) },
        )
        .await
        .unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 20 + usize::from(cfg!(target_os = "macos")));
        #[cfg(target_os = "macos")]
        assert!(tools.iter().any(|tool| tool["name"] == "stream_attachment"
            && tool["inputSchema"]["required"] == json!(["item_id", "attachment_id", "socket"])));
        assert!(tools.iter().any(|tool| tool["name"] == "search_archived_titles"
            && tool["inputSchema"]["required"] == json!(["vault_id", "query"])));
        for tool in tools {
            assert!(tool["inputSchema"]["type"] == "object", "{}", tool["name"]);
        }
    }

    #[tokio::test]
    async fn write_tools_forward_arguments_and_generate_without_a_password() {
        let reply = handle_rpc(
            json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "tools/call",
                "params": {
                    "name": "generate_password",
                    "arguments": { "item_id": "abc", "length": 32 }
                }
            }),
            |req| async move {
                assert_eq!(req["client"], "mcp");
                assert_eq!(req["cmd"], "mcp_set_password");
                assert_eq!(req["generate"]["length"], 32);
                assert_eq!(req["confirm"], false);
                assert!(req.get("password").is_none());
                Ok(json!({ "ok": true, "status": "plan" }))
            },
        )
        .await
        .unwrap();
        assert_eq!(reply["result"]["isError"], false);
    }

    #[tokio::test]
    async fn attachments_travel_by_file_and_never_reach_the_agent() {
        let dir = std::env::temp_dir().join(format!("vault-mcp-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("AuthKey.p8");
        std::fs::write(&source, b"-----BEGIN PRIVATE KEY-----").unwrap();
        let upload = handle_rpc(
            json!({
                "jsonrpc": "2.0",
                "id": 6,
                "method": "tools/call",
                "params": {
                    "name": "add_attachment",
                    "arguments": { "item_id": "abc", "path": source.to_str().unwrap() }
                }
            }),
            |req| async move {
                assert_eq!(req["cmd"], "mcp_add_attachment");
                assert_eq!(req["name"], "AuthKey.p8");
                assert!(req.get("path").is_none());
                assert_eq!(req["data_b64"], "LS0tLS1CRUdJTiBQUklWQVRFIEtFWS0tLS0t");
                Ok(json!({ "ok": true, "status": "plan" }))
            },
        )
        .await
        .unwrap();
        assert_eq!(upload["result"]["isError"], false);

        let target = dir.join("copy.p8");
        let download = handle_rpc(
            json!({
                "jsonrpc": "2.0",
                "id": 7,
                "method": "tools/call",
                "params": {
                    "name": "get_attachment",
                    "arguments": { "item_id": "abc", "name": "AuthKey.p8", "save_to": target.to_str().unwrap() }
                }
            }),
            |_| async {
                Ok(json!({ "ok": true, "name": "AuthKey.p8", "data_b64": "LS0tLS1CRUdJTiBQUklWQVRFIEtFWS0tLS0t" }))
            },
        )
        .await
        .unwrap();
        let text = download["result"]["content"][0]["text"].as_str().unwrap();
        assert!(!text.contains("LS0tLS1C"), "file content leaked to the agent");
        assert_eq!(std::fs::read(&target).unwrap(), b"-----BEGIN PRIVATE KEY-----");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(std::fs::metadata(&target).unwrap().permissions().mode() & 0o777, 0o600);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn notifications_produce_no_response() {
        let reply = handle_rpc(
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
            |_| async { Ok(json!({})) },
        )
        .await;
        assert!(reply.is_none());
    }

    #[tokio::test]
    async fn tool_call_tags_mcp_client_and_surfaces_errors() {
        let reply = handle_rpc(
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "search_items",
                    "arguments": { "query": "github" }
                }
            }),
            |req| async move {
                assert_eq!(req["client"], "mcp");
                assert_eq!(req["cmd"], "search");
                assert_eq!(req["query"], "github");
                Ok(json!({ "ok": true, "items": [] }))
            },
        )
        .await
        .unwrap();
        assert_eq!(reply["result"]["isError"], false);

        let err_reply = handle_rpc(
            json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": {
                    "name": "get_item",
                    "arguments": { "item_id": "abc" }
                }
            }),
            |_| async { Ok(json!({ "ok": false, "error": "coffre verrouillé" })) },
        )
        .await
        .unwrap();
        assert_eq!(err_reply["result"]["isError"], true);
        assert_eq!(
            err_reply["result"]["content"][0]["text"],
            "coffre verrouillé"
        );
    }
}
