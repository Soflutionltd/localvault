use std::time::Duration;

use serde_json::json;
use vault_native_host::{
    CHROME_STORE_EXTENSION_ID, FIREFOX_EXTENSION_ID, IpcClient, IpcServer, load_or_create_host_key, native_manifest,
    native_manifest_firefox,
};
use x25519_dalek::PublicKey;

#[tokio::test]
async fn trusted_host_roundtrip_and_approval() {
    let path = std::path::PathBuf::from(format!("/tmp/lv-{}-a.sock", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let key_path = std::env::temp_dir().join(format!("lv-{}-host.key", std::process::id()));
    let _ = std::fs::remove_file(&key_path);
    let secret = load_or_create_host_key(&key_path).unwrap();
    let public = PublicKey::from(&secret).to_bytes();
    let server = IpcServer::new([public].into_iter().collect());
    let listener = server.clone();
    let socket = path.clone();
    tokio::spawn(async move {
        let _ = listener
            .serve(&socket, |request| Ok(json!({ "echo": request.get("cmd") })))
            .await;
    });
    wait_for_file(&path).await;
    let mut client = IpcClient::connect(&path, &secret).await.unwrap();
    let reply = client
        .call(&json!({"id": 1, "cmd": "matches"}))
        .await
        .unwrap();
    assert_eq!(reply["echo"], "matches");
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(&key_path);
}

#[tokio::test]
async fn unknown_host_waits_for_approval() {
    let path = std::path::PathBuf::from(format!("/tmp/lv-{}-b.sock", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let key_path = std::env::temp_dir().join(format!("lv-{}-host-b.key", std::process::id()));
    let _ = std::fs::remove_file(&key_path);
    let secret = load_or_create_host_key(&key_path).unwrap();
    let server = IpcServer::new(Default::default());
    let listener = server.clone();
    let socket = path.clone();
    tokio::spawn(async move {
        let _ = listener.serve(&socket, |_| Ok(json!({"ok": true}))).await;
    });
    wait_for_file(&path).await;
    let server_for_decision = server.clone();
    tokio::spawn(async move {
        for _ in 0..50 {
            if server_for_decision.pending_key().is_some() {
                assert!(server_for_decision.decide(true));
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    let mut client = IpcClient::connect(&path, &secret).await.unwrap();
    let reply = client.call(&json!({"cmd": "status"})).await.unwrap();
    assert_eq!(reply["ok"], true);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(&key_path);
}

#[test]
fn manifest_rejects_a_bad_extension_id() {
    let err = native_manifest(std::path::Path::new("/tmp/vault-native-host"), "nope").unwrap_err();
    assert!(err.to_string().contains("illisible"));
    let manifest = native_manifest(
        std::path::Path::new("/tmp/vault-native-host"),
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    )
    .unwrap();
    assert!(manifest.contains("chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/"));
    assert!(manifest.contains("com.localvault.host"));
    // The published extension always connects, without pasting any id.
    assert!(manifest.contains(&format!("chrome-extension://{CHROME_STORE_EXTENSION_ID}/")));
    let store_only = native_manifest(
        std::path::Path::new("/tmp/vault-native-host"),
        CHROME_STORE_EXTENSION_ID,
    )
    .unwrap();
    let value: serde_json::Value = serde_json::from_str(&store_only).unwrap();
    assert_eq!(value["allowed_origins"].as_array().unwrap().len(), 2);
}

#[test]
fn firefox_manifest_names_the_add_on_by_id() {
    let manifest = native_manifest_firefox(std::path::Path::new("/tmp/vault-native-host")).unwrap();
    let value: serde_json::Value = serde_json::from_str(&manifest).unwrap();
    assert_eq!(value["name"], "com.localvault.host");
    assert_eq!(value["allowed_extensions"][0], FIREFOX_EXTENSION_ID);
    assert!(value.get("allowed_origins").is_none());
}

async fn wait_for_file(path: &std::path::Path) {
    for _ in 0..50 {
        if path.exists() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("socket absente");
}
