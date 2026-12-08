use crate::error::{Error, Result};

pub fn encode_hex(bytes: &[u8]) -> String {
    hex::encode(bytes)
}

pub fn decode_fixed<const N: usize>(text: &str) -> Result<[u8; N]> {
    let bytes = hex::decode(text.trim()).map_err(|_| Error::Message("hexadécimal invalide".into()))?;
    bytes
        .try_into()
        .map_err(|_| Error::Message(format!("clé de {N} octets attendue")))
}

pub fn random_uuid() -> uuid::Uuid {
    uuid::Uuid::new_v4()
}
