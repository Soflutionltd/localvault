//! A profile authenticates an isolated connector, never a self-reported MCP client name.
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};

fn payload(request: &Value, peer: &str, time: u64, nonce: &str) -> Result<Vec<u8>, String> {
    serde_json::to_vec(&(
        "localvault/project/v1",
        peer,
        time,
        nonce,
        &request["cmd"],
        &request["vault_id"],
        &request["project"],
        &request["action"],
    ))
    .map_err(|_| "Invalid project operation".into())
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn sign(request: &mut Value, peer: &str, seed: &[u8; 32]) -> Result<(), String> {
    let signer = SigningKey::from_bytes(seed);
    let time = now();
    let mut random = [0u8; 16];
    getrandom::fill(&mut random).map_err(|_| "Profile unavailable")?;
    let nonce = hex::encode(random);
    let signature = signer.sign(&payload(request, peer, time, &nonce)?);
    request["proof"] = json!({"key":hex::encode(signer.verifying_key().to_bytes()),
        "signature":hex::encode(signature.to_bytes()),"time":time,"nonce":nonce});
    Ok(())
}

pub fn verify(request: &Value, peer: &str) -> Option<(String, String, u64)> {
    let proof = request.get("proof")?;
    let time = proof["time"].as_u64()?;
    if time.abs_diff(now()) > 60 {
        return None;
    }
    let nonce = proof["nonce"].as_str()?;
    if nonce.len() != 32 {
        return None;
    }
    let key: [u8; 32] = hex::decode(proof["key"].as_str()?).ok()?.try_into().ok()?;
    let signature: [u8; 64] = hex::decode(proof["signature"].as_str()?)
        .ok()?
        .try_into()
        .ok()?;
    VerifyingKey::from_bytes(&key)
        .ok()?
        .verify_strict(
            &payload(request, peer, time, nonce).ok()?,
            &Signature::from_bytes(&signature),
        )
        .ok()?;
    Some((hex::encode(key), nonce.to_owned(), time.saturating_add(60)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signature_binds_bridge_project_and_operation() {
        let mut req =
            json!({"cmd":"project_run","vault_id":"vault","project":"app","action":"test"});
        sign(&mut req, "peer", &[9; 32]).unwrap();
        assert!(verify(&req, "peer").is_some());
        assert!(verify(&req, "other").is_none());
        for field in ["cmd", "vault_id", "project", "action"] {
            let mut other = req.clone();
            other[field] = json!("changed");
            assert!(verify(&other, "peer").is_none());
        }
    }
}
