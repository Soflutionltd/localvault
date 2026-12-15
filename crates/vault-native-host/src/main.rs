use serde_json::{Value, json};
use vault_native_host::{
    IpcClient, IpcError, host_key_path, load_or_create_host_key, read_native_message, socket_path,
    write_native_message,
};

#[tokio::main]
async fn main() {
    let key = match load_or_create_host_key(&host_key_path()) {
        Ok(key) => key,
        Err(err) => {
            eprintln!("clé de l'hôte illisible : {err}");
            std::process::exit(1);
        }
    };
    let mut client: Option<IpcClient> = None;
    loop {
        let message = match read_native_message().await {
            Ok(message) => message,
            Err(_) => break,
        };
        // A running browser keeps its native host across desktop restarts.
        // Reconnect once for reads on a stale stream. Never replay a mutation or a prompt.
        let mut retry = client.is_some() && can_retry(&message);
        let reply = loop {
            let current = if let Some(current) = client.as_mut() {
                current
            } else {
                let path = socket_path();
                match IpcClient::connect(&path, &key).await {
                    Ok(connected) => client.insert(connected),
                    Err(err) => {
                        break failure(&message, &err, matches!(path.try_exists(), Ok(false)));
                    }
                }
            };
            match current.call(&message).await {
                Ok(reply) => break reply,
                Err(err) => {
                    client = None;
                    if !retry || !matches!(err, IpcError::Io(_)) {
                        break failure(&message, &err, false);
                    }
                    retry = false;
                }
            }
        };
        if write_native_message(&reply).await.is_err() {
            break;
        }
    }
}

fn can_retry(message: &Value) -> bool {
    matches!(
        message.get("cmd").and_then(Value::as_str),
        Some("status" | "matches")
    )
}

fn failure(message: &Value, err: &IpcError, missing: bool) -> Value {
    let (reason, error) = match err {
        IpcError::Denied => (
            "denied",
            "Connexion refusée. Vérifiez les autorisations du navigateur dans LocalVault.",
        ),
        IpcError::Io(_) if missing => ("missing", "Ouvrez LocalVault sur votre ordinateur."),
        _ => (
            "unreachable",
            "LocalVault ne répond pas. Si le problème persiste, relancez LocalVault.",
        ),
    };
    json!({
        "id": message.get("id").cloned().unwrap_or(Value::Null),
        "ok": false,
        "offline": true,
        "connection_error": reason,
        "error": error
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_status_and_matches_are_safe_to_replay() {
        for cmd in ["status", "matches"] {
            assert!(can_retry(&json!({"cmd": cmd})));
        }
        for cmd in [
            "unlock_password",
            "unlock_touch_id",
            "save",
            "delete",
            "lock",
            "unknown",
        ] {
            assert!(!can_retry(&json!({"cmd": cmd})));
        }
    }

    #[test]
    fn distinguish_a_missing_endpoint_from_a_refusal_without_leaking_details() {
        let message = json!({"id": 17, "cmd": "status"});
        let io = IpcError::Io("private diagnostic".to_owned());
        let reply = failure(&message, &io, false);
        assert_eq!(reply["connection_error"], "unreachable");
        assert_eq!(reply["id"], 17);
        assert_eq!(reply["offline"], true);
        assert!(!reply.to_string().contains("private diagnostic"));
        assert_eq!(failure(&message, &io, true)["connection_error"], "missing");
        assert_eq!(
            failure(&message, &IpcError::Denied, false)["connection_error"],
            "denied"
        );
    }
}
