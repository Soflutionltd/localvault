use argon2::{Algorithm, Argon2, Params, Version};
use zeroize::Zeroize;

use crate::error::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct KdfParams {
    pub memory_kib: u32,
    pub iterations: u32,
    pub parallelism: u32,
}

impl Default for KdfParams {
    fn default() -> Self {
        Self {
            memory_kib: 64 * 1024,
            iterations: 3,
            parallelism: 4,
        }
    }
}

impl KdfParams {
    pub fn validate(self) -> Result<Self> {
        if self.memory_kib < 8 * 1024 || self.iterations < 1 || self.parallelism < 1 {
            return Err(Error::WeakKdf);
        }
        Params::new(
            self.memory_kib,
            self.iterations,
            self.parallelism,
            Some(32),
        )
        .map_err(|err| Error::Crypto(err.to_string()))?;
        Ok(self)
    }

    pub fn derive(&self, password: &str, salt: &[u8]) -> Result<[u8; 32]> {
        if password.len() < 8 {
            return Err(Error::ShortPassword);
        }
        self.validate()?;
        let params = Params::new(
            self.memory_kib,
            self.iterations,
            self.parallelism,
            Some(32),
        )
        .map_err(|err| Error::Crypto(err.to_string()))?;
        let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
        let mut kek = [0u8; 32];
        argon
            .hash_password_into(password.as_bytes(), salt, &mut kek)
            .map_err(|_| Error::Crypto("argon2".into()))?;
        Ok(kek)
    }
}

pub fn zeroize_key(key: &mut [u8; 32]) {
    key.zeroize();
}

#[cfg(any(test, feature = "test-utils"))]
impl KdfParams {
    pub fn testing() -> Self {
        Self {
            memory_kib: 8 * 1024,
            iterations: 1,
            parallelism: 1,
        }
    }
}
