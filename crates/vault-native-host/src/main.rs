use serde_json::{Value, json};
use vault_native_host::{
    IpcClient, host_key_path, load_or_create_host_key, read_native_message, socket_path,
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
        if client.is_none() {
            client = IpcClient::connect(&socket_path(), &key).await.ok();
        }
        let reply = match client.as_mut() {
            Some(current) => match current.call(&message).await {
                Ok(reply) => reply,
                Err(err) => {
                    client = None;
                    failure(&message, &err.to_string())
                }
            },
            None => failure(&message, "LocalVault n'est pas ouvert"),
        };
        if write_native_message(&reply).await.is_err() {
            break;
        }
    }
}

fn failure(message: &Value, error: &str) -> Value {
    json!({
        "id": message.get("id").cloned().unwrap_or(Value::Null),
        "ok": false,
        "error": error
    })
}
