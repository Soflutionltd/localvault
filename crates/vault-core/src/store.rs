#[path = "activity.rs"]
mod activity;
#[path = "item_history.rs"]
mod item_history;
pub use item_history::{ItemAction, ItemEvent, ItemOrigin, ItemPlatform};
use item_history::{Stamp, StampedItem};
#[path = "enterprise.rs"]
mod enterprise;

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

use crate::codec::random_uuid;
use crate::crypto::{
    WrappedDek, aead_decrypt, aead_encrypt, decode_recovery_code, derive_activity_log_key,
    derive_backup_v2_key, derive_recovery_key, derive_totp_guard_key, ed25519_public,
    Sealed, encode_recovery_code, generate_identity, item_aad, open_sealed, random_bytes, seal_for,
    sign, unwrap_dek, verify, wrap_dek, x25519_public,
};
use crate::error::{Error, Result};
use crate::hlc::Hlc;
use crate::import_1pux::{
    OnePuxImportMode, OnePuxImportReport, Parsed1Pux, parse_1pux_bytes, parse_1pux_file,
};
use crate::import_csv::{CsvImportReport, parse_1password_csv, parse_csv_universal};
use crate::import_cxf::{
    CxfDeferrals, CxfExportResult, CxfImportReport, ParsedCxf, build_cxf_export_json, parse_cxf_file,
    normalize_b64url_str, parse_cxf_json,
};
use crate::kdf::{KdfParams, zeroize_key};
use crate::migration::{KeyMerge, conflicting_fields, find_item, matching_key, merge_key, unique_keys};
use crate::model::{
    AccountGuardRecord, ApplyReport, Attachment, Conflict, IdentityPublic, Item, ItemDraft, ItemKind,
    MAX_ATTACHMENT_BYTES, MemberInfo, MemberLabel, MemberRecord, Passkey, Role, SignedOp,
    SyncBundle, TRANSFER_DELAY_MS, TransferRecord, TransferState, VaultInfo, VaultKind,
    AgentAccess, AppKind, VaultAccess, VaultDetailsRecord, VaultRecord, VaultTransfer, Watermark, WrappedKeyRecord, hosts_match,
    hosts_match_strict, vault_details_message, vault_details_valid, account_guard_message, label_message, member_message, op_message, transfer_message, vault_message, wrap_message,
};
use crate::passkey::{
    PasskeyAssertRequest, PasskeyAssertionOutput, PasskeyCreateRequest, PasskeyRegistrationOutput,
    decode_b64_flexible, generate_passkey, normalize_rp_id, sign_assertion,
};
use crate::security::ActivityEvent;

const SCHEMA: &str = "
CREATE TABLE meta (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  salt BLOB NOT NULL,
  memory_kib INTEGER NOT NULL,
  iterations INTEGER NOT NULL,
  parallelism INTEGER NOT NULL,
  identity_nonce BLOB NOT NULL,
  identity_ct BLOB NOT NULL,
  ed25519_pub BLOB NOT NULL,
  x25519_pub BLOB NOT NULL,
  hlc_ts INTEGER NOT NULL,
  hlc_counter INTEGER NOT NULL
);
CREATE TABLE vaults (
  id BLOB PRIMARY KEY,
  kind TEXT NOT NULL,
  name TEXT NOT NULL,
  key_version INTEGER NOT NULL,
  creator_ed25519 BLOB NOT NULL,
  signer_ed25519 BLOB NOT NULL,
  signature BLOB NOT NULL
);
CREATE TABLE members (
  vault_id BLOB NOT NULL,
  x25519_pub BLOB NOT NULL,
  ed25519_pub BLOB NOT NULL,
  role TEXT NOT NULL,
  removed INTEGER NOT NULL,
  removal_ts INTEGER NOT NULL,
  removal_counter INTEGER NOT NULL,
  signer_ed25519 BLOB NOT NULL,
  signature BLOB NOT NULL,
  PRIMARY KEY (vault_id, ed25519_pub),
  FOREIGN KEY (vault_id) REFERENCES vaults(id)
);
CREATE TABLE wrapped_keys (
  vault_id BLOB NOT NULL,
  key_version INTEGER NOT NULL,
  member_x25519 BLOB NOT NULL,
  ephemeral_pub BLOB NOT NULL,
  nonce BLOB NOT NULL,
  ciphertext BLOB NOT NULL,
  signer_ed25519 BLOB NOT NULL,
  signature BLOB NOT NULL,
  PRIMARY KEY (vault_id, key_version, member_x25519),
  FOREIGN KEY (vault_id) REFERENCES vaults(id)
);
CREATE TABLE ops_log (
  op_id BLOB PRIMARY KEY,
  vault_id BLOB NOT NULL,
  item_id BLOB NOT NULL,
  actor_ed25519 BLOB NOT NULL,
  hlc_ts INTEGER NOT NULL,
  hlc_counter INTEGER NOT NULL,
  key_version INTEGER NOT NULL,
  deleted INTEGER NOT NULL,
  payload BLOB NOT NULL,
  signature BLOB NOT NULL,
  FOREIGN KEY (vault_id) REFERENCES vaults(id)
);
CREATE TABLE items (
  item_id BLOB PRIMARY KEY,
  vault_id BLOB NOT NULL,
  key_version INTEGER NOT NULL,
  payload BLOB NOT NULL,
  hlc_ts INTEGER NOT NULL,
  hlc_counter INTEGER NOT NULL,
  actor_ed25519 BLOB NOT NULL,
  deleted INTEGER NOT NULL,
  FOREIGN KEY (vault_id) REFERENCES vaults(id)
);
CREATE TABLE member_labels (
  vault_id BLOB NOT NULL,
  ed25519_pub BLOB NOT NULL,
  label TEXT NOT NULL,
  signer_ed25519 BLOB NOT NULL,
  signature BLOB NOT NULL,
  PRIMARY KEY (vault_id, ed25519_pub),
  FOREIGN KEY (vault_id) REFERENCES vaults(id)
);
CREATE TABLE recovery_slot (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  nonce BLOB NOT NULL,
  identity_ct BLOB NOT NULL,
  created_at INTEGER NOT NULL
);
CREATE INDEX idx_ops_vault_actor ON ops_log(vault_id, actor_ed25519, hlc_ts, hlc_counter);
CREATE INDEX idx_items_vault ON items(vault_id);
";

// Only identifiers for recent sites live with the unlocked session. Never cache
// a URL, a decrypted item or a permission decision.
#[derive(Default)]
struct DomainLookups {
    revision: (u64, i64),
    vaults: Vec<uuid::Uuid>,
    sites: HashMap<[u8; 32], Vec<uuid::Uuid>>,
}

struct Unlocked {
    domains: std::cell::RefCell<DomainLookups>,
    signing_seed: Zeroizing<[u8; 32]>,
    exchange_seed: Zeroizing<[u8; 32]>,
    actor: [u8; 32],
    x25519: [u8; 32],
    deks: HashMap<(uuid::Uuid, u32), Zeroizing<[u8; 32]>>,
}

/// A code timestamped by the engine before any lock, password derivation or disk I/O.
pub struct DeviceCode<'a> {
    digits: &'a str,
    received: u64,
}

impl<'a> DeviceCode<'a> {
    pub fn receive(digits: &'a str) -> Result<Self> {
        let received = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| Error::Clock)?
            .as_secs();
        Ok(Self { digits, received })
    }

    #[cfg(test)]
    pub(crate) fn at(digits: &'a str, received: u64) -> Self {
        Self { digits, received }
    }
}

pub struct Store {
    conn: Connection,
    /// This computer or phone, as the app identifies it: the account's two-factor code is asked
    /// once on each device, never stored in the vault file.
    device_tag: Option<[u8; 32]>,
    unlocked: Option<Unlocked>,
    kdf: KdfParams,
    time_override: Option<u64>,
    activity_days: u8,
    hlc_ts: u64,
    hlc_counter: u32,
    /// The app this store is opened in: vaults its managers closed to that app stay locked.
    /// `None` (tests, tools) enforces nothing.
    app: Option<AppKind>,
    origin: Option<ItemOrigin>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Store")
            .field("unlocked", &self.is_unlocked())
            .finish()
    }
}

impl Store {
    pub fn create(path: &Path, master_password: &str, params: &KdfParams) -> Result<Self> {
        if path.exists() {
            return Err(Error::AlreadyExists);
        }
        let params = params.validate()?;
        let mut salt = random_bytes::<16>()?;
        let mut kek = params.derive(master_password, &salt)?;
        let (signing, exchange) = generate_identity()?;
        let actor = ed25519_public(&signing);
        let x25519 = x25519_public(&exchange);
        let mut identity = [0u8; 64];
        identity[..32].copy_from_slice(&signing.to_bytes());
        identity[32..].copy_from_slice(&exchange.to_bytes());
        let nonce = random_bytes::<24>()?;
        let identity_ct = aead_encrypt(&kek, &nonce, b"localvault-identity-v1", &identity)?;
        identity.zeroize();
        zeroize_key(&mut kek);

        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| Error::Db(err.to_string()))?;
        }
        let conn = open_conn(path, true)?;
        conn.execute_batch(SCHEMA)?;
        ensure_transfers(&conn)?;
        conn.execute(
            "INSERT INTO meta (id, salt, memory_kib, iterations, parallelism, identity_nonce, identity_ct, ed25519_pub, x25519_pub, hlc_ts, hlc_counter)
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, 0)",
            params![
                salt.as_slice(),
                params.memory_kib,
                params.iterations,
                params.parallelism,
                nonce.as_slice(),
                identity_ct,
                actor.as_slice(),
                x25519.as_slice(),
            ],
        )?;
        salt.zeroize();
        let signing_seed = Zeroizing::new(signing.to_bytes());
        let exchange_seed = Zeroizing::new(exchange.to_bytes());
        Ok(Self {
            conn,
            device_tag: None,
            app: None,
            origin: None,
            unlocked: Some(Unlocked {
                domains: Default::default(),
                signing_seed,
                exchange_seed,
                actor,
                x25519,
                deks: HashMap::new(),
            }),
            kdf: params,
            time_override: None,
            activity_days: 0,
            hlc_ts: 0,
            hlc_counter: 0,
        })
    }

    pub fn open(path: &Path, master_password: &str) -> Result<Self> {
        Self::open_identity(path, master_password)?.finish_open()
    }

    /// Returns None when a new device still needs a valid code. No vault keys are
    /// loaded for a missing or rejected code, and no pending session is retained.
    pub fn open_for_device(
        path: &Path,
        master_password: &str,
        device_id: &str,
        code: Option<DeviceCode<'_>>,
    ) -> Result<Option<Self>> {
        let mut store = Self::open_identity(path, master_password)?;
        store.set_device_id(device_id)?;
        let needs_code = store.needs_totp_on_this_device()?;
        if needs_code {
            let Some(code) = code else {
                return Ok(None);
            };
            if !store.verify_account_totp_at(code.digits, code.received)? {
                return Ok(None);
            }
        }
        let mut store = store.finish_open()?;
        if needs_code {
            store.trust_this_device()?;
            let _ = store.record_activity(
                "device_confirmed",
                "Nouvel appareil confirmé",
                "Cet appareil a été confirmé avec le code 2FA du compte",
                None,
                None,
            );
        }
        Ok(Some(store))
    }

    fn open_identity(path: &Path, master_password: &str) -> Result<Self> {
        let conn = open_conn(path, false)?;
        ensure_labels(&conn)?;
        ensure_transfers(&conn)?;
        ensure_recovery_slot(&conn)?;
        let (salt, kdf, nonce, identity_ct, hlc_ts, hlc_counter): (
            Vec<u8>,
            KdfParams,
            Vec<u8>,
            Vec<u8>,
            u64,
            u32,
        ) = conn.query_row(
            "SELECT salt, memory_kib, iterations, parallelism, identity_nonce, identity_ct, hlc_ts, hlc_counter FROM meta WHERE id = 1",
            [],
            |row| {
                Ok((
                    row.get(0)?,
                    KdfParams {
                        memory_kib: row.get(1)?,
                        iterations: row.get(2)?,
                        parallelism: row.get(3)?,
                    },
                    row.get(4)?,
                    row.get(5)?,
                    get_u64(row, 6)?,
                    row.get(7)?,
                ))
            },
        )?;
        let mut kek = kdf.derive(master_password, &salt)?;
        let nonce_bytes = as_array::<24>(nonce)?;
        let plain = aead_decrypt(&kek, &nonce_bytes, b"localvault-identity-v1", &identity_ct)
            .map_err(|_| Error::BadPassword);
        zeroize_key(&mut kek);
        let plain = plain?;
        if plain.len() != 64 {
            return Err(Error::Corrupt);
        }
        let mut signing_seed = [0u8; 32];
        let mut exchange_seed = [0u8; 32];
        signing_seed.copy_from_slice(&plain[..32]);
        exchange_seed.copy_from_slice(&plain[32..]);
        let signing = ed25519_dalek::SigningKey::from_bytes(&signing_seed);
        let exchange = x25519_dalek::StaticSecret::from(exchange_seed);
        let actor = ed25519_public(&signing);
        let x25519 = x25519_public(&exchange);
        let store = Self {
            conn,
            device_tag: None,
            app: None,
            origin: None,
            unlocked: Some(Unlocked {
                domains: Default::default(),
                signing_seed: Zeroizing::new(signing_seed),
                exchange_seed: Zeroizing::new(exchange.to_bytes()),
                actor,
                x25519,
                deks: HashMap::new(),
            }),
            kdf,
            time_override: None,
            activity_days: 0,
            hlc_ts,
            hlc_counter,
        };
        exchange_seed.zeroize();
        Ok(store)
    }

    fn finish_open(mut self) -> Result<Self> {
        self.observe_own_history()?;
        self.refresh_deks()?;
        self.protect_created_vaults()?;
        self.reconcile_full_access();
        Ok(self)
    }

    pub fn lock(&mut self) {
        self.unlocked = None;
    }

    pub fn is_unlocked(&self) -> bool {
        self.unlocked.is_some()
    }

    pub fn verify_master_password(&self, master_password: &str) -> Result<bool> {
        let (salt, kdf, nonce, identity_ct): (Vec<u8>, KdfParams, Vec<u8>, Vec<u8>) =
            self.conn.query_row(
                "SELECT salt, memory_kib, iterations, parallelism, identity_nonce, identity_ct FROM meta WHERE id = 1",
                [],
                |row| {
                    Ok((
                        row.get(0)?,
                        KdfParams {
                            memory_kib: row.get(1)?,
                            iterations: row.get(2)?,
                            parallelism: row.get(3)?,
                        },
                        row.get(4)?,
                        row.get(5)?,
                    ))
                },
            )?;
        let mut kek = match kdf.derive(master_password, &salt) {
            Ok(key) => key,
            Err(Error::ShortPassword) => return Ok(false),
            Err(err) => return Err(err),
        };
        let nonce_bytes = as_array::<24>(nonce)?;
        let ok = aead_decrypt(&kek, &nonce_bytes, b"localvault-identity-v1", &identity_ct).is_ok();
        zeroize_key(&mut kek);
        Ok(ok)
    }

    /// Re-encrypts the master identity key under a new master password without altering any
    /// vault DEKs, items, or the existing emergency recovery slot.
    pub fn change_master_password(
        &mut self,
        current_master_password: &str,
        new_master_password: &str,
    ) -> Result<()> {
        if new_master_password.chars().count() < 8 {
            return Err(Error::ShortPassword);
        }
        if !self.verify_master_password(current_master_password)? {
            return Err(Error::BadPassword);
        }
        let unlocked = self.unlocked()?;
        let mut identity = [0u8; 64];
        identity[..32].copy_from_slice(&unlocked.signing_seed[..]);
        identity[32..].copy_from_slice(&unlocked.exchange_seed[..]);
        let mut salt = random_bytes::<16>()?;
        let mut kek = self.kdf.derive(new_master_password, &salt)?;
        let nonce = random_bytes::<24>()?;
        let identity_ct = aead_encrypt(&kek, &nonce, b"localvault-identity-v1", &identity);
        identity.zeroize();
        zeroize_key(&mut kek);
        let identity_ct = identity_ct?;
        self.conn.execute(
            "UPDATE meta SET salt = ?1, identity_nonce = ?2, identity_ct = ?3 WHERE id = 1",
            params![salt.as_slice(), nonce.as_slice(), identity_ct],
        )?;
        salt.zeroize();
        Ok(())
    }

    pub fn create_recovery_code(&mut self) -> Result<Zeroizing<String>> {
        self.save_recovery_code(|_| Ok(()))
    }

    /// Keep the previous slot valid until the replacement has been saved.
    pub fn save_recovery_code(&mut self, save: impl FnOnce(&str) -> Result<()>) -> Result<Zeroizing<String>> {
        ensure_recovery_slot(&self.conn)?;
        let unlocked = self.unlocked()?;
        let mut identity = [0u8; 64];
        identity[..32].copy_from_slice(&unlocked.signing_seed[..]);
        identity[32..].copy_from_slice(&unlocked.exchange_seed[..]);
        let mut raw = random_bytes::<20>()?;
        let mut key = derive_recovery_key(&raw)?;
        let nonce = random_bytes::<24>()?;
        let identity_ct = aead_encrypt(&key, &nonce, b"localvault-recovery-identity-v1", &identity);
        identity.zeroize();
        zeroize_key(&mut key);
        let code = Zeroizing::new(encode_recovery_code(&raw));
        raw.zeroize();
        let identity_ct = identity_ct?;
        save(&code)?;
        let now = self.now();
        self.conn.execute(
            "INSERT OR REPLACE INTO recovery_slot (id, nonce, identity_ct, created_at)
             VALUES (1, ?1, ?2, ?3)",
            params![nonce.as_slice(), identity_ct, now as i64],
        )?;
        Ok(code)
    }

    pub fn has_recovery_code(&self) -> Result<Option<u64>> {
        ensure_recovery_slot(&self.conn)?;
        let created: Option<i64> = self
            .conn
            .query_row(
                "SELECT created_at FROM recovery_slot WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        Ok(created.map(|value| value.max(0) as u64))
    }

    pub fn revoke_recovery_code(&mut self) -> Result<()> {
        let _ = self.unlocked()?;
        ensure_recovery_slot(&self.conn)?;
        self.conn.execute("DELETE FROM recovery_slot WHERE id = 1", [])?;
        Ok(())
    }

    pub fn has_account_totp(&self) -> Result<Option<u64>> {
        ensure_totp_guard(&self.conn)?;
        let created: Option<i64> = self
            .conn
            .query_row(
                "SELECT created_at FROM totp_guard WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        Ok(created.map(|value| value.max(0) as u64))
    }

    /// Enroll a new store before publishing its private staging directory. Verify
    /// the submitted code against our clock before the potentially slow key derivation.
    pub fn create_with_account_totp(
        path: &Path,
        master_password: &str,
        params: &KdfParams,
        device_id: &str,
        secret_base32: &str,
        verification_code: &str,
    ) -> Result<Self> {
        let submitted = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| Error::Totp("horloge indisponible".into()))?
            .as_secs();
        let matched_step = crate::totp::verify_totp_code(secret_base32, verification_code, submitted, None)?
            .ok_or_else(|| Error::Totp("code 2FA à 6 chiffres invalide".into()))?;
        let mut store = Self::create(path, master_password, params)?;
        store.set_device_id(device_id)?;
        store.install_verified_totp(secret_base32, store.now(), matched_step)?;
        Ok(store)
    }

    pub fn enable_account_totp(
        &mut self,
        current_master_password: &str,
        secret_base32: &str,
        verification_code: &str,
    ) -> Result<u64> {
        self.refuse_replacing_totp()?;
        if !self.verify_master_password(current_master_password)? {
            return Err(Error::BadPassword);
        }
        let now = self.now();
        let now_secs = now / 1000;
        let matched_step =
            crate::totp::verify_totp_code(secret_base32, verification_code, now_secs, None)?
                .ok_or_else(|| Error::Totp("code 2FA à 6 chiffres invalide".into()))?;
        self.install_verified_totp(secret_base32, now, matched_step)
    }

    fn install_verified_totp(&mut self, secret_base32: &str, now: u64, matched_step: u64) -> Result<u64> {
        let clean_secret = Zeroizing::new(
            secret_base32
                .chars()
                .filter(|ch| !ch.is_whitespace() && *ch != '-' && *ch != '=')
                .map(|ch| ch.to_ascii_uppercase())
                .collect::<String>(),
        );
        self.store_totp_guard(&clean_secret, now, matched_step)?;
        set_totp_guard_updated_at(&self.conn, now)?;
        // Whoever just scanned the code on this device holds it: no need to ask again here.
        if self.device_tag.is_some() {
            self.trust_this_device()?;
        }
        Ok(now)
    }

    /// Names the device this vault is opened on, from an identifier the app reads from the
    /// computer or phone itself (never from the vault file, which can be copied elsewhere).
    pub fn set_device_id(&mut self, device_id: &str) -> Result<()> {
        let trimmed = device_id.trim();
        if trimmed.is_empty() {
            return Err(Error::Message("identifiant d'appareil vide".into()));
        }
        let mut hasher = Sha256::new();
        hasher.update(b"localvault-device-trust-v1");
        hasher.update(self.actor()?);
        hasher.update(trimmed.as_bytes());
        self.device_tag = Some(hasher.finalize().into());
        Ok(())
    }

    /// True when the account has a two-factor code that this device has never been shown: the
    /// same vault copied onto another computer then takes the code before it opens. A device
    /// the app has not named counts as new.
    pub fn needs_totp_on_this_device(&self) -> Result<bool> {
        if self.has_account_totp()?.is_none() {
            return Ok(false);
        }
        let Some(tag) = self.device_tag else {
            return Ok(true);
        };
        ensure_device_trust(&self.conn)?;
        let trusted = self
            .conn
            .query_row(
                "SELECT 1 FROM device_trust WHERE tag = ?1",
                params![tag.as_slice()],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        Ok(!trusted)
    }

    /// Remembers that the account's two-factor code was proven on this device.
    pub fn trust_this_device(&mut self) -> Result<()> {
        let _ = self.unlocked()?;
        let tag = self
            .device_tag
            .ok_or_else(|| Error::Message("appareil non identifié".into()))?;
        ensure_device_trust(&self.conn)?;
        self.conn.execute(
            "INSERT OR REPLACE INTO device_trust (tag, trusted_at) VALUES (?1, ?2)",
            params![tag.as_slice(), self.now() as i64],
        )?;
        Ok(())
    }

    /// Checks the account's two-factor code on a device that has not seen it yet and, when it
    /// matches, trusts the device from now on.
    pub fn confirm_device_with_totp(&mut self, code: &str) -> Result<bool> {
        if !self.verify_account_totp(code)? {
            return Ok(false);
        }
        self.trust_this_device()?;
        Ok(true)
    }

    fn totp_guard_key(&self) -> Result<[u8; 32]> {
        let unlocked = self.unlocked()?;
        let mut identity = [0u8; 64];
        identity[..32].copy_from_slice(&unlocked.signing_seed[..]);
        identity[32..].copy_from_slice(&unlocked.exchange_seed[..]);
        let guard_key = derive_totp_guard_key(&identity);
        identity.zeroize();
        guard_key
    }

    /// Keeps the account's two-factor secret, sealed with this device's own key.
    fn store_totp_guard(&mut self, secret: &str, created_at: u64, last_used_step: u64) -> Result<()> {
        let mut guard_key = self.totp_guard_key()?;
        let nonce = random_bytes::<24>()?;
        let secret_ct = aead_encrypt(
            &guard_key,
            &nonce,
            b"localvault-totp-guard-v1",
            secret.as_bytes(),
        );
        zeroize_key(&mut guard_key);
        let secret_ct = secret_ct?;
        ensure_totp_guard(&self.conn)?;
        self.conn.execute(
            "INSERT OR REPLACE INTO totp_guard (id, nonce, secret_ct, created_at, last_used_step)
             VALUES (1, ?1, ?2, ?3, ?4)",
            params![
                nonce.as_slice(),
                secret_ct,
                created_at as i64,
                last_used_step as i64,
            ],
        )?;
        Ok(())
    }

    /// The account's two-factor secret and the last time step used on this device.
    fn totp_guard_secret(&self) -> Result<Option<(Zeroizing<String>, u64)>> {
        ensure_totp_guard(&self.conn)?;
        let row: Option<(Vec<u8>, Vec<u8>, i64)> = self
            .conn
            .query_row(
                "SELECT nonce, secret_ct, last_used_step FROM totp_guard WHERE id = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let Some((nonce_vec, secret_ct, last_step_i64)) = row else {
            return Ok(None);
        };
        let mut guard_key = self.totp_guard_key()?;
        let nonce = as_array::<24>(nonce_vec)?;
        let plain = aead_decrypt(&guard_key, &nonce, b"localvault-totp-guard-v1", &secret_ct);
        zeroize_key(&mut guard_key);
        let plain = Zeroizing::new(plain?);
        let secret = Zeroizing::new(
            String::from_utf8(plain.to_vec()).map_err(|_| Error::Corrupt)?,
        );
        Ok(Some((secret, last_step_i64.max(0) as u64)))
    }

    pub fn verify_account_totp(&mut self, code: &str) -> Result<bool> {
        self.verify_account_totp_at(code, self.now() / 1000)
    }

    fn verify_account_totp_at(&mut self, code: &str, now_secs: u64) -> Result<bool> {
        let Some((secret_str, last_step)) = self.totp_guard_secret()? else {
            return Ok(true);
        };
        let last_used = (last_step > 0).then_some(last_step);
        if let Some(matched_step) =
            crate::totp::verify_totp_code(&secret_str, code, now_secs, last_used)?
        {
            // Concurrent opens must not both consume the same code.
            let changed = self.conn.execute(
                "UPDATE totp_guard SET last_used_step = ?1 WHERE id = 1 AND last_used_step = ?2",
                params![matched_step as i64, last_step as i64],
            )?;
            Ok(changed == 1)
        } else {
            Ok(false)
        }
    }

    /// Moves the account's two-factor code to another authenticator app: the master password,
    /// the current code and a code from the new app. The account is never left without one.
    pub fn replace_account_totp(
        &mut self,
        current_master_password: &str,
        current_code: &str,
        new_secret_base32: &str,
        new_code: &str,
    ) -> Result<u64> {
        if self.has_account_totp()?.is_none() {
            return Err(Error::Message(
                "la double authentification n'est pas encore active sur ce compte".into(),
            ));
        }
        if !self.verify_master_password(current_master_password)? {
            return Err(Error::BadPassword);
        }
        let now = self.now();
        let matched_step =
            crate::totp::verify_totp_code(new_secret_base32, new_code, now / 1000, None)?
                .ok_or_else(|| {
                    Error::Totp("code de la nouvelle application 2FA invalide".into())
                })?;
        if !self.verify_account_totp(current_code)? {
            return Err(Error::Totp("code 2FA actuel incorrect ou déjà utilisé".into()));
        }
        let clean_secret = Zeroizing::new(
            new_secret_base32
                .chars()
                .filter(|ch| !ch.is_whitespace() && *ch != '-' && *ch != '=')
                .map(|ch| ch.to_ascii_uppercase())
                .collect::<String>(),
        );
        self.store_totp_guard(&clean_secret, now, matched_step)?;
        set_totp_guard_updated_at(&self.conn, now)?;
        if self.device_tag.is_some() {
            self.trust_this_device()?;
        }
        Ok(now)
    }

    /// Marks `device` as one of this person's own devices, paired by QR: `enrolled` when it
    /// scanned this device's code, otherwise this device scanned its code. Both ways, the
    /// account's two-factor state goes to it and is taken from it, so a change reaches every
    /// device of the account.
    pub fn mark_own_device(&mut self, device: &IdentityPublic, enrolled: bool) -> Result<()> {
        ensure_own_devices(&self.conn)?;
        self.conn.execute(
            "INSERT INTO own_device (x25519, ed25519, enrolled) VALUES (?1, ?2, ?3)
             ON CONFLICT(x25519) DO UPDATE SET ed25519 = excluded.ed25519,
               enrolled = MAX(own_device.enrolled, excluded.enrolled)",
            params![
                device.x25519.as_slice(),
                device.ed25519.as_slice(),
                i64::from(enrolled)
            ],
        )?;
        Ok(())
    }

    /// Devices this device itself added to a Personal vault: its own signature on the membership
    /// is the proof, since a vault's kind and creator come from whoever sent it.
    fn in_my_personal_vault(&self, column: &str, key: &[u8; 32]) -> Result<bool> {
        let me = self.actor()?;
        let sql = format!(
            "SELECT 1 FROM members m JOIN vaults v ON v.id = m.vault_id
             WHERE v.kind = ?1 AND m.signer_ed25519 = ?2 AND m.removed = 0 AND m.{column} = ?3"
        );
        Ok(self
            .conn
            .query_row(
                &sql,
                params![VaultKind::Personal.as_str(), me.as_slice(), key.as_slice()],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    fn sends_account_guard_to(&self, x25519: &[u8; 32]) -> Result<bool> {
        ensure_own_devices(&self.conn)?;
        let enrolled = self
            .conn
            .query_row(
                "SELECT 1 FROM own_device WHERE x25519 = ?1",
                params![x25519.as_slice()],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        Ok(enrolled || self.in_my_personal_vault("x25519_pub", x25519)?)
    }

    fn accepts_account_guard_from(&self, ed25519: &[u8; 32]) -> Result<bool> {
        ensure_own_devices(&self.conn)?;
        let known = self
            .conn
            .query_row(
                "SELECT 1 FROM own_device WHERE ed25519 = ?1",
                params![ed25519.as_slice()],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        Ok(known || self.in_my_personal_vault("ed25519_pub", ed25519)?)
    }

    /// True when the account already has a two-factor code. Replacing it takes the current
    /// code too, so a master password alone never swaps it.
    fn refuse_replacing_totp(&self) -> Result<()> {
        if self.has_account_totp()?.is_some() {
            return Err(Error::Message(
                "la double authentification est déjà active : changez d'application 2FA dans Réglages > Sécurité, avec le code actuel"
                    .into(),
            ));
        }
        Ok(())
    }

    /// The account's two-factor state sealed for each of this person's other devices, for a
    /// sync folder that every device reads.
    pub fn account_guards_for_own_devices(&self) -> Result<Vec<AccountGuardRecord>> {
        let me = self.x25519()?;
        ensure_own_devices(&self.conn)?;
        let mut stmt = self.conn.prepare(
            "SELECT x25519 FROM own_device
             UNION
             SELECT m.x25519_pub FROM members m JOIN vaults v ON v.id = m.vault_id
             WHERE v.kind = ?1 AND m.removed = 0 AND m.signer_ed25519 = ?2",
        )?;
        let rows = stmt.query_map(
            params![VaultKind::Personal.as_str(), self.actor()?.as_slice()],
            |row| row.get::<_, Vec<u8>>(0),
        )?;
        let mut guards = Vec::new();
        for row in rows {
            let device = as_array::<32>(row?)?;
            if device == me {
                continue;
            }
            if let Some(guard) = self.account_guard_for(&device)? {
                guards.push(guard);
            }
        }
        Ok(guards)
    }

    /// How many other devices of this person this device knows: those paired by QR and those
    /// it added to its Personal vault. One of them may hold the account's two-factor code even
    /// when it has not reached this device yet.
    pub fn other_own_device_count(&self) -> Result<u32> {
        let me = self.x25519()?;
        ensure_own_devices(&self.conn)?;
        let mut stmt = self.conn.prepare(
            "SELECT x25519 FROM own_device
             UNION
             SELECT m.x25519_pub FROM members m JOIN vaults v ON v.id = m.vault_id
             WHERE v.kind = ?1 AND m.removed = 0 AND m.signer_ed25519 = ?2",
        )?;
        let rows = stmt.query_map(
            params![VaultKind::Personal.as_str(), self.actor()?.as_slice()],
            |row| row.get::<_, Vec<u8>>(0),
        )?;
        let mut count = 0u32;
        for row in rows {
            if as_array::<32>(row?)? != me {
                count = count.saturating_add(1);
            }
        }
        Ok(count)
    }

    /// When the account's two-factor code last changed here, 0 when it never had one.
    pub fn account_guard_updated_at(&self) -> Result<u64> {
        totp_guard_updated_at(&self.conn)
    }

    /// The account's two-factor state sealed for `peer_x25519`, when it is one of this person's
    /// devices and the account has ever had a two-factor code.
    pub fn account_guard_for(&self, peer_x25519: &[u8; 32]) -> Result<Option<AccountGuardRecord>> {
        if !self.sends_account_guard_to(peer_x25519)? {
            return Ok(None);
        }
        let updated_at = totp_guard_updated_at(&self.conn)?;
        if updated_at == 0 {
            return Ok(None);
        }
        let secret = self.totp_guard_secret()?.map(|(secret, _)| secret);
        let plain = secret.as_ref().map(|s| s.as_bytes()).unwrap_or_default();
        let sealed = seal_for(peer_x25519, ACCOUNT_GUARD_CONTEXT, plain)?;
        let mut record = AccountGuardRecord {
            recipient_x25519: *peer_x25519,
            updated_at,
            enabled: secret.is_some(),
            ephemeral_pub: sealed.ephemeral_pub,
            nonce: sealed.nonce,
            ciphertext: sealed.ciphertext,
            signer_ed25519: self.actor()?,
            signature: [0; 64],
        };
        record.signature = self.sign_bytes(&account_guard_message(&record))?;
        Ok(Some(record))
    }

    /// Unknown is not a new account. An older phone may still belong to a
    /// personal vault signed by another device even without an own_device row.
    /// This hint can block creation, never authorize sync or disclosure.
    pub fn can_start_account_totp(&self) -> Result<bool> {
        if self.has_account_totp()?.is_some() {
            return Ok(false);
        }
        // A dated removal is an explicit Emergency Kit reset (or its signed
        // replica). An unanswered sync never writes this tombstone.
        if self.account_guard_updated_at()? > 0 {
            return Ok(true);
        }
        if self.other_own_device_count()? != 0 {
            return Ok(false);
        }
        Ok(!self.conn.query_row(
            "SELECT EXISTS (
                SELECT 1 FROM members me JOIN vaults v ON v.id = me.vault_id
                WHERE v.kind = 'personal' AND me.removed = 0 AND me.ed25519_pub = ?1
                  AND me.signer_ed25519 != ?1
            )",
            params![self.actor()?.as_slice()],
            |row| row.get::<_, bool>(0),
        )?)
    }

    /// Legacy pairing predates own_device. A shared vault, a display name or a peer
    /// address alone is never evidence that this is the user's other device.
    pub fn legacy_guard_source(&self, source: &IdentityPublic) -> Result<bool> {
        if self.account_guard_updated_at()? != 0 || self.other_own_device_count()? != 0
            || self.has_account_totp()?.is_some() || self.actor()? == source.ed25519
        {
            return Ok(false);
        }
        Ok(self.conn.query_row(
            "SELECT EXISTS (
                SELECT 1 FROM members me JOIN vaults v ON v.id = me.vault_id
                JOIN members mac ON mac.vault_id = me.vault_id
                WHERE v.kind = 'personal' AND me.removed = 0 AND mac.removed = 0
                  AND me.role IN ('owner','admin') AND mac.role IN ('owner','admin')
                  AND me.ed25519_pub = ?1 AND me.signer_ed25519 = ?2
                  AND mac.ed25519_pub = ?2 AND mac.x25519_pub = ?3
            )",
            params![self.actor()?.as_slice(), source.ed25519.as_slice(), source.x25519.as_slice()],
            |row| row.get(0),
        )?)
    }

    /// Check a sealed response before prompting for a time-sensitive code.
    pub fn validate_legacy_guard(
        &self,
        source: &IdentityPublic,
        record: &AccountGuardRecord,
    ) -> Result<()> {
        self.legacy_guard_secret(source, record).map(drop)
    }

    fn legacy_guard_secret(
        &self,
        source: &IdentityPublic,
        record: &AccountGuardRecord,
    ) -> Result<Zeroizing<String>> {
        if self.device_tag.is_none() || !record.enabled || record.signer_ed25519 != source.ed25519
            || record.recipient_x25519 != self.x25519()? || !self.legacy_guard_source(source)?
        {
            return Err(Error::Corrupt);
        }
        let Some(Some(secret)) = self.open_account_guard(record)? else {
            return Err(Error::Corrupt);
        };
        Ok(secret)
    }

    /// Recheck trust and require the existing authenticator before installing anything.
    pub fn recover_legacy_guard(
        &mut self,
        source: &IdentityPublic,
        record: &AccountGuardRecord,
        code: &str,
    ) -> Result<bool> {
        let secret = self.legacy_guard_secret(source, record)?;
        let Some(step) = crate::totp::verify_totp_code(&secret, code, self.now() / 1000, None)? else {
            return Ok(false);
        };
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        let write = (|| -> Result<()> {
            if !self.legacy_guard_source(source)? {
                return Err(Error::Corrupt);
            }
            self.install_verified_totp(&secret, record.updated_at, step)?;
            self.mark_own_device(source, false)?;
            self.conn.execute_batch("COMMIT")?;
            Ok(())
        })();
        if let Err(error) = write {
            self.conn.execute_batch("ROLLBACK")?;
            return Err(error);
        }
        Ok(true)
    }

    /// None means stale, Some(None) is a signed removal.
    fn open_account_guard(
        &self,
        record: &AccountGuardRecord,
    ) -> Result<Option<Option<Zeroizing<String>>>> {
        verify(
            &record.signer_ed25519,
            &account_guard_message(record),
            &record.signature,
        )?;
        // A clock far ahead would pin this state on every device: such a record waits.
        if record.updated_at <= totp_guard_updated_at(&self.conn)?
            || record.updated_at > self.now().saturating_add(ACCOUNT_GUARD_CLOCK_SKEW_MS)
        {
            return Ok(None);
        }
        let mut seed = [0u8; 32];
        seed.copy_from_slice(&self.unlocked()?.exchange_seed[..]);
        let exchange = x25519_dalek::StaticSecret::from(seed);
        seed.zeroize();
        let plain = Zeroizing::new(open_sealed(
            &exchange,
            ACCOUNT_GUARD_CONTEXT,
            &Sealed {
                ephemeral_pub: record.ephemeral_pub,
                nonce: record.nonce,
                ciphertext: record.ciphertext.clone(),
            },
        )?);
        if record.enabled {
            let secret = Zeroizing::new(
                String::from_utf8(plain.to_vec()).map_err(|_| Error::Corrupt)?,
            );
            if secret.is_empty()
                || !secret.chars().all(|ch| ch.is_ascii_uppercase() || ('2'..='7').contains(&ch))
            {
                return Err(Error::Corrupt);
            }
            Ok(Some(Some(secret)))
        } else {
            Ok(Some(None))
        }
    }

    /// Takes the account's two-factor state from another of this person's devices when it is
    /// newer than this device's. Returns whether it changed anything.
    pub fn apply_account_guard(&mut self, record: &AccountGuardRecord) -> Result<bool> {
        if record.recipient_x25519 != self.x25519()?
            || record.signer_ed25519 == self.actor()?
            || !self.accepts_account_guard_from(&record.signer_ed25519)?
        {
            return Ok(false);
        }
        let Some(secret) = self.open_account_guard(record)? else {
            return Ok(false);
        };
        if let Some(secret) = secret {
            let last_step = self
                .totp_guard_secret()?
                .map(|(_, step)| step)
                .unwrap_or_default();
            self.store_totp_guard(&secret, record.updated_at, last_step)?;
        } else {
            ensure_totp_guard(&self.conn)?;
            self.conn.execute("DELETE FROM totp_guard WHERE id = 1", [])?;
        }
        set_totp_guard_updated_at(&self.conn, record.updated_at)?;
        Ok(true)
    }

    pub fn record_activity(
        &self,
        kind: &str,
        title: &str,
        detail: &str,
        item_id: Option<uuid::Uuid>,
        vault_id: Option<uuid::Uuid>,
    ) -> Result<()> {
        self.record_activity_at(self.now(), kind, title, detail, item_id, vault_id)
    }

    // Local to this store, never part of a sync event. Separate associated data
    // prevents substitution of an activity record for a Watchtower result.
    fn watchtower_key(&self) -> Result<Zeroizing<[u8; 32]>> {
        let unlocked = self.unlocked()?;
        let mut identity = Zeroizing::new([0u8; 64]);
        identity[..32].copy_from_slice(&*unlocked.signing_seed);
        identity[32..].copy_from_slice(&*unlocked.exchange_seed);
        let key = Zeroizing::new(derive_activity_log_key(&identity)?);
        self.conn.execute(
            "CREATE TABLE IF NOT EXISTS watchtower_local (
                id INTEGER PRIMARY KEY CHECK(id = 1), sealed BLOB NOT NULL
            )", [],
        )?;
        Ok(key)
    }

    /// Encrypted check times, entry revisions and alert states. No passwords or hashes.
    pub fn watchtower_state(&self) -> Result<Option<Vec<u8>>> {
        let key = self.watchtower_key()?;
        let row: Option<Vec<u8>> = self.conn.query_row(
            "SELECT sealed FROM watchtower_local WHERE id = 1", [], |row| row.get(0),
        ).optional()?;
        row.map(|bytes| crate::open_local(&key, b"localvault-watchtower-v1", &bytes)).transpose()
    }

    pub fn save_watchtower_state(&self, bytes: &[u8]) -> Result<()> {
        let key = self.watchtower_key()?;
        let sealed = crate::seal_local(&key, b"localvault-watchtower-v1", bytes)?;
        self.conn.execute(
            "INSERT OR REPLACE INTO watchtower_local (id, sealed) VALUES (1, ?1)", params![sealed],
        )?;
        Ok(())
    }

    pub fn clear_activity(&self) -> Result<()> {
        let _ = self.unlocked()?;
        ensure_activity_and_alerts_tables(&self.conn)?;
        self.conn.execute("DELETE FROM activity_log", [])?;
        Ok(())
    }

    pub fn dismiss_alert(&self, alert_key: &str) -> Result<()> {
        let _ = self.unlocked()?;
        let clean = alert_key.trim();
        if clean.is_empty() {
            return Ok(());
        }
        ensure_activity_and_alerts_tables(&self.conn)?;
        self.conn.execute(
            "INSERT OR REPLACE INTO dismissed_alerts (alert_key, dismissed_at) VALUES (?1, ?2)",
            params![clean, self.now() as i64],
        )?;
        Ok(())
    }

    pub fn restore_alert(&self, alert_key: &str) -> Result<()> {
        let _ = self.unlocked()?;
        ensure_activity_and_alerts_tables(&self.conn)?;
        self.conn.execute(
            "DELETE FROM dismissed_alerts WHERE alert_key = ?1",
            params![alert_key.trim()],
        )?;
        Ok(())
    }

    pub fn restore_all_alerts(&self) -> Result<()> {
        let _ = self.unlocked()?;
        ensure_activity_and_alerts_tables(&self.conn)?;
        self.conn.execute("DELETE FROM dismissed_alerts", [])?;
        Ok(())
    }

    pub fn list_dismissed_alerts(&self) -> Result<Vec<String>> {
        let _ = self.unlocked()?;
        ensure_activity_and_alerts_tables(&self.conn)?;
        let mut stmt = self
            .conn
            .prepare("SELECT alert_key FROM dismissed_alerts ORDER BY dismissed_at DESC")?;
        let keys = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(keys)
    }

    /// Keeps the security score of a day, one value per day: the last one written wins. Kept on
    /// this device only, like the activity log.
    pub fn record_security_score(&self, day: u64, score: u32) -> Result<()> {
        let _ = self.unlocked()?;
        ensure_score_history(&self.conn)?;
        self.conn.execute(
            "INSERT OR REPLACE INTO score_history (day, score) VALUES (?1, ?2)",
            params![day as i64, score],
        )?;
        Ok(())
    }

    /// The last `limit` days a score was kept for, oldest first, as (day, score).
    pub fn security_score_history(&self, limit: usize) -> Result<Vec<(u64, u32)>> {
        let _ = self.unlocked()?;
        ensure_score_history(&self.conn)?;
        let mut stmt = self
            .conn
            .prepare("SELECT day, score FROM score_history ORDER BY day DESC LIMIT ?1")?;
        let mut days = stmt
            .query_map(params![limit as i64], |r| Ok((r.get::<_, i64>(0)? as u64, r.get::<_, u32>(1)?)))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        days.reverse();
        Ok(days)
    }

    pub fn has_recovery_code_on_disk(path: &Path) -> bool {
        if !path.is_file() {
            return false;
        }
        let Ok(conn) = open_conn(path, false) else {
            return false;
        };
        let Ok(exists) = conn
            .query_row(
                "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'recovery_slot'",
                [],
                |_| Ok(true),
            )
            .optional()
        else {
            return false;
        };
        if exists != Some(true) {
            return false;
        }
        conn.query_row("SELECT 1 FROM recovery_slot WHERE id = 1", [], |_| Ok(true))
            .optional()
            .ok()
            .flatten()
            .unwrap_or(false)
    }

    pub fn recover_with_code(
        path: &Path,
        recovery_code: &str,
        new_master_password: &str,
    ) -> Result<Self> {
        Self::recover_with_authenticator(path, recovery_code, new_master_password, None)
    }

    /// The desktop preserves the enrolled authenticator. A failed proof
    /// rolls back the password change and preserves the previous authenticator.
    pub fn recover_with_authenticator(
        path: &Path,
        recovery_code: &str,
        new_master_password: &str,
        proof: Option<(&str, &str)>,
    ) -> Result<Self> {
        if new_master_password.chars().count() < 8 {
            return Err(Error::Message(
                "le nouveau mot de passe doit contenir au moins 8 caractères".into(),
            ));
        }
        let conn = open_conn(path, false)?;
        ensure_labels(&conn)?;
        ensure_transfers(&conn)?;
        ensure_recovery_slot(&conn)?;
        let slot: Option<(Vec<u8>, Vec<u8>)> = conn
            .query_row(
                "SELECT nonce, identity_ct FROM recovery_slot WHERE id = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let (rec_nonce, rec_ct) =
            slot.ok_or_else(|| Error::Message("aucun code de récupération configuré".into()))?;
        let mut raw = decode_recovery_code(recovery_code)?;
        let mut rec_key = derive_recovery_key(&raw)?;
        raw.zeroize();
        let rec_nonce_bytes = as_array::<24>(rec_nonce)?;
        let mut plain = aead_decrypt(
            &rec_key,
            &rec_nonce_bytes,
            b"localvault-recovery-identity-v1",
            &rec_ct,
        )
        .map_err(|_| Error::BadPassword)?;
        zeroize_key(&mut rec_key);
        if plain.len() != 64 {
            plain.zeroize();
            return Err(Error::Corrupt);
        }

        let (kdf, hlc_ts, hlc_counter): (KdfParams, u64, u32) = conn.query_row(
            "SELECT memory_kib, iterations, parallelism, hlc_ts, hlc_counter FROM meta WHERE id = 1",
            [],
            |row| {
                Ok((
                    KdfParams {
                        memory_kib: row.get(0)?,
                        iterations: row.get(1)?,
                        parallelism: row.get(2)?,
                    },
                    get_u64(row, 3)?,
                    row.get(4)?,
                ))
            },
        )?;
        let mut salt = random_bytes::<16>()?;
        let mut kek = kdf.derive(new_master_password, &salt)?;
        let new_nonce = random_bytes::<24>()?;
        let new_ct = aead_encrypt(&kek, &new_nonce, b"localvault-identity-v1", &plain);
        zeroize_key(&mut kek);
        let new_ct = new_ct?;
        conn.execute_batch("BEGIN IMMEDIATE")?;
        conn.execute(
            "UPDATE meta SET salt = ?1, identity_nonce = ?2, identity_ct = ?3 WHERE id = 1",
            params![salt.as_slice(), new_nonce.as_slice(), new_ct],
        )?;
        salt.zeroize();
        if proof.is_none() {
            ensure_totp_guard(&conn)?;
            conn.execute("DELETE FROM totp_guard WHERE id = 1", [])?;
            let reset_at = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|_| Error::Corrupt)?.as_millis() as u64;
            set_totp_guard_updated_at(&conn, reset_at)?;
        }

        let mut signing_seed = [0u8; 32];
        let mut exchange_seed = [0u8; 32];
        signing_seed.copy_from_slice(&plain[..32]);
        exchange_seed.copy_from_slice(&plain[32..]);
        plain.zeroize();
        let signing = ed25519_dalek::SigningKey::from_bytes(&signing_seed);
        let exchange = x25519_dalek::StaticSecret::from(exchange_seed);
        let actor = ed25519_public(&signing);
        let x25519 = x25519_public(&exchange);
        let mut store = Self {
            conn,
            device_tag: None,
            app: None,
            origin: None,
            unlocked: Some(Unlocked {
                domains: Default::default(),
                signing_seed: Zeroizing::new(signing_seed),
                exchange_seed: Zeroizing::new(exchange.to_bytes()),
                actor,
                x25519,
                deks: HashMap::new(),
            }),
            kdf,
            time_override: None,
            activity_days: 0,
            hlc_ts,
            hlc_counter,
        };
        exchange_seed.zeroize();
        if let Some((device, code)) = proof {
            ensure_device_trust(&store.conn)?;
            store.conn.execute("DELETE FROM device_trust", [])?;
            store.set_device_id(device)?;
            if !store.confirm_device_with_totp(code)? {
                return Err(Error::Totp("code 2FA incorrect ou expiré".into()));
            }
        }
        store.conn.execute_batch("COMMIT")?;
        store.observe_own_history()?;
        store.refresh_deks()?;
        store.protect_created_vaults()?;
        store.reconcile_full_access();
        Ok(store)
    }

    pub fn identity(&self) -> Result<IdentityPublic> {
        let unlocked = self.unlocked()?;
        Ok(IdentityPublic {
            ed25519: unlocked.actor,
            x25519: unlocked.x25519,
        })
    }

    pub fn sign_endpoint(&self, device_name: &str, endpoint_id: &str) -> Result<[u8; 64]> {
        let identity = self.identity()?;
        self.sign_bytes(&crate::model::endpoint_message(
            device_name,
            endpoint_id,
            &identity.x25519,
            &identity.ed25519,
        ))
    }

    pub fn create_vault(&mut self, name: &str, kind: VaultKind) -> Result<uuid::Uuid> {
        // Do not let client-supplied kinds opt manual creation out of company policy.
        if kind == VaultKind::Imported {
            return Err(Error::AccessDenied);
        }
        self.create_vault_inner(name, kind)
    }

    fn create_vault_inner(&mut self, name: &str, kind: VaultKind) -> Result<uuid::Uuid> {
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::Message("nom de coffre vide".into()));
        }
        if kind == VaultKind::Personal
            && self
                .member_vaults()?
                .iter()
                .any(|vault| vault.kind == VaultKind::Personal)
        {
            return Err(Error::Message("un coffre Personnel existe déjà".into()));
        }
        let owners = if kind == VaultKind::Shared { self.company_roster()? } else { Vec::new() };
        let actor = self.actor()?;
        let x25519 = self.x25519()?;
        let id = random_uuid();
        let dek = random_bytes::<32>()?;
        let version = 1u32;
        let record = self.sign_vault(VaultRecord {
            id,
            kind,
            name: name.to_string(),
            key_version: version,
            creator_ed25519: actor,
            signer_ed25519: actor,
            signature: [0; 64],
        })?;
        let own_keys = self.own_devices()?;
        let mut member = MemberRecord {
            vault_id: id,
            x25519,
            ed25519: actor,
            role: if kind == VaultKind::Personal {
                Role::Owner
            } else if !owners.is_empty() && !owners.iter().any(|m| own_keys.contains(&m.ed25519)) {
                Role::CoOwner
            } else {
                Role::Admin
            },
            removed: false,
            removal_ts: 0,
            removal_counter: 0,
            signer_ed25519: actor,
            signature: [0; 64],
        };
        self.stamp_member(&mut member)?;
        let member = self.sign_member(member)?;
        let wrapped = self.sign_wrap(id, version, x25519, &dek)?;
        let mut grants = self.company_grants(id, version, &dek, &owners)?;
        if kind == VaultKind::Imported {
            // Commit the owner, linked devices and wraps together, before the first item.
            for device in self.linked_import_devices()? {
                let mut linked = MemberRecord {
                    x25519: device.x25519,
                    ed25519: device.ed25519,
                    role: Role::Admin,
                    ..member.clone()
                };
                self.stamp_member(&mut linked)?;
                grants.push((
                    self.sign_member(linked)?,
                    self.sign_wrap(id, version, device.x25519, &dek)?,
                    None,
                ));
            }
        }
        let tx = self.conn.transaction()?;
        insert_vault(&tx, &record)?;
        for (person, key, label) in grants {
            insert_member(&tx, &person)?;
            insert_wrap(&tx, &key)?;
            if let Some(label) = label { insert_label(&tx, &label)?; }
        }
        insert_member(&tx, &member)?;
        insert_wrap(&tx, &wrapped)?;
        tx.commit()?;
        self.cache_dek(id, version, dek);
        if kind == VaultKind::Shared {
            self.reconcile_full_access();
        }
        Ok(id)
    }

    pub fn ensure_personal_vault(&mut self) -> Result<uuid::Uuid> {
        if let Some(personal) = self
            .member_vaults()?
            .into_iter()
            .find(|vault| vault.kind == VaultKind::Personal)
        {
            return Ok(personal.id);
        }
        self.create_vault("Personnel", VaultKind::Personal)
    }

    pub fn delete_vault(&mut self, vault_id: uuid::Uuid) -> Result<()> {
        self.require_manager(vault_id)?;
        let vault = self.vault_record(vault_id)?;
        if vault.kind == VaultKind::Personal {
            return Err(Error::Message(
                "le coffre Personnel ne peut pas être supprimé".into(),
            ));
        }
        let active = self.active_members(vault_id)?;
        if active.len() > 1 {
            return Err(Error::Message(
                "retirez d'abord les autres membres avant de supprimer ce coffre".into(),
            ));
        }
        let actor = self.actor()?;
        let self_member = self
            .member_record(vault_id, &actor)?
            .ok_or(Error::MemberNotFound)?;
        let version = self.vault_version(vault_id)?;
        let dek = self.copy_dek(vault_id, version)?;
        let mut ts = self.hlc_ts;
        let mut counter = self.hlc_counter;
        let mut delete_ops = Vec::new();
        for row in self.raw_items(vault_id)? {
            if row.deleted {
                continue;
            }
            let mut item = self.decrypt_row(&row)?;
            item.deleted = true;
            item.updated = Hlc::tick(&mut ts, &mut counter, self.now(), actor);
            item.key_version = version;
            let payload = seal_item(&dek, &item, Stamp::new(ItemOrigin::System, ItemAction::Rekeyed))?;
            delete_ops.push(self.sign_op(&item, payload)?);
        }
        let removal = Hlc::tick(&mut ts, &mut counter, self.now(), actor);
        let mut removed = self_member;
        removed.removed = true;
        removed.removal_ts = removal.ts;
        removed.removal_counter = removal.counter;
        removed.signer_ed25519 = actor;
        let removed = self.sign_member(removed)?;

        let tx = self.conn.transaction()?;
        for op in &delete_ops {
            insert_op(&tx, op)?;
            force_item(&tx, op)?;
        }
        insert_member(&tx, &removed)?;
        write_clock(&tx, ts, counter)?;
        tx.commit()?;
        self.hlc_ts = ts;
        self.hlc_counter = counter;
        if let Some(unlocked) = self.unlocked.as_mut() {
            unlocked.deks.retain(|(vid, _), _| *vid != vault_id);
        }
        Ok(())
    }

    /// The vaults this device may open in its app.
    pub fn list_vaults(&self) -> Result<Vec<VaultInfo>> {
        let mut open = Vec::new();
        for vault in self.member_vaults()? {
            if self.app_may_open(&vault)? {
                open.push(vault);
            }
        }
        Ok(open)
    }

    /// Declares the app this store is opened in, so vaults closed to it stay locked.
    pub fn set_app(&mut self, app: AppKind) {
        self.app = Some(app);
    }

    /// Whether `app` may open the vault. On the desktop app its managers always may, so they can
    /// change the rule back.
    pub fn vault_open_to(&self, vault_id: uuid::Uuid, app: AppKind) -> Result<bool> {
        let access = self.vault_access(vault_id)?;
        if access.allows(app) {
            return Ok(true);
        }
        Ok(app == AppKind::Desktop && self.can_manage(vault_id)?)
    }

    /// What AI agents may do in the vault, whoever runs them.
    pub fn agent_access(&self, vault_id: uuid::Uuid) -> Result<AgentAccess> {
        Ok(self.vault_access(vault_id)?.agents)
    }

    fn vault_access(&self, vault_id: uuid::Uuid) -> Result<VaultAccess> {
        Ok(self
            .vault_details_for(vault_id)?
            .map(|details| details.access)
            .unwrap_or_default())
    }

    fn app_may_open(&self, vault: &VaultInfo) -> Result<bool> {
        match self.app {
            None => Ok(true),
            Some(app) if vault.access.allows(app) => Ok(true),
            Some(app) => Ok(app == AppKind::Desktop && self.can_manage(vault.id)?),
        }
    }

    fn require_open(&self, vault_id: uuid::Uuid) -> Result<()> {
        match self.app {
            Some(app) if !self.vault_open_to(vault_id, app)? => Err(Error::Message(
                "ce coffre est fermé à cette application par la personne qui le gère".into(),
            )),
            _ => Ok(()),
        }
    }

    /// Every vault this device is a member of, whatever app it is opened in.
    pub fn member_vaults(&self) -> Result<Vec<VaultInfo>> {
        let actor = self.actor()?;
        ensure_vault_details(&self.conn)?;
        let mut stmt = self.conn.prepare(
            "SELECT v.id, v.kind, COALESCE(d.name, v.name), v.key_version, m.role,
                    COALESCE(d.icon, ''), COALESCE(d.description, ''),
                    COALESCE(d.open_desktop, 1), COALESCE(d.open_mobile, 1),
                    COALESCE(d.open_browser, 1), COALESCE(d.open_cli, 1),
                    COALESCE(d.agents, 'write')
             FROM vaults v
             JOIN members m ON m.vault_id = v.id
             LEFT JOIN vault_details d ON d.vault_id = v.id
             WHERE m.ed25519_pub = ?1 AND m.removed = 0
             ORDER BY CASE WHEN v.kind = 'personal' THEN 0 ELSE 1 END, COALESCE(d.name, v.name)",
        )?;
        let rows = stmt.query_map(params![actor.as_slice()], |row| {
            Ok((
                uuid_of(row.get(0)?).map_err(sql_err)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, u32>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
                access_from_row(row, 7)?,
            ))
        })?;
        let mut vaults = Vec::new();
        for row in rows {
            let (id, kind, name, key_version, role, icon, description, access) = row?;
            vaults.push(VaultInfo {
                id,
                kind: VaultKind::parse(&kind).ok_or(Error::Corrupt)?,
                name,
                key_version,
                role: Role::parse(&role).ok_or(Error::Corrupt)?,
                icon,
                description,
                access,
            });
        }
        Ok(vaults)
    }

    pub fn vault_ids(&self) -> Result<Vec<uuid::Uuid>> {
        Ok(self
            .member_vaults()?
            .into_iter()
            .map(|vault| vault.id)
            .collect())
    }

    pub fn vaults_for_member(&self, x25519: &[u8; 32]) -> Result<Vec<uuid::Uuid>> {
        self.vaults_for_sync(x25519, true)
    }

    /// Keep sending revocations, but never send an unknown signed vault kind to an old peer.
    pub fn vaults_for_sync(&self, x25519: &[u8; 32], supports_imported: bool) -> Result<Vec<uuid::Uuid>> {
        let mut stmt = self.conn.prepare(
            "SELECT m.vault_id FROM members m JOIN vaults v ON m.vault_id = v.id
             WHERE m.x25519_pub = ?1 AND (?2 OR v.kind != ?3)",
        )?;
        let rows = stmt.query_map(
            params![x25519.as_slice(), supports_imported, VaultKind::Imported.as_str()],
            |row| row.get::<_, Vec<u8>>(0),
        )?;
        let mut ids = Vec::new();
        for row in rows {
            ids.push(uuid_of(row?)?);
        }
        Ok(ids)
    }

    pub fn invite(
        &mut self,
        vault_id: uuid::Uuid,
        member: &IdentityPublic,
        role: Role,
    ) -> Result<()> {
        self.require_manager(vault_id)?;
        let vault = self.vault_record(vault_id)?;
        if vault.kind == VaultKind::Personal {
            return Err(Error::Message(
                "le coffre Personnel ne peut pas être partagé".into(),
            ));
        }
        let protected = self.is_protected(vault_id)?;
        if role == Role::Admin && !protected {
            return Err(Error::Message(
                "seul un coffre protégé a un propriétaire".into(),
            ));
        }
        if role == Role::Owner && protected {
            return Err(Error::Message(
                "dans un coffre protégé, invitez un administrateur ou un rôle limité".into(),
            ));
        }
        self.require_rank(vault_id, None, role)?;
        self.invite_unchecked(vault_id, member, role)
    }

    /// Whether this device may invite someone into the vault with this role, checked before
    /// an invitation file is made (the invitation itself runs `invite` once accepted).
    pub fn check_invite(&self, vault_id: uuid::Uuid, role: Role) -> Result<()> {
        self.require_manager(vault_id)?;
        if self.vault_record(vault_id)?.kind == VaultKind::Personal {
            return Err(Error::Message(
                "le coffre Personnel ne peut pas être partagé".into(),
            ));
        }
        let protected = self.is_protected(vault_id)?;
        if role == Role::Owner && protected {
            return Err(Error::Message(
                "dans un coffre protégé, invitez un administrateur ou un rôle limité".into(),
            ));
        }
        self.require_rank(vault_id, None, role)
    }

    fn invite_unchecked(
        &mut self,
        vault_id: uuid::Uuid,
        member: &IdentityPublic,
        role: Role,
    ) -> Result<()> {
        let (record, wrapped) = self.prepare_invitation(vault_id, member, role)?;
        let tx = self.conn.transaction()?;
        insert_member(&tx, &record)?;
        insert_wrap(&tx, &wrapped)?;
        tx.commit()?;
        Ok(())
    }

    fn prepare_invitation(
        &mut self,
        vault_id: uuid::Uuid,
        member: &IdentityPublic,
        role: Role,
    ) -> Result<(MemberRecord, WrappedKeyRecord)> {
        self.require_manager(vault_id)?;
        if member.ed25519 == self.actor()? {
            return Err(Error::AlreadyMember);
        }
        let existing = self.member_record(vault_id, &member.ed25519)?;
        if existing.as_ref().is_some_and(|record| !record.removed) {
            return Err(Error::AlreadyMember);
        }
        if self
            .all_members(vault_id)?
            .iter()
            .any(|other| other.x25519 == member.x25519 && other.ed25519 != member.ed25519)
        {
            return Err(Error::Message("carte d'identité déjà utilisée dans ce coffre".into()));
        }
        let version = self.vault_version(vault_id)?;
        let dek = self.copy_dek(vault_id, version)?;
        let mut record = MemberRecord {
            vault_id,
            x25519: member.x25519,
            ed25519: member.ed25519,
            role,
            removed: false,
            removal_ts: 0,
            removal_counter: 0,
            signer_ed25519: self.actor()?,
            signature: [0; 64],
        };
        self.stamp_member(&mut record)?;
        let record = self.sign_member(record)?;
        let wrapped = self.sign_wrap(vault_id, version, member.x25519, &dek)?;
        Ok((record, wrapped))
    }

    /// The exact owned set at issue time. Limited grants never enroll future vaults.
    pub fn grant_shared_selection(
        &mut self,
        ids: &[uuid::Uuid],
        member: &IdentityPublic,
        email: &str,
        role: Role,
    ) -> Result<()> {
        let eligible = self.full_access_vaults()?;
        if ids.is_empty() || !role.is_limited() || self.own_devices()?.contains(&member.ed25519)
            || ids.iter().any(|id| !eligible.contains(id)) || self.has_full_access(&member.ed25519)? {
            return Err(Error::Message("Sélection ou rôle non autorisé. Vérifiez les accès existants.".into()));
        }
        let label = crate::model::member_email(email)
            .ok_or_else(|| Error::Message("Adresse e-mail invalide.".into()))?;
        let mut records = Vec::new();
        for &vault_id in ids {
            self.check_invite(vault_id, role)?;
            if let Some(record) = self.member_record(vault_id, &member.ed25519)? {
                if record.removed || record.role != role || record.x25519 != member.x25519 {
                    return Err(Error::Message("Un accès a changé. Vérifiez les droits avant de réinviter.".into()));
                }
                continue;
            }
            let (record, wrapped) = self.prepare_invitation(vault_id, member, role)?;
            let mut name = MemberLabel {
                vault_id, ed25519: member.ed25519, label: label.clone(),
                signer_ed25519: self.actor()?, signature: [0; 64],
            };
            name.signature = self.sign_bytes(&label_message(&name))?;
            records.push((record, wrapped, name));
        }
        ensure_labels(&self.conn)?;
        let tx = self.conn.transaction()?;
        for (record, wrapped, name) in records {
            insert_member(&tx, &record)?;
            insert_wrap(&tx, &wrapped)?;
            insert_label(&tx, &name)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Enrolls another device belonging to the same user as an Owner on every
    /// vault owned by this store, skipping vaults where the device is already
    /// an active member.
    pub fn enroll_own_device(&mut self, device: &IdentityPublic) -> Result<usize> {
        let actor = self.actor()?;
        if device.ed25519 == actor {
            return Ok(0);
        }
        let owned_ids: Vec<uuid::Uuid> = self
            .member_vaults()?
            .into_iter()
            .filter(|vault| vault.role.is_owner())
            .map(|vault| vault.id)
            .collect();
        let mut enrolled = 0usize;
        for vault_id in owned_ids {
            // In a protected vault only an administrator adds devices, and they join as one.
            if !self.can_manage(vault_id)? {
                continue;
            }
            let active = self
                .member_record(vault_id, &device.ed25519)?
                .filter(|record| !record.removed);
            if let Some(record) = active {
                // The owner's own device always shares the owner's role.
                if self.is_protected(vault_id)? && !record.role.is_principal() {
                    let mut record = record;
                    record.role = Role::Admin;
                    record.signer_ed25519 = actor;
                    self.stamp_member(&mut record)?;
                    let record = self.sign_member(record)?;
                    let tx = self.conn.transaction()?;
                    insert_member(&tx, &record)?;
                    tx.commit()?;
                    enrolled += 1;
                }
                continue;
            }
            let role = if self.is_protected(vault_id)? {
                Role::Admin
            } else {
                Role::Owner
            };
            self.invite_unchecked(vault_id, device, role)?;
            enrolled += 1;
        }
        Ok(enrolled)
    }

    pub fn revoke(&mut self, vault_id: uuid::Uuid, member_ed25519: &[u8; 32]) -> Result<()> {
        self.require_manager(vault_id)?;
        let member = self
            .member_record(vault_id, member_ed25519)?
            .ok_or(Error::MemberNotFound)?;
        if member.removed {
            return Err(Error::MemberNotFound);
        }
        if member.role == Role::CoOwner
            || (member.role == Role::Admin && self.has_coowners(vault_id)? && !self.is_own_device(member_ed25519)?)
        {
            return Err(owner_untouchable());
        }
        let owners = self.owner_count(vault_id)?;
        if member.role.is_owner() && owners <= 1 {
            return Err(Error::LastOwner);
        }
        if member.role == Role::Admin && self.admin_count(vault_id)? <= 1 {
            return Err(last_admin());
        }
        // The owner's devices are the owner: only the owner removes one of them (a lost device).
        if member.role == Role::Admin && !self.role_of(vault_id)?.is_principal() {
            return Err(owner_untouchable());
        }
        if self.is_protected(vault_id)? && self.role_of(vault_id)? == Role::Manager {
            let leaving = *member_ed25519 == self.actor()?;
            if !member.role.is_limited() && !leaving {
                return Err(below_only());
            }
            // An administrator never changes the key: the owner's devices renew it as soon as
            // they see the removal.
            let mut record = member;
            record.removed = true;
            record.signer_ed25519 = self.actor()?;
            self.stamp_member(&mut record)?;
            let record = self.sign_member(record)?;
            let tx = self.conn.transaction()?;
            insert_member(&tx, &record)?;
            tx.commit()?;
            return Ok(());
        }
        self.remove_and_rotate(vault_id, &[*member_ed25519], None, None)?;
        // Taken out of one vault, the person no longer has them all.
        self.withdraw_full_access(member_ed25519)
    }

    /// Removes members and rotates the vault key so they cannot read later changes. `promoted`
    /// and `transfer` are written in the same transaction (a vault hand-over). Items are resealed
    /// before the removals are stamped, so a member that removes itself still signs valid items.
    fn remove_and_rotate(
        &mut self,
        vault_id: uuid::Uuid,
        leaving: &[[u8; 32]],
        promoted: Option<MemberRecord>,
        transfer: Option<TransferRecord>,
    ) -> Result<()> {
        let items = self.raw_items(vault_id)?;
        let mut plaintext = Vec::with_capacity(items.len());
        for row in &items {
            plaintext.push(self.decrypt_row_for_rotation(row)?);
        }
        let mut ts = self.hlc_ts;
        let mut counter = self.hlc_counter;
        let actor = self.actor()?;
        let new_version = self.vault_version(vault_id)? + 1;
        let new_dek = random_bytes::<32>()?;
        let mut ops = Vec::new();
        for mut item in plaintext {
            item.key_version = new_version;
            item.updated = Hlc::tick(&mut ts, &mut counter, self.now(), actor);
            let payload = seal_item(&new_dek, &item, Stamp::new(ItemOrigin::System, ItemAction::Rekeyed))?;
            ops.push(self.sign_op(&item, payload)?);
        }
        let mut removals = Vec::new();
        for key in leaving {
            let member = self
                .member_record(vault_id, key)?
                .filter(|member| !member.removed)
                .ok_or(Error::MemberNotFound)?;
            let removal = Hlc::tick(&mut ts, &mut counter, self.now(), actor);
            let mut removed = member;
            removed.removed = true;
            removed.removal_ts = removal.ts;
            removed.removal_counter = removal.counter;
            removed.signer_ed25519 = actor;
            removals.push(self.sign_member(removed)?);
        }
        let mut vault = self.vault_record(vault_id)?;
        vault.key_version = new_version;
        vault.signer_ed25519 = actor;
        let vault = self.sign_vault(vault)?;
        let active = self.active_members(vault_id)?;
        let mut wraps = Vec::new();
        for person in active
            .iter()
            .filter(|person| !leaving.contains(&person.ed25519))
        {
            wraps.push(self.sign_wrap(vault_id, new_version, person.x25519, &new_dek)?);
        }
        let tx = self.conn.transaction()?;
        if let Some(promoted) = &promoted {
            insert_member(&tx, promoted)?;
        }
        for removed in &removals {
            insert_member(&tx, removed)?;
        }
        insert_vault(&tx, &vault)?;
        for wrapped in &wraps {
            insert_wrap(&tx, wrapped)?;
        }
        for op in &ops {
            insert_op(&tx, op)?;
            force_item(&tx, op)?;
        }
        if let Some(transfer) = &transfer {
            insert_transfer(&tx, transfer)?;
        }
        write_clock(&tx, ts, counter)?;
        tx.commit()?;
        self.hlc_ts = ts;
        self.hlc_counter = counter;
        if leaving.contains(&actor) {
            let x25519 = self.x25519()?;
            self.conn.execute(
                "DELETE FROM wrapped_keys WHERE vault_id = ?1 AND member_x25519 = ?2",
                params![vault_id.as_bytes().as_slice(), x25519.as_slice()],
            )?;
            if let Some(unlocked) = self.unlocked.as_mut() {
                unlocked.deks.retain(|(vid, _), _| *vid != vault_id);
            }
        } else {
            self.cache_dek(vault_id, new_version, new_dek);
        }
        Ok(())
    }

    /// Revokes a paired device across every vault where this device is an owner,
    /// rotating each vault's DEK so the lost or stolen device cannot read future updates.
    pub fn revoke_device_all_vaults(&mut self, member_ed25519: &[u8; 32]) -> Result<usize> {
        let actor = self.actor()?;
        if *member_ed25519 == actor {
            return Err(Error::LastOwner);
        }
        let vaults = self.member_vaults()?;
        let mut revoked = 0usize;
        for vault in vaults {
            if !vault.role.is_owner() || !self.can_manage(vault.id)? {
                continue;
            }
            let Some(member) = self.member_record(vault.id, member_ed25519)? else {
                continue;
            };
            if member.removed {
                continue;
            }
            self.revoke(vault.id, member_ed25519)?;
            revoked += 1;
        }
        Ok(revoked)
    }

    /// Changes a member's role. Administrators can only be named in a protected vault, and the
    /// last administrator or owner keeps its role.
    pub fn set_member_role(
        &mut self,
        vault_id: uuid::Uuid,
        member_ed25519: &[u8; 32],
        role: Role,
    ) -> Result<()> {
        self.require_manager(vault_id)?;
        if self.vault_record(vault_id)?.kind == VaultKind::Personal {
            return Err(Error::Message(
                "le coffre Personnel ne peut pas être partagé".into(),
            ));
        }
        let member = self
            .member_record(vault_id, member_ed25519)?
            .filter(|member| !member.removed)
            .ok_or(Error::MemberNotFound)?;
        if member.role == role {
            return Ok(());
        }
        let protected = self.is_protected(vault_id)?;
        if role == Role::Admin && !protected {
            return Err(Error::Message(
                "seul un coffre protégé a un propriétaire".into(),
            ));
        }
        if role == Role::Owner && protected {
            return Err(Error::Message(
                "dans un coffre protégé, choisissez administrateur ou un rôle limité".into(),
            ));
        }
        if protected && member.role.is_principal() {
            return Err(owner_untouchable());
        }
        self.require_rank(vault_id, Some(member.role), role)?;
        if member.role == Role::Admin && self.admin_count(vault_id)? <= 1 {
            return Err(last_admin());
        }
        if member.role.is_owner() && !role.is_owner() && self.owner_count(vault_id)? <= 1 {
            return Err(Error::LastOwner);
        }
        let mut record = member;
        record.role = role;
        record.signer_ed25519 = self.actor()?;
        self.stamp_member(&mut record)?;
        let record = self.sign_member(record)?;
        let tx = self.conn.transaction()?;
        insert_member(&tx, &record)?;
        tx.commit()?;
        if role != Role::Manager {
            // Lowered in one vault, the person no longer administers them all.
            self.withdraw_full_access(member_ed25519)?;
        }
        Ok(())
    }

    /// Gives a person every shared vault this device owns, as an administrator: those that
    /// exist now, and each one created or received later (`extend_full_access`). Where the
    /// person already has a limited role, or was removed, they become an administrator. The
    /// Personal vault is never part of it. The list stays on this device.
    pub fn grant_full_access(&mut self, member: &IdentityPublic, label: &str) -> Result<usize> {
        if self.own_devices()?.contains(&member.ed25519) {
            return Err(Error::Message("cet appareil est déjà le vôtre".into()));
        }
        let Some(label) = crate::model::member_email(label) else {
            return Err(Error::Message("adresse email invalide".into()));
        };
        let label = label.as_str();
        let vaults = self.full_access_vaults()?;
        if vaults.is_empty() {
            return Err(no_vault_to_administer());
        }
        ensure_full_access(&self.conn)?;
        self.conn.execute(
            "INSERT INTO full_access (ed25519, x25519, label) VALUES (?1, ?2, ?3)
             ON CONFLICT(ed25519) DO UPDATE SET x25519 = excluded.x25519, label = excluded.label",
            params![member.ed25519.as_slice(), member.x25519.as_slice(), label.trim()],
        )?;
        let mut given = 0usize;
        for vault_id in vaults {
            match self.member_record(vault_id, &member.ed25519)? {
                Some(record) if !record.removed => {
                    if record.role.is_limited() {
                        self.set_member_role(vault_id, &member.ed25519, Role::Manager)?;
                        given += 1;
                    }
                }
                Some(_) => {
                    self.invite(vault_id, member, Role::Manager)?;
                    self.set_member_label(vault_id, &member.ed25519, label)?;
                    given += 1;
                }
                None => {}
            }
        }
        Ok(given + self.extend_full_access()?)
    }

    /// Keeps full access in step with the vaults, after an opening, a sync or a new vault. It
    /// never stands in the way of those: what cannot be done now (a vault whose key has not
    /// arrived yet, for instance) is done at the next opening or sync.
    fn reconcile_full_access(&mut self) {
        let _ = self.reconcile_coowners();
        let _ = self.prune_full_access();
        let _ = self.extend_full_access();
    }

    /// Ends the full access of a person who left one of the owned vaults, was removed from it
    /// or had their role lowered there, from this device or from another one.
    fn prune_full_access(&mut self) -> Result<()> {
        ensure_full_access(&self.conn)?;
        let listed: Vec<[u8; 32]> = {
            let mut stmt = self.conn.prepare("SELECT ed25519 FROM full_access")?;
            let rows = stmt.query_map([], |row| row.get::<_, Vec<u8>>(0))?;
            let mut keys = Vec::new();
            for row in rows {
                keys.push(as_array::<32>(row?)?);
            }
            keys
        };
        if listed.is_empty() {
            return Ok(());
        }
        for vault_id in self.full_access_vaults()? {
            for member in self.all_members(vault_id)? {
                if listed.contains(&member.ed25519) && (member.removed || member.role != Role::Manager) {
                    self.withdraw_full_access(&member.ed25519)?;
                }
            }
        }
        Ok(())
    }

    /// Stops giving this person the vaults made from now on. They keep those they have.
    pub fn withdraw_full_access(&mut self, member_ed25519: &[u8; 32]) -> Result<()> {
        ensure_full_access(&self.conn)?;
        self.conn.execute(
            "DELETE FROM full_access WHERE ed25519 = ?1",
            params![member_ed25519.as_slice()],
        )?;
        Ok(())
    }

    /// Whether this device gives this person every shared vault it owns.
    pub fn has_full_access(&self, member_ed25519: &[u8; 32]) -> Result<bool> {
        ensure_full_access(&self.conn)?;
        Ok(self
            .conn
            .query_row(
                "SELECT 1 FROM full_access WHERE ed25519 = ?1",
                params![member_ed25519.as_slice()],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// The shared vaults this device owns: the ones a person with full access administers.
    pub fn full_access_vaults(&self) -> Result<Vec<uuid::Uuid>> {
        self.scoped_company_vaults()
    }

    /// Adds the people with full access, as administrators, to each shared vault this device
    /// owns where they have never been: a vault just created here, or one made on another of
    /// the owner's devices and just received. A vault they were removed from is left alone,
    /// and so is one that cannot take them now (its key has not arrived yet): the next call
    /// tries again. Does nothing while the store is locked.
    pub fn extend_full_access(&mut self) -> Result<usize> {
        if self.unlocked.is_none() {
            return Ok(0);
        }
        ensure_full_access(&self.conn)?;
        let people: Vec<(IdentityPublic, String)> = {
            let mut stmt = self
                .conn
                .prepare("SELECT ed25519, x25519, label FROM full_access")?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, Vec<u8>>(0)?,
                    row.get::<_, Vec<u8>>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?;
            let mut people = Vec::new();
            for row in rows {
                let (ed25519, x25519, label) = row?;
                people.push((
                    IdentityPublic {
                        ed25519: as_array::<32>(ed25519)?,
                        x25519: as_array::<32>(x25519)?,
                    },
                    label,
                ));
            }
            people
        };
        if people.is_empty() {
            return Ok(0);
        }
        let mut added = 0usize;
        for vault_id in self.full_access_vaults()? {
            let members = self.all_members(vault_id)?;
            for (person, label) in &people {
                if members
                    .iter()
                    .any(|member| member.ed25519 == person.ed25519 || member.x25519 == person.x25519)
                {
                    continue;
                }
                if self.invite(vault_id, person, Role::Manager).is_ok() {
                    // The name is a comfort: the person is in even if it cannot be written.
                    let _ = self.set_member_label(vault_id, &person.ed25519, label);
                    added += 1;
                }
            }
        }
        Ok(added)
    }

    /// True when the vault has a principal administrator: only administrators then sign its
    /// keys and memberships, on every device.
    pub fn is_protected(&self, vault_id: uuid::Uuid) -> Result<bool> {
        Ok(!db_admins(&self.conn, vault_id)?.is_empty())
    }

    /// Whether this device may invite, remove, rename or re-role members of the vault.
    pub fn can_manage(&self, vault_id: uuid::Uuid) -> Result<bool> {
        let role = self.role_of(vault_id)?;
        Ok(if self.is_protected(vault_id)? {
            role.is_principal() || role == Role::Manager
        } else {
            role.is_owner()
        })
    }

    /// True when this device administers at least one protected vault. A device paired to the
    /// account joins every vault it owns as administrator, so showing a pairing code then needs
    /// the same proof as naming an administrator.
    pub fn administers_protected_vault(&self) -> Result<bool> {
        for vault_id in self.vault_ids()? {
            if self.is_protected(vault_id)? && self.role_of(vault_id)?.is_principal() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn require_manager(&self, vault_id: uuid::Uuid) -> Result<()> {
        if !self.can_manage(vault_id)? {
            return Err(Error::AccessDenied);
        }
        Ok(())
    }

    /// Everyone manages only the roles below their own: nobody names an owner (the owner only
    /// changes by a transfer), only the owner names or changes an administrator, and an
    /// administrator only handles the limited roles.
    fn require_rank(&self, vault_id: uuid::Uuid, current: Option<Role>, role: Role) -> Result<()> {
        // Co-ownership always requires the separate, account-wide ceremony.
        if role == Role::CoOwner {
            return Err(Error::AccessDenied);
        }
        if !self.is_protected(vault_id)? {
            if role == Role::Manager {
                return Err(Error::Message(
                    "seul un coffre protégé a des administrateurs".into(),
                ));
            }
            return Ok(());
        }
        if role == Role::Admin {
            return Err(Error::Message(
                "le propriétaire ne se nomme pas : transférez le coffre à un administrateur".into(),
            ));
        }
        if self.role_of(vault_id)? == Role::Manager
            && (!role.is_limited() || current.is_some_and(|role| !role.is_limited()))
        {
            return Err(below_only());
        }
        Ok(())
    }

    /// Whether this member key is this device or another device of the same person.
    pub fn is_own_device(&self, ed25519: &[u8; 32]) -> Result<bool> {
        Ok(self.own_devices()?.contains(ed25519))
    }

    /// This device and the other devices of the same person: those paired with it by QR, and
    /// those this device itself added to a Personal vault. A vault's kind and creator come from
    /// whoever sent it, so only this device's own signature or a pairing proves a device is ours.
    fn own_devices(&self) -> Result<HashSet<[u8; 32]>> {
        let me = self.actor()?;
        ensure_own_devices(&self.conn)?;
        let mut own = HashSet::from([me]);
        let mut stmt = self.conn.prepare(
            "SELECT ed25519 FROM own_device
             UNION
             SELECT m.ed25519_pub FROM members m JOIN vaults v ON v.id = m.vault_id
             WHERE v.kind = ?1 AND m.removed = 0 AND m.signer_ed25519 = ?2",
        )?;
        let rows = stmt.query_map(
            params![VaultKind::Personal.as_str(), me.as_slice()],
            |row| row.get::<_, Vec<u8>>(0),
        )?;
        for row in rows {
            own.insert(as_array::<32>(row?)?);
        }
        Ok(own)
    }

    /// Makes this device, and the same person's other devices, principal administrators of the
    /// shared vaults it created that have none yet. Runs at unlock; returns the vaults protected.
    pub fn protect_created_vaults(&mut self) -> Result<usize> {
        let me = self.actor()?;
        let own = self.own_devices()?;
        let mut grants = Vec::new();
        let mut protected = 0usize;
        for vault in self.member_vaults()? {
            if vault.kind == VaultKind::Personal || vault.role != Role::Owner {
                continue;
            }
            if self.vault_record(vault.id)?.creator_ed25519 != me || self.is_protected(vault.id)? {
                continue;
            }
            for member in self.active_members(vault.id)? {
                if own.contains(&member.ed25519) {
                    let mut record = member;
                    record.role = Role::Admin;
                    record.signer_ed25519 = me;
                    self.stamp_member(&mut record)?;
                    grants.push(self.sign_member(record)?);
                }
            }
            protected += 1;
        }
        if grants.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.transaction()?;
        for grant in &grants {
            insert_member(&tx, grant)?;
        }
        tx.commit()?;
        self.reanchor_admin_records()?;
        Ok(protected)
    }

    /// On the owner's devices, after a sync: hands the current key to members who have none
    /// (someone an administrator invited just before a renewal), and renews the key of a vault
    /// from which an administrator removed someone who still holds it. The owner device with the
    /// smallest key renews at once, the next one an hour later if it has not, and so on, so a
    /// lost device never blocks the renewal and two devices rarely pick two keys for one version.
    fn renew_keys_after_removals(&mut self) -> Result<()> {
        let me = self.actor()?;
        for vault in self.member_vaults()? {
            if !vault.role.is_principal() {
                continue;
            }
            let version = self.vault_version(vault.id)?;
            let Ok(dek) = self.copy_dek(vault.id, version) else {
                continue;
            };
            let unwrapped: Vec<[u8; 32]> = {
                let mut stmt = self.conn.prepare(
                    "SELECT m.x25519_pub FROM members m
                     WHERE m.vault_id = ?1 AND m.removed = 0 AND NOT EXISTS (
                       SELECT 1 FROM wrapped_keys w WHERE w.vault_id = m.vault_id
                         AND w.key_version = ?2 AND w.member_x25519 = m.x25519_pub)",
                )?;
                let rows = stmt.query_map(params![vault.id.as_bytes().as_slice(), version], |row| {
                    row.get::<_, Vec<u8>>(0)
                })?;
                let mut keys = Vec::new();
                for row in rows {
                    keys.push(as_array::<32>(row?)?);
                }
                keys
            };
            if !unwrapped.is_empty() {
                let mut wraps = Vec::new();
                for x25519 in unwrapped {
                    wraps.push(self.sign_wrap(vault.id, version, x25519, &dek)?);
                }
                let tx = self.conn.transaction()?;
                for wrap in &wraps {
                    insert_wrap(&tx, wrap)?;
                }
                tx.commit()?;
            }
            let stale: i64 = self.conn.query_row(
                "SELECT COUNT(*) FROM wrapped_keys w JOIN members m
                   ON m.vault_id = w.vault_id AND m.x25519_pub = w.member_x25519
                 WHERE w.vault_id = ?1 AND w.key_version = ?2 AND m.removed = 1
                   AND NOT EXISTS (SELECT 1 FROM members a WHERE a.vault_id = w.vault_id
                     AND a.x25519_pub = w.member_x25519 AND a.removed = 0)",
                params![vault.id.as_bytes().as_slice(), version],
                |row| row.get(0),
            )?;
            ensure_renewal_watch(&self.conn)?;
            if stale == 0 {
                self.conn.execute(
                    "DELETE FROM key_renewal_watch WHERE vault_id = ?1",
                    params![vault.id.as_bytes().as_slice()],
                )?;
                continue;
            }
            // The owner device with the smallest key renews at once; each other one waits one
            // more hour than the previous, so a lost device never leaves the key unrenewed and
            // two devices never pick two keys for the same version at the same moment.
            let mut admins: Vec<[u8; 32]> = db_admins(&self.conn, vault.id)?.into_iter().collect();
            admins.sort();
            let rank = admins.iter().position(|admin| *admin == me).unwrap_or(admins.len()) as u64;
            let now = self.now();
            let first_seen: u64 = match self
                .conn
                .query_row(
                    "SELECT first_seen_ms FROM key_renewal_watch WHERE vault_id = ?1 AND key_version = ?2",
                    params![vault.id.as_bytes().as_slice(), version],
                    |row| row.get::<_, i64>(0),
                )
                .optional()?
            {
                Some(seen) => u64::try_from(seen).unwrap_or(now),
                None => {
                    self.conn.execute(
                        "INSERT OR REPLACE INTO key_renewal_watch (vault_id, key_version, first_seen_ms)
                         VALUES (?1, ?2, ?3)",
                        params![
                            vault.id.as_bytes().as_slice(),
                            version,
                            i64::try_from(now).unwrap_or(i64::MAX)
                        ],
                    )?;
                    now
                }
            };
            if now.saturating_sub(first_seen) >= rank.saturating_mul(KEY_RENEWAL_RELAY_MS) {
                self.remove_and_rotate(vault.id, &[], None, None)?;
                self.conn.execute(
                    "DELETE FROM key_renewal_watch WHERE vault_id = ?1",
                    params![vault.id.as_bytes().as_slice()],
                )?;
            }
        }
        Ok(())
    }

    /// Re-signs, as this administrator, the records of its protected vaults that someone who is
    /// no longer an administrator signed (a former administrator after a hand-over, an owner
    /// from before the vault was protected), so devices joining later can check all of them.
    fn reanchor_admin_records(&mut self) -> Result<()> {
        let me = self.actor()?;
        let my_x25519 = self.x25519()?;
        let mut members = Vec::new();
        let mut vaults = Vec::new();
        let mut wraps = Vec::new();
        let mut labels = Vec::new();
        let mut details_records = Vec::new();
        for vault in self.member_vaults()? {
            if !vault.role.is_principal() {
                continue;
            }
            let admins = db_admins(&self.conn, vault.id)?;
            for member in self.all_members(vault.id)? {
                let appointment = member.role.is_principal() && !member.removed;
                if !appointment && !admins.contains(&member.signer_ed25519) {
                    let mut record = member;
                    record.signer_ed25519 = me;
                    members.push(self.sign_member(record)?);
                }
            }
            let record = self.vault_record(vault.id)?;
            let resign_vault = !admins.contains(&record.signer_ed25519);
            let version = record.key_version;
            let stale_wraps: Vec<WrappedKeyRecord> = self
                .all_wraps(vault.id)?
                .into_iter()
                .filter(|wrap| {
                    wrap.key_version == version
                        && (!admins.contains(&wrap.signer_ed25519)
                            || (resign_vault && wrap.member_x25519 == my_x25519))
                })
                .collect();
            if resign_vault {
                let mut record = record;
                record.signer_ed25519 = me;
                vaults.push(self.sign_vault(record)?);
            }
            if !stale_wraps.is_empty() {
                let dek = self.copy_dek(vault.id, version)?;
                for wrap in stale_wraps {
                    wraps.push(self.sign_wrap(vault.id, version, wrap.member_x25519, &dek)?);
                }
            }
            if let Some(details) = self.vault_details_for(vault.id)?
                && !admins.contains(&details.signer_ed25519)
            {
                let mut record = details;
                record.signer_ed25519 = me;
                // Later than the record it replaces, so it wins here and on every device.
                record.updated_at = record.updated_at.saturating_add(1);
                record.signature = self.sign_bytes(&vault_details_message(&record))?;
                details_records.push(record);
            }
            for label in self.labels_for(vault.id)? {
                if !admins.contains(&label.signer_ed25519) {
                    let mut record = label;
                    record.signer_ed25519 = me;
                    record.signature = self.sign_bytes(&label_message(&record))?;
                    labels.push(record);
                }
            }
        }
        if members.is_empty()
            && vaults.is_empty()
            && wraps.is_empty()
            && labels.is_empty()
            && details_records.is_empty()
        {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        for member in &members {
            insert_member(&tx, member)?;
        }
        for vault in &vaults {
            insert_vault(&tx, vault)?;
        }
        for wrap in &wraps {
            insert_wrap(&tx, wrap)?;
        }
        for label in &labels {
            insert_label(&tx, label)?;
        }
        for details in &details_records {
            insert_vault_details(&tx, details)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Starts handing a protected vault over to one of its members. The recipient accepts on its
    /// device; the hand-over happens on this device a full delay after the offer.
    pub fn offer_vault_transfer(
        &mut self,
        vault_id: uuid::Uuid,
        to_ed25519: &[u8; 32],
    ) -> Result<VaultTransfer> {
        if self.has_coowners(vault_id)? {
            return Err(owner_untouchable());
        }
        if self.role_of(vault_id)? != Role::Admin {
            return Err(Error::Message(
                "seul le propriétaire peut transférer ce coffre".into(),
            ));
        }
        let me = self.actor()?;
        if self.own_devices()?.contains(to_ed25519) {
            return Err(Error::Message(
                "choisissez une autre personne que vous-même".into(),
            ));
        }
        let target = self
            .member_record(vault_id, to_ed25519)?
            .filter(|member| !member.removed)
            .ok_or_else(|| {
                Error::Message("invitez d'abord cette personne dans le coffre".into())
            })?;
        if target.role != Role::Manager {
            return Err(Error::Message(
                "seul un administrateur du coffre peut en devenir propriétaire : donnez-lui d'abord ce rôle"
                    .into(),
            ));
        }
        if self
            .transfers_for(vault_id)?
            .iter()
            .any(|transfer| transfer.state.rank() < 2)
        {
            return Err(Error::Message(
                "un transfert de ce coffre est déjà en cours".into(),
            ));
        }
        let record = self.sign_transfer(TransferRecord {
            transfer_id: random_uuid(),
            vault_id,
            from_ed25519: me,
            to_ed25519: *to_ed25519,
            offered_at: self.now(),
            state: TransferState::Offered,
            signer_ed25519: me,
            signature: [0; 64],
        })?;
        let tx = self.conn.transaction()?;
        insert_transfer(&tx, &record)?;
        tx.commit()?;
        self.transfer_info(record)
    }

    /// The recipient accepts or declines a transfer offered to it.
    pub fn answer_vault_transfer(&mut self, transfer_id: uuid::Uuid, accept: bool) -> Result<()> {
        let me = self.actor()?;
        let stored = load_transfer(&self.conn, transfer_id)?
            .ok_or_else(|| Error::Message("transfert introuvable".into()))?;
        if stored.to_ed25519 != me {
            return Err(Error::AccessDenied);
        }
        if stored.state != TransferState::Offered {
            return Err(Error::Message("ce transfert n'attend plus de réponse".into()));
        }
        let mut record = stored;
        record.state = if accept {
            TransferState::Accepted
        } else {
            TransferState::Declined
        };
        record.signer_ed25519 = me;
        let record = self.sign_transfer(record)?;
        let tx = self.conn.transaction()?;
        insert_transfer(&tx, &record)?;
        tx.commit()?;
        Ok(())
    }

    /// Cancels a transfer that has not happened yet: its sender or any administrator.
    pub fn cancel_vault_transfer(&mut self, transfer_id: uuid::Uuid) -> Result<()> {
        let me = self.actor()?;
        let stored = load_transfer(&self.conn, transfer_id)?
            .ok_or_else(|| Error::Message("transfert introuvable".into()))?;
        if stored.from_ed25519 != me && self.role_of(stored.vault_id)? != Role::Admin {
            return Err(Error::AccessDenied);
        }
        if stored.state.rank() >= 2 {
            return Err(Error::Message("ce transfert est déjà terminé".into()));
        }
        let mut record = stored;
        record.state = TransferState::Cancelled;
        record.signer_ed25519 = me;
        let record = self.sign_transfer(record)?;
        let tx = self.conn.transaction()?;
        insert_transfer(&tx, &record)?;
        tx.commit()?;
        Ok(())
    }

    /// Transfers of the vaults this device belongs to, and those offered to it.
    pub fn list_vault_transfers(&self) -> Result<Vec<VaultTransfer>> {
        let me = self.actor()?;
        let mut transfers = Vec::new();
        for record in all_transfers(&self.conn)? {
            let member = self
                .member_record(record.vault_id, &me)?
                .is_some_and(|member| !member.removed);
            if member || record.from_ed25519 == me || record.to_ed25519 == me {
                transfers.push(self.transfer_info(record)?);
            }
        }
        transfers.sort_by_key(|transfer| std::cmp::Reverse(transfer.offered_at));
        Ok(transfers)
    }

    /// Hands over the accepted transfers this device offered whose delay has passed: the
    /// recipient becomes administrator, this person's devices leave the vault and its key
    /// changes. Run regularly; returns how many vaults were handed over.
    pub fn finalize_due_transfers(&mut self) -> Result<usize> {
        let me = self.actor()?;
        let now = self.now();
        let due: Vec<TransferRecord> = all_transfers(&self.conn)?
            .into_iter()
            .filter(|record| {
                record.from_ed25519 == me
                    && record.state == TransferState::Accepted
                    && now >= record.offered_at.saturating_add(TRANSFER_DELAY_MS)
            })
            .collect();
        let own = self.own_devices()?;
        let mut handed_over = 0usize;
        for record in due {
            let vault_id = record.vault_id;
            let recipient = self
                .member_record(vault_id, &record.to_ed25519)?
                .filter(|member| !member.removed);
            let still_admin = !self.has_coowners(vault_id)? && self
                .member_record(vault_id, &me)?
                .is_some_and(|member| !member.removed && member.role == Role::Admin);
            let Some(recipient) = recipient.filter(|_| still_admin) else {
                // The recipient left, or this device lost its rights: the offer no longer holds.
                let mut cancelled = record;
                cancelled.state = TransferState::Cancelled;
                cancelled.signer_ed25519 = me;
                let cancelled = self.sign_transfer(cancelled)?;
                let tx = self.conn.transaction()?;
                insert_transfer(&tx, &cancelled)?;
                tx.commit()?;
                continue;
            };
            let leaving: Vec<[u8; 32]> = self
                .active_members(vault_id)?
                .into_iter()
                .map(|member| member.ed25519)
                .filter(|key| own.contains(key) && *key != recipient.ed25519)
                .collect();
            let mut promoted = recipient;
            promoted.role = Role::Admin;
            promoted.signer_ed25519 = me;
            self.stamp_member(&mut promoted)?;
            let promoted = self.sign_member(promoted)?;
            let mut done = record;
            done.state = TransferState::Done;
            done.signer_ed25519 = me;
            let done = self.sign_transfer(done)?;
            self.remove_and_rotate(vault_id, &leaving, Some(promoted), Some(done))?;
            handed_over += 1;
        }
        Ok(handed_over)
    }

    fn transfers_for(&self, vault_id: uuid::Uuid) -> Result<Vec<TransferRecord>> {
        Ok(all_transfers(&self.conn)?
            .into_iter()
            .filter(|record| record.vault_id == vault_id)
            .collect())
    }

    fn transfer_info(&self, record: TransferRecord) -> Result<VaultTransfer> {
        Ok(VaultTransfer {
            transfer_id: record.transfer_id,
            vault_id: record.vault_id,
            vault_name: load_vault(&self.conn, record.vault_id)?
                .map(|vault| vault.name)
                .unwrap_or_default(),
            from_ed25519: record.from_ed25519,
            to_ed25519: record.to_ed25519,
            offered_at: record.offered_at,
            due_at: record.offered_at.saturating_add(TRANSFER_DELAY_MS),
            state: record.state,
        })
    }

    /// Dates a membership change with this device's clock, so a device that already holds a newer
    /// change for that member keeps it. Removed records carry their removal time the same way.
    fn stamp_member(&mut self, record: &mut MemberRecord) -> Result<()> {
        let actor = self.actor()?;
        let mut ts = self.hlc_ts;
        let mut counter = self.hlc_counter;
        let clock = Hlc::tick(&mut ts, &mut counter, self.now(), actor);
        let tx = self.conn.transaction()?;
        write_clock(&tx, ts, counter)?;
        tx.commit()?;
        self.hlc_ts = ts;
        self.hlc_counter = counter;
        record.removal_ts = clock.ts;
        record.removal_counter = clock.counter;
        Ok(())
    }

    fn sign_transfer(&self, mut record: TransferRecord) -> Result<TransferRecord> {
        record.signature = self.sign_bytes(&transfer_message(&record))?;
        Ok(record)
    }

    /// Share file of a protected vault: what a new member needs to check it on its own, the
    /// administrators' memberships and a key signed by the vault's signer.
    fn protected_share_bundle(
        &self,
        vault: VaultRecord,
        target: MemberRecord,
    ) -> Result<SyncBundle> {
        let version = vault.key_version;
        let wraps = self.all_wraps(vault.id)?;
        let target_wrap = wraps
            .iter()
            .find(|wrap| wrap.key_version == version && wrap.member_x25519 == target.x25519)
            .cloned()
            .ok_or(Error::NoVaultKey)?;
        let mut wrapped_keys = wraps
            .into_iter()
            .filter(|wrap| {
                wrap.key_version == version && wrap.signer_ed25519 == vault.signer_ed25519
            })
            .take(1)
            .collect::<Vec<_>>();
        if !wrapped_keys
            .iter()
            .any(|wrap| wrap.member_x25519 == target_wrap.member_x25519)
        {
            wrapped_keys.push(target_wrap);
        }
        let mut members = Vec::new();
        for admin in self
            .active_members(vault.id)?
            .into_iter()
            .filter(|member| member.role.is_principal())
        {
            push_member(&mut members, admin);
        }
        let target_ed25519 = target.ed25519;
        push_member(&mut members, target);
        let vault_id = vault.id;
        Ok(SyncBundle {
            vaults: vec![vault],
            members,
            wrapped_keys,
            labels: self
                .labels_for(vault_id)?
                .into_iter()
                .filter(|label| label.ed25519 == target_ed25519)
                .collect(),
            vault_details: self.vault_details_for(vault_id)?.into_iter().collect(),
            ..SyncBundle::default()
        })
    }

    /// Turns a vault back into one made by a build without administrators.
    #[cfg(test)]
    pub(crate) fn testing_unprotect(&mut self, vault_id: uuid::Uuid) -> Result<()> {
        let me = self.actor()?;
        let mut records = Vec::new();
        for member in self.all_members(vault_id)? {
            if member.role == Role::Admin {
                let mut record = member;
                record.role = Role::Owner;
                record.signer_ed25519 = me;
                record.removal_ts = 0;
                record.removal_counter = 0;
                records.push(self.sign_member(record)?);
            }
        }
        let tx = self.conn.transaction()?;
        for record in &records {
            insert_member(&tx, record)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// A key only this unlocked account can produce, with which the app keeps what lets it open
    /// the other accounts of this device at the same time (one unlock for all, like the
    /// accounts of one person).
    pub fn account_link_key(&self) -> Result<Zeroizing<[u8; 32]>> {
        let unlocked = self.unlocked()?;
        let mut identity = [0u8; 64];
        identity[..32].copy_from_slice(&*unlocked.signing_seed);
        identity[32..].copy_from_slice(&*unlocked.exchange_seed);
        let key = crate::crypto::derive_account_link_key(&identity);
        identity.zeroize();
        Ok(Zeroizing::new(key?))
    }

    pub fn sign_message(&self, message: &[u8]) -> Result<[u8; 64]> {
        let unlocked = self.unlocked()?;
        let signing = ed25519_dalek::SigningKey::from_bytes(&unlocked.signing_seed);
        Ok(sign(&signing, message))
    }

    pub fn list_members(&self, vault_id: uuid::Uuid) -> Result<Vec<MemberInfo>> {
        self.require_known_vault(vault_id)?;
        let labels = self.labels_for(vault_id)?;
        Ok(self
            .all_members(vault_id)?
            .into_iter()
            .map(|member| MemberInfo {
                label: labels
                    .iter()
                    .find(|label| label.ed25519 == member.ed25519)
                    .map(|label| label.label.clone())
                    .unwrap_or_default(),
                ed25519: member.ed25519,
                role: member.role,
                removed: member.removed,
            })
            .collect())
    }

    /// The vaults someone other than this person is an active member of: shared, not just
    /// shareable. This person's devices are the ones paired with this device and every member of
    /// the Personal vault, which is never shared, so a device paired through another one counts.
    pub fn vaults_shared_with_others(&self) -> Result<HashSet<uuid::Uuid>> {
        let mut own = self.own_devices()?;
        let mut stmt = self.conn.prepare(
            "SELECT m.ed25519_pub FROM members m JOIN vaults v ON v.id = m.vault_id
             WHERE v.kind = ?1 AND m.removed = 0",
        )?;
        let rows = stmt.query_map(params![VaultKind::Personal.as_str()], |row| {
            row.get::<_, Vec<u8>>(0)
        })?;
        for row in rows {
            own.insert(as_array::<32>(row?)?);
        }
        let mut shared = HashSet::new();
        for vault in self.member_vaults()? {
            if vault.kind == VaultKind::Personal {
                continue;
            }
            let others = self
                .all_members(vault.id)?
                .iter()
                .any(|member| !member.removed && !own.contains(&member.ed25519));
            if others {
                shared.insert(vault.id);
            }
        }
        Ok(shared)
    }

    /// Renames a vault and sets its icon and description, for all its members. Only a manager
    /// of the vault may; the most recent change wins on every device.
    pub fn set_vault_details(
        &mut self,
        vault_id: uuid::Uuid,
        name: &str,
        icon: &str,
        description: &str,
    ) -> Result<VaultDetailsRecord> {
        self.require_manager(vault_id)?;
        let name = name.trim();
        let description = description.trim();
        if !vault_details_valid(name, icon, description) {
            return Err(Error::Message(
                "nom, icône ou description du coffre non valides".into(),
            ));
        }
        let access = self.vault_access(vault_id)?;
        self.write_vault_details(vault_id, name, icon, description, access)
    }

    /// Decides which apps may open a vault, for all its members. Only a manager of the vault may.
    pub fn set_vault_access(
        &mut self,
        vault_id: uuid::Uuid,
        access: VaultAccess,
    ) -> Result<VaultDetailsRecord> {
        self.require_manager(vault_id)?;
        let (name, icon, description) = match self.vault_details_for(vault_id)? {
            Some(details) => (details.name, details.icon, details.description),
            None => (self.vault_record(vault_id)?.name, String::new(), String::new()),
        };
        self.write_vault_details(vault_id, &name, &icon, &description, access)
    }

    fn write_vault_details(
        &mut self,
        vault_id: uuid::Uuid,
        name: &str,
        icon: &str,
        description: &str,
        access: VaultAccess,
    ) -> Result<VaultDetailsRecord> {
        ensure_vault_details(&self.conn)?;
        let previous = self.vault_details_for(vault_id)?.map(|d| d.updated_at).unwrap_or(0);
        let mut record = VaultDetailsRecord {
            vault_id,
            name: name.to_string(),
            icon: icon.to_string(),
            description: description.to_string(),
            access,
            updated_at: self.now().max(previous.saturating_add(1)),
            signer_ed25519: self.actor()?,
            signature: [0; 64],
        };
        record.signature = self.sign_bytes(&vault_details_message(&record))?;
        let tx = self.conn.transaction()?;
        insert_vault_details(&tx, &record)?;
        tx.commit()?;
        Ok(record)
    }

    fn vault_details_for(&self, vault_id: uuid::Uuid) -> Result<Option<VaultDetailsRecord>> {
        ensure_vault_details(&self.conn)?;
        Ok(self
            .conn
            .query_row(
                "SELECT vault_id, name, icon, description, updated_at, signer_ed25519, signature,
                        open_desktop, open_mobile, open_browser, open_cli, agents
                 FROM vault_details WHERE vault_id = ?1",
                params![vault_id.as_bytes().as_slice()],
                vault_details_from_row,
            )
            .optional()?)
    }

    fn every_vault_details(&self) -> Result<Vec<VaultDetailsRecord>> {
        let mut out = Vec::new();
        for vault in self.member_vaults()? {
            out.extend(self.vault_details_for(vault.id)?);
        }
        Ok(out)
    }

    pub fn set_member_label(
        &mut self,
        vault_id: uuid::Uuid,
        member_ed25519: &[u8; 32],
        label: &str,
    ) -> Result<()> {
        self.require_manager(vault_id)?;
        let member = self
            .member_record(vault_id, member_ed25519)?
            .filter(|member| !member.removed)
            .ok_or(Error::MemberNotFound)?;
        if self.is_protected(vault_id)?
            && self.role_of(vault_id)? == Role::Manager
            && !member.role.is_limited()
        {
            return Err(below_only());
        }
        let Some(label) = crate::model::member_email(label) else {
            return Err(Error::Message("adresse email invalide".into()));
        };
        let mut record = MemberLabel {
            vault_id,
            ed25519: member.ed25519,
            label,
            signer_ed25519: self.actor()?,
            signature: [0; 64],
        };
        record.signature = self.sign_bytes(&label_message(&record))?;
        let tx = self.conn.transaction()?;
        insert_label(&tx, &record)?;
        tx.commit()?;
        Ok(())
    }

    pub fn share_bundle(
        &self,
        vault_id: uuid::Uuid,
        member_ed25519: &[u8; 32],
    ) -> Result<SyncBundle> {
        self.require_manager(vault_id)?;
        let vault = self.vault_record(vault_id)?;
        if vault.kind == VaultKind::Personal {
            return Err(Error::Message(
                "le coffre Personnel ne peut pas être partagé".into(),
            ));
        }
        let target = self
            .member_record(vault_id, member_ed25519)?
            .filter(|member| !member.removed)
            .ok_or(Error::MemberNotFound)?;
        if target.ed25519 == self.actor()? {
            return Err(Error::AlreadyMember);
        }
        if self.is_protected(vault_id)? {
            return self.protected_share_bundle(vault, target);
        }
        let creator = self
            .member_record(vault_id, &vault.creator_ed25519)?
            .filter(|member| trusted_owner(member, &vault))
            .ok_or_else(|| {
                Error::Message("le créateur du coffre n'est plus propriétaire".into())
            })?;
        let actor = self.actor()?;
        let actor_member = self
            .member_record(vault_id, &actor)?
            .ok_or(Error::AccessDenied)?;
        if !trusted_owner(&actor_member, &vault) {
            return Err(Error::Message(
                "seul le créateur, ou un propriétaire qu'il a nommé, peut préparer ce fichier"
                    .into(),
            ));
        }
        let vault_signer = if vault.signer_ed25519 == actor
            || vault.signer_ed25519 == vault.creator_ed25519
        {
            None
        } else {
            Some(
                self.member_record(vault_id, &vault.signer_ed25519)?
                    .filter(|member| trusted_owner(member, &vault))
                    .ok_or_else(|| {
                        Error::Message(
                            "seul le créateur, ou un propriétaire qu'il a nommé, peut préparer ce fichier".into(),
                        )
                    })?,
            )
        };
        let version = vault.key_version;
        let wraps = self.all_wraps(vault_id)?;
        let target_wrap = wraps
            .iter()
            .find(|wrap| wrap.key_version == version && wrap.member_x25519 == target.x25519)
            .cloned()
            .ok_or(Error::NoVaultKey)?;
        let mut wrapped_keys = wraps
            .into_iter()
            .filter(|wrap| {
                wrap.key_version == version && wrap.signer_ed25519 == vault.signer_ed25519
            })
            .take(1)
            .collect::<Vec<_>>();
        if !wrapped_keys
            .iter()
            .any(|wrap| wrap.member_x25519 == target_wrap.member_x25519)
        {
            wrapped_keys.push(target_wrap);
        }
        let mut members = Vec::new();
        push_member(&mut members, creator);
        push_member(&mut members, actor_member);
        if let Some(signer) = vault_signer {
            push_member(&mut members, signer);
        }
        let target_ed25519 = target.ed25519;
        push_member(&mut members, target);
        Ok(SyncBundle {
            vaults: vec![vault],
            members,
            wrapped_keys,
            labels: self
                .labels_for(vault_id)?
                .into_iter()
                .filter(|label| label.ed25519 == target_ed25519)
                .collect(),
            vault_details: self.vault_details_for(vault_id)?.into_iter().collect(),
            ..SyncBundle::default()
        })
    }

    pub fn accept_share_bundle(&mut self, bundle: &SyncBundle) -> Result<ApplyReport> {
        let me = self.actor()?;
        if !bundle
            .members
            .iter()
            .any(|member| member.ed25519 == me && !member.removed)
        {
            return Err(Error::AccessDenied);
        }
        self.apply_remote_ops(bundle)
    }

    pub fn put_item(&mut self, vault_id: uuid::Uuid, draft: ItemDraft) -> Result<Item> {
        let (item, previous, action) = self.prepare_item(vault_id, draft)?;
        self.commit_prepared_edit(item, previous, action)
    }

    /// Apply confirmed removals to the same revision as the edit, including a move.
    /// An empty draft.passkeys alone always preserves the vault's existing keys.
    pub fn edit_removing_passkeys(
        &mut self,
        destination: uuid::Uuid,
        draft: ItemDraft,
        removals: &[(String, String)],
    ) -> Result<Item> {
        if removals.is_empty() || !draft.passkeys.is_empty() || !self.role_of(destination)?.can_write() {
            return Err(Error::AccessDenied);
        }
        let source = self.get_item(draft.id.ok_or(Error::ItemNotFound)?)?.vault_id;
        let (mut item, previous, action) = self.prepare_item(source, draft)?;
        let previous = previous.ok_or(Error::ItemNotFound)?;
        if previous.archived {
            return Err(Error::AccessDenied);
        }
        for (rp, credential) in removals {
            if credential.is_empty() || rp.is_empty() {
                return Err(Error::AccessDenied);
            }
            let matches = |key: &Passkey| key.rp_id == *rp && key.credential_id == *credential;
            let index = item.passkeys.iter().position(matches).ok_or(Error::ItemNotFound)?;
            item.passkeys.remove(index);
            if item.passkeys.iter().any(matches) {
                return Err(Error::AccessDenied);
            }
        }
        if destination != source {
            return self.commit_move(previous, item, destination);
        }
        let action = if action == ItemAction::PasswordChanged { action } else { ItemAction::PasskeyRemoved };
        self.commit_prepared_edit(item, Some(previous), action)
    }

    fn commit_prepared_edit(&mut self, item: Item, previous: Option<Item>, action: ItemAction) -> Result<Item> {
        self.commit_item(&item, item.updated.ts, item.updated.counter, action)?;
        if item.link_id.is_some()
            && let Some(previous) = previous.as_ref()
            && !previous.same_linked_content(&item)
        {
            self.update_linked_copies(&item, Some(previous));
        }
        Ok(item)
    }

    // Validate edits without writing them to a vault the user is leaving.
    fn prepare_item(&self, vault_id: uuid::Uuid, draft: ItemDraft) -> Result<(Item, Option<Item>, ItemAction)> {
        let role = self.role_of(vault_id)?;
        if !role.can_write() {
            return Err(Error::AccessDenied);
        }
        let id = draft.id.unwrap_or_else(random_uuid);
        let row = self.find_item_row(id)?;
        let existing_row = row.is_some();
        let (existing_archived, existing_attachments, existing_passkeys, existing_link, previous) =
            if let Some(existing) = row {
                if existing.vault_id != vault_id {
                    return Err(Error::Message("entrée rattachée à un autre coffre".into()));
                }
                if existing.deleted {
                    let link = self.decrypt_row(&existing).ok().and_then(|prev| prev.link_id);
                    (false, Vec::new(), Vec::new(), link, None)
                } else {
                    let prev = self.decrypt_row(&existing)?;
                    let link = prev.link_id;
                    (prev.archived, prev.attachments.clone(), prev.passkeys.clone(), link, Some(prev))
                }
            } else {
                (false, Vec::new(), Vec::new(), None, None)
            };
        let attachments = if draft.attachments.is_empty() {
            existing_attachments
        } else {
            for att in &draft.attachments {
                if att.size as usize > MAX_ATTACHMENT_BYTES {
                    return Err(Error::Message(format!(
                        "pièce jointe trop volumineuse (max {} Mo)",
                        MAX_ATTACHMENT_BYTES / (1024 * 1024)
                    )));
                }
            }
            draft.attachments
        };
        let passkeys = if draft.passkeys.is_empty() {
            existing_passkeys
        } else {
            draft.passkeys
        };
        let version = self.vault_version(vault_id)?;
        let mut ts = self.hlc_ts;
        let mut counter = self.hlc_counter;
        let updated = Hlc::tick(&mut ts, &mut counter, self.now(), self.actor()?);
        let mut tags = Vec::new();
        for raw in draft.tags {
            let trimmed = raw.trim();
            if !trimmed.is_empty() && !tags.iter().any(|existing: &String| existing.eq_ignore_ascii_case(trimmed)) {
                tags.push(trimmed.to_string());
            }
        }
        let item = Item {
            id,
            vault_id,
            kind: draft.kind,
            title: draft.title,
            urls: draft.urls,
            username: draft.username,
            password: draft.password,
            totp_uri: draft.totp_uri,
            notes: draft.notes,
            custom_fields: draft.custom_fields,
            tags,
            favorite: draft.favorite,
            archived: existing_archived,
            attachments,
            passkeys,
            deleted: false,
            deleted_at: None,
            purged: false,
            updated,
            key_version: version,
            link_id: existing_link,
        };
        let action = match previous.as_ref() {
            None if !existing_row => ItemAction::Created,
            Some(old) if old.password != item.password => ItemAction::PasswordChanged,
            _ => ItemAction::Edited,
        };
        Ok((item, previous, action))
    }

    /// Writes the linked parts of `source` into its other copies that this device may write to.
    /// With `in_step_with`, only the copies that still matched that earlier version follow: a copy
    /// someone else changed keeps its version until a person here chooses one
    /// (see [`Store::use_linked_version`]), and is never overwritten by an unrelated edit. A copy
    /// that cannot be written is skipped; the entry itself is already saved.
    fn update_linked_copies(&mut self, source: &Item, in_step_with: Option<&Item>) -> usize {
        let Ok(copies) = self.linked_copies(source.id) else {
            return 0;
        };
        let mut updated = 0;
        for mut copy in copies {
            if copy.same_linked_content(source)
                || in_step_with.is_some_and(|earlier| !copy.same_linked_content(earlier))
                || !self.role_of(copy.vault_id).is_ok_and(|role| role.can_write())
                || self.require_open(copy.vault_id).is_err()
            {
                continue;
            }
            copy.take_linked_content(source);
            if self.commit_updated_item(copy).is_ok() {
                updated += 1;
            }
        }
        updated
    }

    /// The other live copies of an entry, in the vaults this device can open.
    pub fn linked_copies(&self, item_id: uuid::Uuid) -> Result<Vec<Item>> {
        let source = self.get_item_any(item_id)?;
        let Some(link_id) = source.link_id else {
            return Ok(Vec::new());
        };
        let mut copies = Vec::new();
        for vault in self.list_vaults()? {
            for row in self.raw_items(vault.id)? {
                if row.deleted || row.item_id == source.id {
                    continue;
                }
                let Ok(item) = self.decrypt_row(&row) else {
                    continue;
                };
                if item.link_id == Some(link_id) && !item.purged {
                    copies.push(item);
                }
            }
        }
        copies.sort_by_key(|copy| copy.vault_id);
        Ok(copies)
    }

    /// Adds a linked copy of an entry to each of `target_vault_ids` that does not hold one yet;
    /// from then on editing any copy here updates the others. Returns the new copies.
    pub fn link_item_to_vaults(
        &mut self,
        item_id: uuid::Uuid,
        target_vault_ids: &[uuid::Uuid],
    ) -> Result<Vec<Item>> {
        let mut source = self.get_item(item_id)?;
        if !self.role_of(source.vault_id)?.can_write() {
            return Err(Error::AccessDenied);
        }
        for vault_id in target_vault_ids {
            if !self.role_of(*vault_id)?.can_write() {
                return Err(Error::AccessDenied);
            }
            self.require_open(*vault_id)?;
        }
        if source.link_id.is_none() {
            source.link_id = Some(source.id);
            source = self.commit_updated_item(source)?;
        }
        let link_id = source.link_id;
        let mut held: HashSet<uuid::Uuid> = self
            .linked_copies(source.id)?
            .iter()
            .map(|copy| copy.vault_id)
            .collect();
        held.insert(source.vault_id);
        let mut created = Vec::new();
        for vault_id in target_vault_ids {
            if !held.insert(*vault_id) {
                continue;
            }
            let draft = ItemDraft {
                id: None,
                kind: source.kind,
                title: source.title.clone(),
                urls: source.urls.clone(),
                username: source.username.clone(),
                password: source.password.clone(),
                totp_uri: source.totp_uri.clone(),
                notes: source.notes.clone(),
                custom_fields: source.custom_fields.clone(),
                tags: source.tags.clone(),
                favorite: false,
                attachments: source.attachments.clone(),
                passkeys: Vec::new(),
            };
            let mut copy = self.put_item(*vault_id, draft)?;
            copy.link_id = link_id;
            created.push(self.commit_updated_item(copy)?);
        }
        Ok(created)
    }

    /// Makes `item_id` the version every copy uses: its linked parts are written into the others.
    pub fn use_linked_version(&mut self, item_id: uuid::Uuid) -> Result<usize> {
        let source = self.get_item(item_id)?;
        if !self.role_of(source.vault_id)?.can_reveal_secret() {
            return Err(Error::AccessDenied);
        }
        Ok(self.update_linked_copies(&source, None))
    }

    /// Stops this copy following the others; they keep their own link.
    pub fn unlink_item(&mut self, item_id: uuid::Uuid) -> Result<Item> {
        let mut item = self.get_item_any(item_id)?;
        if !self.role_of(item.vault_id)?.can_write() {
            return Err(Error::AccessDenied);
        }
        if item.link_id.is_none() {
            return Ok(item);
        }
        item.link_id = None;
        self.commit_updated_item(item)
    }

    pub fn add_passkey(&mut self, item_id: uuid::Uuid, passkey: Passkey) -> Result<Item> {
        let mut item = self.get_item(item_id)?;
        let role = self.role_of(item.vault_id)?;
        if !role.can_write() {
            return Err(Error::AccessDenied);
        }
        // A provider can issue multiple distinct credentials for the same RP and username.
        let duplicate = item.passkeys.iter().any(|existing| {
            if passkey.credential_id.is_empty() {
                existing.credential_id.is_empty()
                    && !passkey.rp_id.is_empty()
                    && existing.rp_id.eq_ignore_ascii_case(&passkey.rp_id)
                    && existing.user_name.eq_ignore_ascii_case(&passkey.user_name)
            } else {
                existing.credential_id == passkey.credential_id
            }
        });
        if duplicate {
            return Ok(item);
        }
        let mut ts = self.hlc_ts;
        let mut counter = self.hlc_counter;
        item.passkeys.push(passkey);
        item.updated = Hlc::tick(&mut ts, &mut counter, self.now(), self.actor()?);
        self.commit_item(&item, ts, counter, ItemAction::PasskeyAdded)?;
        Ok(item)
    }

    pub fn remove_passkey(&mut self, item_id: uuid::Uuid, credential_id: &str) -> Result<Item> {
        let mut item = self.get_item(item_id)?;
        let role = self.role_of(item.vault_id)?;
        if !role.can_write() {
            return Err(Error::AccessDenied);
        }
        let before = item.passkeys.len();
        item.passkeys.retain(|pk| pk.credential_id != credential_id);
        if item.passkeys.len() == before {
            return Err(Error::Message("passkey introuvable".into()));
        }
        let mut ts = self.hlc_ts;
        let mut counter = self.hlc_counter;
        item.updated = Hlc::tick(&mut ts, &mut counter, self.now(), self.actor()?);
        self.commit_item(&item, ts, counter, ItemAction::PasskeyRemoved)?;
        Ok(item)
    }

    pub fn find_passkeys_for_rp(
        &self,
        rp_id: &str,
        allow_credential_ids: &[String],
    ) -> Result<Vec<(Item, Passkey)>> {
        let target_rp = normalize_rp_id(rp_id);
        if target_rp.is_empty() {
            return Ok(Vec::new());
        }
        let allowed_raw: Vec<Vec<u8>> = allow_credential_ids
            .iter()
            .filter_map(|id| decode_b64_flexible(id).ok())
            .filter(|raw| !raw.is_empty())
            .collect();
        let has_allow_filter = !allow_credential_ids.is_empty();

        let mut matches = Vec::new();
        for vault in self.list_vaults()? {
            for item in self.list_items(vault.id)? {
                if item.archived || item.passkeys.is_empty() {
                    continue;
                }
                for pk in &item.passkeys {
                    if pk.private_key_pkcs8_b64.trim().is_empty() {
                        continue;
                    }
                    let pk_rp = normalize_rp_id(&pk.rp_id);
                    if pk_rp != target_rp {
                        continue;
                    }
                    if has_allow_filter {
                        let pk_raw = decode_b64_flexible(&pk.credential_id).ok();
                        let matched = allow_credential_ids
                            .iter()
                            .any(|id| id.trim() == pk.credential_id.trim())
                            || pk_raw
                                .as_ref()
                                .is_some_and(|raw| allowed_raw.iter().any(|allowed| allowed == raw));
                        if !matched {
                            continue;
                        }
                    }
                    matches.push((item.clone(), pk.clone()));
                }
            }
        }
        Ok(matches)
    }

    pub fn create_passkey_and_save(
        &mut self,
        vault_id: Option<uuid::Uuid>,
        item_id: Option<uuid::Uuid>,
        req: PasskeyCreateRequest,
    ) -> Result<(Item, Passkey, PasskeyRegistrationOutput)> {
        self.register_passkey(vault_id, item_id, true, req, None)
    }

    /// `email` is the address typed at sign-up, kept when the site's user name is not that address.
    pub fn create_passkey_in_new_login(
        &mut self,
        vault_id: uuid::Uuid,
        req: PasskeyCreateRequest,
        email: Option<String>,
    ) -> Result<(Item, Passkey, PasskeyRegistrationOutput)> {
        self.register_passkey(Some(vault_id), None, false, req, email)
    }

    fn register_passkey(
        &mut self,
        vault_id: Option<uuid::Uuid>,
        item_id: Option<uuid::Uuid>,
        match_existing: bool,
        req: PasskeyCreateRequest,
        email: Option<String>,
    ) -> Result<(Item, Passkey, PasskeyRegistrationOutput)> {
        if !req.exclude_credential_ids.is_empty() {
            let existing = self.find_passkeys_for_rp(&req.rp_id, &req.exclude_credential_ids)?;
            if !existing.is_empty() {
                return Err(Error::Message(
                    "une clé d'accès existe déjà pour ce compte dans LocalVault".into(),
                ));
            }
        }

        let (passkey, output) = generate_passkey(&req)?;

        if let Some(target_item_id) = item_id {
            let target = self.get_item(target_item_id)?;
            if target.archived
                || target.kind != ItemKind::Login
                || vault_id.is_some_and(|id| id != target.vault_id)
                || !(target.urls.iter().any(|url| hosts_match(url, &passkey.rp_id))
                    || target.passkeys.iter().any(|key| normalize_rp_id(&key.rp_id) == passkey.rp_id))
            {
                return Err(Error::AccessDenied);
            }
            let saved = self.add_passkey(target_item_id, passkey.clone())?;
            return Ok((saved, passkey, output));
        }

        let target_rp = normalize_rp_id(&passkey.rp_id);
        let target_user = passkey.user_name.trim().to_ascii_lowercase();
        let search_vaults: Vec<uuid::Uuid> = match (match_existing, vault_id) {
            (false, _) => Vec::new(),
            (true, Some(vid)) => vec![vid],
            (true, None) => self.list_vaults()?.into_iter().map(|v| v.id).collect(),
        };
        let mut all_items = Vec::new();
        for vid in search_vaults {
            all_items.extend(self.list_items(vid)?);
        }
        let matching_existing = all_items.into_iter().find(|item| {
            if item.archived || item.kind != ItemKind::Login {
                return false;
            }
            let can_write = self
                .role_of(item.vault_id)
                .map(|r| r.can_write())
                .unwrap_or(false);
            if !can_write {
                return false;
            }
            let domain_matches = item.urls.iter().any(|u| hosts_match(u, &target_rp))
                || item
                    .passkeys
                    .iter()
                    .any(|pk| normalize_rp_id(&pk.rp_id) == target_rp);
            if !domain_matches {
                return false;
            }
            if target_user.is_empty() {
                true
            } else {
                item.username.trim().to_ascii_lowercase() == target_user
                    || item
                        .passkeys
                        .iter()
                        .any(|pk| pk.user_name.trim().to_ascii_lowercase() == target_user)
            }
        });

        if let Some(existing) = matching_existing {
            let saved = self.add_passkey(existing.id, passkey.clone())?;
            return Ok((saved, passkey, output));
        }

        let target_vault = match vault_id {
            Some(vid) => vid,
            None => self
                .list_vaults()?
                .into_iter()
                .find(|v| v.role.can_write())
                .map(|v| v.id)
                .ok_or(Error::AccessDenied)?,
        };

        let title = if !passkey.rp_name.trim().is_empty() {
            passkey.rp_name.trim().to_string()
        } else {
            passkey.rp_id.clone()
        };
        let url_entry = if !req.origin.trim().is_empty() {
            req.origin.trim().to_string()
        } else {
            format!("https://{}", passkey.rp_id)
        };
        let saved = self.put_item(
            target_vault,
            ItemDraft {
                id: None,
                kind: ItemKind::Login,
                title,
                urls: vec![url_entry],
                username: passkey.user_name.clone(),
                password: Zeroizing::new(String::new()),
                totp_uri: None,
                notes: Zeroizing::new(String::new()),
                custom_fields: email
                    .filter(|address| !address.eq_ignore_ascii_case(passkey.user_name.trim()))
                    .map(|address| crate::CustomField {
                        name: "E-mail".into(),
                        value: Zeroizing::new(address),
                        kind: "email".into(),
                        section: String::new(),
                    })
                    .into_iter()
                    .collect(),
                tags: Vec::new(),
                favorite: false,
                attachments: Vec::new(),
                passkeys: vec![passkey.clone()],
            },
        )?;
        Ok((saved, passkey, output))
    }

    pub fn sign_passkey_assertion(
        &mut self,
        item_id: uuid::Uuid,
        credential_id: &str,
        req: PasskeyAssertRequest,
    ) -> Result<PasskeyAssertionOutput> {
        let mut item = self.get_item(item_id)?;
        let target_raw = decode_b64_flexible(credential_id).ok();
        let idx = item
            .passkeys
            .iter()
            .position(|pk| {
                pk.credential_id.trim() == credential_id.trim()
                    || target_raw.as_ref().is_some_and(|raw| {
                        !raw.is_empty()
                            && decode_b64_flexible(&pk.credential_id)
                                .ok()
                                .as_ref()
                                == Some(raw)
                    })
            })
            .ok_or_else(|| Error::Message("passkey introuvable sur cette fiche".into()))?;

        let output = sign_assertion(&item.passkeys[idx], &req)?;
        if output.sign_count != item.passkeys[idx].sign_count
            && self
                .role_of(item.vault_id)
                .map(|r| r.can_write())
                .unwrap_or(false)
        {
            item.passkeys[idx].sign_count = output.sign_count;
            let mut ts = self.hlc_ts;
            let mut counter = self.hlc_counter;
            item.updated = Hlc::tick(&mut ts, &mut counter, self.now(), self.actor()?);
            self.commit_item(&item, ts, counter, ItemAction::PasskeyUsed)?;
        }
        Ok(output)
    }

    pub fn add_attachment(&mut self, item_id: uuid::Uuid, attachment: Attachment) -> Result<Item> {
        if attachment.size as usize > MAX_ATTACHMENT_BYTES {
            return Err(Error::Message(format!(
                "pièce jointe trop volumineuse (max {} Mo)",
                MAX_ATTACHMENT_BYTES / (1024 * 1024)
            )));
        }
        let mut item = self.get_item(item_id)?;
        let role = self.role_of(item.vault_id)?;
        if !role.can_write() {
            return Err(Error::AccessDenied);
        }
        let mut ts = self.hlc_ts;
        let mut counter = self.hlc_counter;
        item.attachments.push(attachment);
        item.updated = Hlc::tick(&mut ts, &mut counter, self.now(), self.actor()?);
        item.key_version = self.vault_version(item.vault_id)?;
        self.commit_item(&item, ts, counter, ItemAction::AttachmentAdded)?;
        Ok(item)
    }

    pub fn remove_attachment(
        &mut self,
        item_id: uuid::Uuid,
        attachment_id: uuid::Uuid,
    ) -> Result<Item> {
        let mut item = self.get_item(item_id)?;
        let role = self.role_of(item.vault_id)?;
        if !role.can_write() {
            return Err(Error::AccessDenied);
        }
        let before = item.attachments.len();
        item.attachments.retain(|att| att.id != attachment_id);
        if item.attachments.len() == before {
            return Err(Error::Message("pièce jointe introuvable".into()));
        }
        let mut ts = self.hlc_ts;
        let mut counter = self.hlc_counter;
        item.updated = Hlc::tick(&mut ts, &mut counter, self.now(), self.actor()?);
        item.key_version = self.vault_version(item.vault_id)?;
        self.commit_item(&item, ts, counter, ItemAction::AttachmentRemoved)?;
        Ok(item)
    }

    pub fn set_favorite(&mut self, item_id: uuid::Uuid, favorite: bool) -> Result<Item> {
        let mut item = self.get_item(item_id)?;
        let role = self.role_of(item.vault_id)?;
        if !role.can_write() {
            return Err(Error::AccessDenied);
        }
        let mut ts = self.hlc_ts;
        let mut counter = self.hlc_counter;
        item.favorite = favorite;
        item.updated = Hlc::tick(&mut ts, &mut counter, self.now(), self.actor()?);
        item.key_version = self.vault_version(item.vault_id)?;
        self.commit_item(&item, ts, counter, if favorite { ItemAction::Favorited } else { ItemAction::Unfavorited })?;
        Ok(item)
    }

    pub fn archive_item(&mut self, item_id: uuid::Uuid, archived: bool) -> Result<Item> {
        let mut item = self.get_item(item_id)?;
        let role = self.role_of(item.vault_id)?;
        if !role.can_write() {
            return Err(Error::AccessDenied);
        }
        let mut ts = self.hlc_ts;
        let mut counter = self.hlc_counter;
        item.archived = archived;
        item.updated = Hlc::tick(&mut ts, &mut counter, self.now(), self.actor()?);
        item.key_version = self.vault_version(item.vault_id)?;
        self.commit_item(&item, ts, counter, if archived { ItemAction::Archived } else { ItemAction::Unarchived })?;
        Ok(item)
    }

    pub fn delete_item(&mut self, item_id: uuid::Uuid) -> Result<()> {
        let mut item = self.get_item(item_id)?;
        let role = self.role_of(item.vault_id)?;
        if !role.can_write() {
            return Err(Error::AccessDenied);
        }
        let mut ts = self.hlc_ts;
        let mut counter = self.hlc_counter;
        let now = self.now();
        item.deleted = true;
        item.archived = false;
        item.deleted_at = Some(now);
        item.purged = false;
        item.updated = Hlc::tick(&mut ts, &mut counter, now, self.actor()?);
        item.key_version = self.vault_version(item.vault_id)?;
        self.commit_item(&item, ts, counter, ItemAction::Deleted)
    }

    pub fn move_item(&mut self, item_id: uuid::Uuid, target_vault_id: uuid::Uuid) -> Result<Item> {
        let source = self.get_item_any(item_id)?;
        if source.deleted {
            return Err(Error::Message(
                "restaurez d'abord cet élément avant de le déplacer".into(),
            ));
        }
        if !self.role_of(source.vault_id)?.can_write()
            || !self.role_of(target_vault_id)?.can_write()
        {
            return Err(Error::AccessDenied);
        }
        if source.vault_id == target_vault_id {
            return Ok(source);
        }
        self.commit_move(source.clone(), source, target_vault_id)
    }

    /// Save an existing draft in another vault, preserving attachments and passkeys.
    pub fn move_edited_item(&mut self, target_vault_id: uuid::Uuid, draft: ItemDraft) -> Result<Item> {
        let id = draft.id.ok_or(Error::ItemNotFound)?;
        let origin = self.get_item(id)?.vault_id;
        if origin == target_vault_id || !self.role_of(target_vault_id)?.can_write() {
            return Err(Error::AccessDenied);
        }
        let (edited, previous, _) = self.prepare_item(origin, draft)?;
        self.commit_move(previous.ok_or(Error::ItemNotFound)?, edited, target_vault_id)
    }

    fn commit_move(&mut self, source: Item, mut moved: Item, destination: uuid::Uuid) -> Result<Item> {
        let mut ts = self.hlc_ts;
        let mut counter = self.hlc_counter;
        let actor = self.actor()?;
        moved.id = random_uuid();
        moved.vault_id = destination;
        moved.key_version = self.vault_version(destination)?;
        moved.updated = Hlc::tick(&mut ts, &mut counter, self.now(), actor);
        let create = self.item_op(&moved, ItemAction::Created)?;
        let mut removed = source.clone();
        Self::clear_purged_item(&mut removed);
        removed.key_version = self.vault_version(source.vault_id)?;
        removed.updated = Hlc::tick(&mut ts, &mut counter, self.now(), actor);
        let purge = self.item_op(&removed, ItemAction::Purged)?;
        // Both vaults must commit together, including their sync operations and clock.
        self.commit_ops(&[create, purge], ts, counter)?;
        if moved.link_id.is_some() && !source.same_linked_content(&moved) {
            self.update_linked_copies(&moved, Some(&source));
        }
        Ok(moved)
    }

    pub fn duplicate_item(
        &mut self,
        item_id: uuid::Uuid,
        target_vault_id: Option<uuid::Uuid>,
    ) -> Result<Item> {
        let source = self.get_item_any(item_id)?;
        if !self.role_of(source.vault_id)?.can_reveal_secret() {
            return Err(Error::AccessDenied);
        }
        let dest_vault = target_vault_id.unwrap_or(source.vault_id);
        if !self.role_of(dest_vault)?.can_write() {
            return Err(Error::AccessDenied);
        }
        let same_vault = dest_vault == source.vault_id;
        let title = if same_vault {
            format!("{} (copie)", source.title)
        } else {
            source.title.clone()
        };
        let draft = ItemDraft {
            id: None,
            kind: source.kind,
            title,
            urls: source.urls.clone(),
            username: source.username.clone(),
            password: source.password.clone(),
            totp_uri: source.totp_uri.clone(),
            notes: source.notes.clone(),
            custom_fields: source.custom_fields.clone(),
            tags: source.tags.clone(),
            favorite: false,
            attachments: source.attachments.clone(),
            passkeys: Vec::new(),
        };
        self.put_item(dest_vault, draft)
    }

    pub fn restore_item(&mut self, item_id: uuid::Uuid) -> Result<Item> {
        let mut item = self.get_item_any(item_id)?;
        let role = self.role_of(item.vault_id)?;
        if !role.can_write() {
            return Err(Error::AccessDenied);
        }
        let mut ts = self.hlc_ts;
        let mut counter = self.hlc_counter;
        item.deleted = false;
        item.deleted_at = None;
        item.archived = false;
        item.purged = false;
        item.updated = Hlc::tick(&mut ts, &mut counter, self.now(), self.actor()?);
        item.key_version = self.vault_version(item.vault_id)?;
        self.commit_item(&item, ts, counter, ItemAction::Restored)?;
        Ok(item)
    }

    pub fn purge_item(&mut self, item_id: uuid::Uuid) -> Result<()> {
        let mut item = self.get_item_any(item_id)?;
        let role = self.role_of(item.vault_id)?;
        if !role.can_write() {
            return Err(Error::AccessDenied);
        }
        let mut ts = self.hlc_ts;
        let mut counter = self.hlc_counter;
        Self::clear_purged_item(&mut item);
        item.updated = Hlc::tick(&mut ts, &mut counter, self.now(), self.actor()?);
        item.key_version = self.vault_version(item.vault_id)?;
        self.commit_item(&item, ts, counter, ItemAction::Purged)
    }

    fn clear_purged_item(item: &mut Item) {
        item.title.clear();
        item.urls.clear();
        item.username.clear();
        item.password = Zeroizing::new(String::new());
        item.totp_uri = None;
        item.notes = Zeroizing::new(String::new());
        item.custom_fields.clear();
        item.tags.clear();
        item.favorite = false;
        item.archived = false;
        item.deleted = true;
        item.deleted_at = None;
        item.purged = true;
        item.attachments.clear();
        item.passkeys.clear();
    }

    pub fn empty_trash(&mut self) -> Result<u64> {
        let deleted = self.list_deleted_items()?;
        let mut count = 0u64;
        for item in deleted {
            if self.role_of(item.vault_id)?.can_write() {
                self.purge_item(item.id)?;
                count += 1;
            }
        }
        Ok(count)
    }

    pub fn purge_expired_trash(&mut self, max_age_secs: u64) -> Result<u64> {
        let now = self.now();
        let max_age_ms = max_age_secs.saturating_mul(1_000);
        let deleted = self.list_deleted_items()?;
        let mut count = 0u64;
        for item in deleted {
            let deleted_at = item.deleted_at.unwrap_or(item.updated.ts);
            if now.saturating_sub(deleted_at) >= max_age_ms
                && self.role_of(item.vault_id)?.can_write()
            {
                self.purge_item(item.id)?;
                count += 1;
            }
        }
        Ok(count)
    }

    pub fn get_item(&self, item_id: uuid::Uuid) -> Result<Item> {
        let row = self.find_item_row(item_id)?.ok_or(Error::ItemNotFound)?;
        if row.deleted {
            return Err(Error::ItemNotFound);
        }
        self.decrypt_row(&row)
    }

    pub fn get_item_any(&self, item_id: uuid::Uuid) -> Result<Item> {
        let row = self.find_item_row(item_id)?.ok_or(Error::ItemNotFound)?;
        let item = self.decrypt_row(&row)?;
        if item.purged {
            return Err(Error::ItemNotFound);
        }
        Ok(item)
    }

    pub fn list_items(&self, vault_id: uuid::Uuid) -> Result<Vec<Item>> {
        let _role = self.role_of(vault_id)?;
        let mut items = Vec::new();
        for row in self.raw_items(vault_id)? {
            if row.deleted {
                continue;
            }
            let item = self.decrypt_row(&row)?;
            if item.archived || item.purged {
                continue;
            }
            items.push(item);
        }
        items.sort_by(|left, right| {
            left.title
                .to_lowercase()
                .cmp(&right.title.to_lowercase())
                .then(left.id.cmp(&right.id))
        });
        Ok(items)
    }

    /// Search only the requested vault and never return archived records to the caller.
    pub fn search_archived_titles(&self, vault_id: uuid::Uuid, query: &str) -> Result<Vec<String>> {
        self.require_open(vault_id)?;
        if !self.vault_role(vault_id)?.can_reveal_secret() {
            return Err(Error::AccessDenied);
        }
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return Err(Error::Message("Missing archive search term".into()));
        }
        let mut titles = Vec::new();
        for row in self.raw_items(vault_id)? {
            if row.deleted {
                continue;
            }
            let item = self.decrypt_row(&row)?;
            if item.archived && !item.purged && item.title.to_lowercase().contains(&query) {
                titles.push(item.title.clone());
            }
        }
        titles.sort();
        Ok(titles)
    }

    pub fn list_archived_items(&self) -> Result<Vec<Item>> {
        let mut items = Vec::new();
        for vault in self.list_vaults()? {
            for row in self.raw_items(vault.id)? {
                if row.deleted {
                    continue;
                }
                let item = self.decrypt_row(&row)?;
                if item.archived && !item.purged {
                    items.push(item);
                }
            }
        }
        items.sort_by(|left, right| {
            left.title
                .to_lowercase()
                .cmp(&right.title.to_lowercase())
                .then(left.id.cmp(&right.id))
        });
        Ok(items)
    }

    pub fn list_deleted_items(&self) -> Result<Vec<Item>> {
        let mut items = Vec::new();
        for vault in self.list_vaults()? {
            for row in self.raw_items(vault.id)? {
                if !row.deleted {
                    continue;
                }
                let item = self.decrypt_row(&row)?;
                if !item.purged {
                    items.push(item);
                }
            }
        }
        items.sort_by(|left, right| {
            let lts = left.deleted_at.unwrap_or(left.updated.ts);
            let rts = right.deleted_at.unwrap_or(right.updated.ts);
            rts.cmp(&lts).then(left.id.cmp(&right.id))
        });
        Ok(items)
    }

    pub fn list_all_items(&self) -> Result<Vec<Item>> {
        let mut items = Vec::new();
        for vault in self.list_vaults()? {
            items.extend(self.list_items(vault.id)?);
        }
        items.sort_by(|left, right| {
            left.title
                .to_lowercase()
                .cmp(&right.title.to_lowercase())
                .then(left.id.cmp(&right.id))
        });
        Ok(items)
    }

    pub fn search_by_domain(&self, query: &str) -> Result<Vec<Item>> {
        let session = self.unlocked()?;
        let Some(host) = crate::model::normalize_host(query) else {
            return Ok(Vec::new());
        };
        let key: [u8; 32] = Sha256::digest(host.as_bytes()).into();
        // total_changes tracks local writes, data_version commits from other
        // connections. Never reuse or populate an index inside a transaction.
        let revision = || -> Result<(u64, i64)> {
            let external = self.conn.pragma_query_value(None, "data_version", |row| row.get(0))?;
            Ok((self.conn.total_changes(), external))
        };
        let before = revision()?;
        let vaults: Vec<_> = self.list_vaults()?.into_iter().map(|vault| vault.id).collect();
        let mut domains = session.domains.borrow_mut();
        if domains.revision != before || domains.vaults != vaults || !self.conn.is_autocommit() {
            domains.sites.clear();
            domains.revision = before;
            domains.vaults.clone_from(&vaults);
        }
        let matches = |item: &Item| {
            let strict = item.uses_strict_host_match();
            item.urls.iter().any(|url| {
                if strict {
                    hosts_match_strict(url, query)
                } else {
                    hosts_match(url, query)
                }
            })
        };
        if let Some(ids) = domains.sites.get(&key) {
            let mut found = Vec::with_capacity(ids.len());
            for id in ids {
                let item = self.get_item(*id)?;
                if !item.archived && !item.purged && vaults.contains(&item.vault_id) && matches(&item) {
                    found.push(item);
                }
            }
            if revision()? == before {
                return Ok(found);
            }
        }
        let mut found = Vec::new();
        for vault in vaults {
            found.extend(self.list_items(vault)?.into_iter().filter(&matches));
        }
        if self.conn.is_autocommit() && revision()? == before {
            if domains.sites.len() >= 16 {
                domains.sites.clear();
            }
            domains.sites.insert(key, found.iter().map(|item| item.id).collect());
        }
        Ok(found)
    }

    pub fn import_1password_csv(&mut self, vault_id: uuid::Uuid, csv_text: &str) -> Result<u64> {
        let drafts = parse_1password_csv(csv_text)?;
        let mut count = 0u64;
        for draft in drafts {
            self.with_origin(ItemOrigin::Import, |store| store.put_item(vault_id, draft))?;
            count += 1;
        }
        Ok(count)
    }

    pub fn import_csv_smart(
        &mut self,
        vault_id: uuid::Uuid,
        csv_text: &str,
    ) -> Result<CsvImportReport> {
        let parsed = parse_csv_universal(csv_text)?;
        self.ensure_can_write_vault(vault_id)?;
        let mut existing = self.list_items(vault_id)?;
        for arch in self.list_archived_items()? {
            if arch.vault_id == vault_id && !existing.iter().any(|it| it.id == arch.id) {
                existing.push(arch);
            }
        }

        let mut imported = 0u64;
        let mut items_updated = 0u64;
        let mut items_skipped = 0u64;
        let mut with_totp = 0u64;

        for draft in parsed.items {
            let draft_has_totp = draft.totp_uri.is_some();
            if let Some(match_idx) =
                find_item(&existing, &draft, Some(vault_id), false)?
            {
                let existing_id = existing[match_idx].id;
                let current = self.get_item(existing_id)?;
                let had_totp = current.totp_uri.is_some();
                let (updated_item, changed, _, _) =
                    self.merge_missing_1pux_fields(current, draft)?;
                let now_has_totp = updated_item.totp_uri.is_some();
                existing[match_idx] = updated_item;
                if changed {
                    items_updated += 1;
                    if !had_totp && now_has_totp {
                        with_totp += 1;
                    }
                } else {
                    items_skipped += 1;
                }
                continue;
            }

            let saved = self.with_origin(ItemOrigin::Import, |store| store.put_item(vault_id, draft))?;
            existing.push(saved);
            imported += 1;
            if draft_has_totp {
                with_totp += 1;
            }
        }

        Ok(CsvImportReport {
            source_id: parsed.source_id.to_string(),
            source_label: parsed.source_label.to_string(),
            imported,
            items_updated,
            items_skipped,
            with_totp,
        })
    }

    pub fn import_1password_1pux_file(
        &mut self,
        path: &Path,
        mode: OnePuxImportMode,
    ) -> Result<OnePuxImportReport> {
        let parsed = parse_1pux_file(path)?;
        self.apply_parsed_1pux(parsed, mode)
    }

    pub fn import_1password_1pux_bytes(
        &mut self,
        bytes: &[u8],
        mode: OnePuxImportMode,
    ) -> Result<OnePuxImportReport> {
        let parsed = parse_1pux_bytes(bytes)?;
        self.apply_parsed_1pux(parsed, mode)
    }

    fn apply_parsed_1pux(
        &mut self,
        parsed: Parsed1Pux,
        mode: OnePuxImportMode,
    ) -> Result<OnePuxImportReport> {
        let mut items_ambiguous = 0u64;
        let mut items_conflicting = 0u64;
        let mut passwords_added = 0u64;
        let mut imported = 0u64;
        let mut items_updated = 0u64;
        let mut items_skipped = 0u64;
        let mut archived = 0u64;
        let mut attachments_imported = 0u64;
        let mut passkeys_imported = 0u64;
        let mut vaults_created = Vec::new();

        if matches!(mode, OnePuxImportMode::AttachOnly) {
            let existing_vaults = self.list_vaults()?;
            let archived_items = self.list_archived_items()?;
            for vault in parsed.vaults {
                let lower = vault.name.trim().to_lowercase();
                let personal = vault.vault_type.eq_ignore_ascii_case("P")
                    || matches!(lower.as_str(), "personal" | "personnel" | "private" | "privé");
                let mut candidates = existing_vaults.iter().filter(|v| {
                    if personal { v.kind == VaultKind::Personal }
                    else { v.kind != VaultKind::Personal && !lower.is_empty() && v.name.trim().to_lowercase() == lower }
                });
                // A missing or ambiguous source vault must never redirect secrets to a namesake.
                let Some(target) = candidates.next().filter(|_| candidates.next().is_none()) else {
                    items_skipped += vault.items.len() as u64;
                    continue;
                };
                self.ensure_can_write_vault(target.id)?;
                let mut all_existing = self.list_items(target.id)?;
                all_existing.extend(archived_items.iter().filter(|item| item.vault_id == target.id).cloned());
                for mut entry in vault.items {
                    unique_keys(&mut entry.draft)?;
                    let matched = match find_item(&all_existing, &entry.draft, Some(target.id), true) {
                        Err(Error::AmbiguousImport) => {
                            items_ambiguous += 1;
                            continue;
                        }
                        other => other?,
                    };
                    if let Some(match_idx) = matched {
                        let existing_id = all_existing[match_idx].id;
                        let current = self.get_item(existing_id)?;
                        if current.kind == entry.draft.kind
                            && conflicting_fields(&current, &entry.draft)
                        {
                            items_conflicting += 1;
                            items_skipped += 1;
                            continue;
                        }
                        let lacked_password = current.password.is_empty();
                        let (updated_item, changed, added_atts, added_pks) =
                            self.merge_missing_1pux_fields(current, entry.draft)?;
                        passwords_added += u64::from(lacked_password && !updated_item.password.is_empty());
                        all_existing[match_idx] = updated_item;
                        if changed {
                            items_updated += 1;
                            attachments_imported += added_atts;
                            passkeys_imported += added_pks;
                        } else {
                            items_skipped += 1;
                        }
                    } else {
                        items_skipped += 1;
                    }
                }
            }

            return Ok(OnePuxImportReport {
                passwords_added,
                account_name: parsed.account_name,
                imported,
                items_updated,
                items_skipped,
                items_ambiguous,
                items_conflicting,
                archived,
                vaults_created,
                skipped_trashed: parsed.skipped_trashed,
                attachments_imported,
                passkeys_imported,
                attachments_skipped: parsed.attachments_skipped,
            });
        }

        let archived_all = self.list_archived_items()?;
        for vault in parsed.vaults {
            if vault.items.is_empty() {
                continue;
            }
            let target_vault_id = match mode {
                OnePuxImportMode::SingleVault(id) => id,
                OnePuxImportMode::PreserveVaults => {
                    self.resolve_1pux_target_vault(&vault.name, &vault.vault_type, &mut vaults_created)?
                }
                OnePuxImportMode::AttachOnly => unreachable!(),
            };

            self.ensure_can_write_vault(target_vault_id)?;
            let mut existing_in_vault = self.list_items(target_vault_id)?;
            for arch in &archived_all {
                if arch.vault_id == target_vault_id
                    && !existing_in_vault.iter().any(|it| it.id == arch.id)
                {
                    existing_in_vault.push(arch.clone());
                }
            }

            for mut entry in vault.items {
                unique_keys(&mut entry.draft)?;
                let matched = match find_item(&existing_in_vault, &entry.draft, Some(target_vault_id), false) {
                    Err(Error::AmbiguousImport) => {
                        items_ambiguous += 1;
                        continue;
                    }
                    other => other?,
                };
                if let Some(match_idx) = matched {
                    let existing_id = existing_in_vault[match_idx].id;
                    let current = self.get_item(existing_id)?;
                    if conflicting_fields(&current, &entry.draft) {
                        items_conflicting += 1;
                        items_skipped += 1;
                        continue;
                    }
                    let lacked_password = current.password.is_empty();
                    let (updated_item, changed, added_atts, added_pks) =
                        self.merge_missing_1pux_fields(current, entry.draft)?;
                    passwords_added += u64::from(lacked_password && !updated_item.password.is_empty());
                    existing_in_vault[match_idx] = updated_item;
                    if changed {
                        items_updated += 1;
                        attachments_imported += added_atts;
                        passkeys_imported += added_pks;
                    } else {
                        items_skipped += 1;
                    }
                    continue;
                }

                let att_count = entry.draft.attachments.len() as u64;
                let pk_count = entry.draft.passkeys.len() as u64;
                let item = self.with_origin(ItemOrigin::Import, |store| store.put_item(target_vault_id, entry.draft))?;
                if entry.archived {
                    self.with_origin(ItemOrigin::Import, |store| store.archive_item(item.id, true))?;
                    archived += 1;
                }
                passwords_added += u64::from(!item.password.is_empty());
                existing_in_vault.push(item);
                imported += 1;
                attachments_imported += att_count;
                passkeys_imported += pk_count;
            }
        }

        Ok(OnePuxImportReport {
            passwords_added,
            account_name: parsed.account_name,
            imported,
            items_updated,
            items_skipped,
            items_ambiguous,
            items_conflicting,
            archived,
            vaults_created,
            skipped_trashed: parsed.skipped_trashed,
            attachments_imported,
            passkeys_imported,
            attachments_skipped: parsed.attachments_skipped,
        })
    }

    fn merge_missing_1pux_fields(
        &mut self,
        mut current: Item,
        draft: ItemDraft,
    ) -> Result<(Item, bool, u64, u64)> {
        let mut added_atts = 0u64;
        let mut added_pks = 0u64;
        let mut updated_meta = false;

        for att in draft.attachments {
            let duplicate = current
                .attachments
                .iter()
                .any(|a| a.name == att.name && a.size == att.size && a.data_b64 == att.data_b64);
            if !duplicate {
                current = self.with_origin(ItemOrigin::Import, |store| store.add_attachment(current.id, att))?;
                added_atts += 1;
            }
        }

        if current.kind != draft.kind || (!current.username.trim().is_empty()
            && !draft.username.trim().is_empty()
            && !current.username.trim().eq_ignore_ascii_case(draft.username.trim()))
        {
            return Ok((current, added_atts > 0, added_atts, 0));
        }

        if current.username.trim().is_empty() && !draft.username.trim().is_empty() {
            current.username = draft.username;
            updated_meta = true;
        }
        if current.password.is_empty() && !draft.password.is_empty() {
            current.password = draft.password;
            updated_meta = true;
        }
        if current.totp_uri.is_none()
            && let Some(new_totp) = draft.totp_uri
        {
            current.totp_uri = Some(new_totp);
            updated_meta = true;
        }
        for url in draft.urls {
            let trimmed = url.trim();
            if !trimmed.is_empty()
                && !current
                    .urls
                    .iter()
                    .any(|u| u.trim().eq_ignore_ascii_case(trimmed))
            {
                current.urls.push(trimmed.to_string());
                updated_meta = true;
            }
        }
        if current.notes.trim().is_empty() && !draft.notes.trim().is_empty() {
            current.notes = draft.notes;
            updated_meta = true;
        }
        for field in draft.custom_fields {
            if !current.custom_fields.contains(&field) {
                current.custom_fields.push(field);
                updated_meta = true;
            }
        }
        for tag in draft.tags {
            let trimmed = tag.trim();
            if !trimmed.is_empty()
                && !current
                    .tags
                    .iter()
                    .any(|t| t.trim().eq_ignore_ascii_case(trimmed))
            {
                current.tags.push(trimmed.to_string());
                updated_meta = true;
            }
        }
        for pk in draft.passkeys {
            match merge_key(&mut current.passkeys, pk, &current.tags)? {
                KeyMerge::Added => added_pks += 1,
                KeyMerge::DateRepaired => (),
                KeyMerge::Unchanged => continue,
            }
            updated_meta = true;
        }

        if updated_meta {
            let updated_draft = ItemDraft {
                id: Some(current.id),
                kind: current.kind,
                title: current.title.clone(),
                urls: current.urls.clone(),
                username: current.username.clone(),
                password: current.password.clone(),
                totp_uri: current.totp_uri.clone(),
                notes: current.notes.clone(),
                custom_fields: current.custom_fields.clone(),
                tags: current.tags.clone(),
                favorite: current.favorite,
                attachments: current.attachments.clone(),
                passkeys: current.passkeys.clone(),
            };
            current = self.with_origin(ItemOrigin::Import, |store| store.put_item(current.vault_id, updated_draft))?;
        }

        Ok((current, added_atts > 0 || updated_meta, added_atts, added_pks))
    }

    pub fn import_cxf_file(
        &mut self,
        path: &Path,
        target_vault_id: Option<uuid::Uuid>,
    ) -> Result<CxfImportReport> {
        let parsed = parse_cxf_file(path)?;
        self.apply_parsed_cxf(parsed, target_vault_id, false, None, None)
    }

    pub fn import_cxf_json(
        &mut self,
        json_str: &str,
        target_vault_id: Option<uuid::Uuid>,
    ) -> Result<CxfImportReport> {
        let parsed = parse_cxf_json(json_str)?;
        self.apply_parsed_cxf(parsed, target_vault_id, false, None, None)
    }

    pub fn preview_apple_destinations(&self, payload: &str) -> Result<Vec<AppleVaultRoute>> {
        let parsed = parse_cxf_json(payload)?;
        self.apple_destinations(&parsed)
    }

    fn apple_destinations(&self, parsed: &ParsedCxf) -> Result<Vec<AppleVaultRoute>> {
        use AppleVaultTarget::*;
        let vaults = self.member_vaults()?;
        let writable = self.list_vaults()?.into_iter().filter(|v| v.role.can_write())
            .map(|v| v.id).collect::<HashSet<_>>();
        let personal = match vaults.iter().find(|v| v.kind == VaultKind::Personal) {
            Some(v) if !writable.contains(&v.id) => ReadOnly,
            vault => Personal(vault.map(|v| v.id)),
        };
        let mut counts = std::collections::BTreeMap::new();
        for entry in &parsed.items {
            if entry.draft.kind == ItemKind::Login {
                *counts.entry(entry.collection_name.clone()).or_insert(0u64) += 1;
            }
        }
        let mut routes = Vec::new();
        for (source, entries) in counts {
            let target = match transfer_destination(source.as_deref(), &parsed.ambiguous_collections, &vaults, &writable) {
                Unassigned => personal.clone(),
                Missing => {
                    let name = source.as_deref().unwrap_or_default().trim().to_lowercase();
                    if matches!(name.as_str(), "personal" | "personnel" | "private" | "privé") {
                        personal.clone()
                    } else if self.apple_import_vault_kind()?.is_some() {
                        Create
                    } else {
                        personal.clone()
                    }
                }
                destination => destination,
            };
            routes.push(AppleVaultRoute { source, entries, target });
        }
        Ok(routes)
    }

    // A pairing row can outlive a revocation. Require the exact key pair to still
    // own Personal. A membership signed by somebody else cannot establish pairing.
    fn linked_import_devices(&self) -> Result<Vec<IdentityPublic>> {
        let actor = self.actor()?;
        ensure_own_devices(&self.conn)?;
        let mut devices = Vec::new();
        for vault in self.member_vaults()? {
            if vault.kind != VaultKind::Personal || vault.role != Role::Owner {
                continue;
            }
            for member in self.active_members(vault.id)? {
                if member.ed25519 == actor || member.role != Role::Owner {
                    continue;
                }
                let paired: bool = self.conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM own_device WHERE ed25519 = ?1 AND x25519 = ?2)",
                    params![member.ed25519.as_slice(), member.x25519.as_slice()],
                    |row| row.get(0),
                )?;
                let device = IdentityPublic { ed25519: member.ed25519, x25519: member.x25519 };
                if (paired || member.signer_ed25519 == actor) && !devices.contains(&device) {
                    devices.push(device);
                }
            }
        }
        Ok(devices)
    }

    fn apple_import_vault_kind(&self) -> Result<Option<VaultKind>> {
        if self.company_anchor()?.is_some() {
            return Ok(None);
        }
        if self.own_devices()?.len() > 1 {
            // The signed kind excludes this vault from automatic grants on every peer.
            return Ok((!self.linked_import_devices()?.is_empty()).then_some(VaultKind::Imported));
        }
        // A legacy phone may still share Personal without a local pairing record.
        // Never mistake that for a standalone device and create a local-only shared vault.
        for vault in self.member_vaults()? {
            if vault.kind == VaultKind::Personal && self.active_members(vault.id)?.len() > 1 {
                return Ok(None);
            }
        }
        let configured: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='full_access')",
            [], |row| row.get(0),
        )?;
        if configured && self.conn.query_row("SELECT EXISTS(SELECT 1 FROM full_access)", [], |row| row.get::<_, bool>(0))? {
            return Ok(None);
        }
        Ok(Some(VaultKind::Shared))
    }

    /// Apple hands off a live credential. Check every key before writing the first entry.
    pub fn import_apple_exchange(
        &mut self,
        payload: &str,
        target_vault_id: Option<uuid::Uuid>,
    ) -> Result<CxfImportReport> {
        let parsed = parse_cxf_json(payload)?;
        for entry in &parsed.items {
            for key in &entry.draft.passkeys {
                crate::passkey::validate_transferred_key(key)?;
            }
        }
        if target_vault_id.is_none() && parsed.source_accounts != 1 {
            return Err(Error::Message("Select one source account".into()));
        }
        let routes = if target_vault_id.is_none() {
            Some(self.apple_destinations(&parsed)?)
        } else {
            None
        };
        self.apply_parsed_cxf(parsed, target_vault_id, true, None, routes)
    }

    pub fn export_cxf_json(
        &self,
        target_vault_id: Option<uuid::Uuid>,
        account_label: Option<&str>,
    ) -> Result<CxfExportResult> {
        let vaults = self.list_vaults()?;
        if vaults.iter().any(|v| {
            target_vault_id.is_none_or(|tv| tv == v.id) && !v.role.can_reveal_secret()
        }) {
            return Err(Error::AccessDenied);
        }
        let selected_vaults: Vec<VaultInfo> = vaults
            .into_iter()
            .filter(|v| target_vault_id.is_none_or(|tv| tv == v.id))
            .collect();
        let items = match target_vault_id {
            Some(vid) => self.list_items(vid)?,
            None => self.list_all_items()?,
        };
        let identity = self.identity()?;
        let label = account_label
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("LocalVault");
        build_cxf_export_json(
            &identity.ed25519,
            label,
            "",
            &selected_vaults,
            &items,
        )
    }

    /// Incoming device transfers can only enrich a single account's known vaults.
    pub fn import_credential_exchange(&mut self, payload: &str) -> Result<CxfImportReport> {
        let parsed = parse_cxf_json(payload)?;
        if parsed.source_accounts != 1 {
            return Err(Error::Message("Select one source account".into()));
        }
        self.apply_parsed_cxf(parsed, None, true, None, None)
    }

    /// Return only the provider keys persisted or already present. A deferred
    /// item stays in the provider queue and is never acknowledged by mistake.
    pub fn import_provider_passkeys(&mut self, payload: &str) -> Result<Vec<(String, String)>> {
        let parsed = parse_cxf_json(payload)?;
        let mut stored = Vec::new();
        self.apply_parsed_cxf(parsed, None, false, Some(&mut stored), None)?;
        Ok(stored)
    }

    fn apply_parsed_cxf(
        &mut self,
        parsed: ParsedCxf,
        target_vault_id: Option<uuid::Uuid>,
        transfer: bool,
        mut provider_keys: Option<&mut Vec<(String, String)>>,
        apple_routes: Option<Vec<AppleVaultRoute>>,
    ) -> Result<CxfImportReport> {
        let mut destinations = apple_routes.map(|routes| routes.into_iter()
            .map(|route| (route.source, route.target)).collect::<HashMap<_, _>>());
        let default_vault = match (target_vault_id, transfer) {
            (Some(id), _) => Some(id),
            (None, false) => Some(self.ensure_personal_vault()?),
            (None, true) => None,
        };
        let vaults = self.list_vaults()?;
        let mut writable_vaults: HashSet<uuid::Uuid> = vaults.iter()
            .filter(|v| v.role.can_write())
            .map(|v| v.id)
            .collect();
        if default_vault.is_some_and(|id| !writable_vaults.contains(&id)) {
            return Err(Error::AccessDenied);
        }
        let mut vaults_created = Vec::new();
        let mut all_existing = self.list_all_items()?;
        all_existing.extend(self.list_archived_items()?);
        // Direct transfers must detect existing credentials even in read-only shares.
        if !transfer {
            all_existing.retain(|item| writable_vaults.contains(&item.vault_id)
                && target_vault_id.is_none_or(|id| id == item.vault_id));
        }
        let mut passwords_added = 0u64;
        let mut totps_added = 0u64;
        let mut items_created = 0u64;
        let mut items_updated = 0u64;
        let mut deferrals = CxfDeferrals::default();
        let mut passkeys_imported = 0u64;
        let mut passkeys_skipped = 0u64;
        let mut passkeys_repeated = 0u64;
        let mut seen_keys = HashSet::new();
        let key_identity = |key: &Passkey| (key.rp_id.to_ascii_lowercase(), normalize_b64url_str(&key.credential_id));
        let mut passkey_dates_repaired = 0u64;
        let mut passkeys_unmatched = 0u64;
        let mut passkeys_vault_deferred = 0u64;
        let total_items = parsed.items.len() as u64;

        let mut review = Vec::new();
        for mut entry in parsed.items {
            let record = |draft: &ItemDraft, reason| {
                let label = draft.urls.iter().find_map(|url| crate::model::normalize_host(url))
                    .unwrap_or_else(|| draft.title.chars().filter(|ch| !ch.is_control()).take(100).collect());
                (label, entry.collection_name.clone().unwrap_or_default(), draft.passkeys.len() as u64, reason)
            };
            if entry.draft.totp_uri.as_ref().is_some_and(|uri| crate::totp::totp_now(uri).is_err()) {
                review.push(record(&entry.draft, "invalid_totp"));
                deferrals.invalid_totp += 1;
                continue;
            }
            // The macOS provider retains incomplete records for a later retry.
            if provider_keys.is_some() {
                let [key] = entry.draft.passkeys.as_slice() else { continue };
                if matching_key(&[], key).is_err() {
                    continue;
                }
            } else {
                let repeated = unique_keys(&mut entry.draft)?;
                passkeys_skipped += repeated;
                passkeys_repeated += repeated;
            }
            let key_count = entry.draft.passkeys.len() as u64;
            let name = entry.collection_name.as_deref().unwrap_or("").trim();
            let reviewed = destinations.is_some()
                && (!name.is_empty() || !entry.draft.username.trim().is_empty());
            let resolved_vault_id = if let Some(vid) = target_vault_id {
                vid
            } else if transfer {
                use AppleVaultTarget::*;
                if entry.draft.kind != ItemKind::Login {
                    review.push(record(&entry.draft, "unsupported"));
                    deferrals.unsupported += 1;
                    continue;
                }
                let destination = match &destinations {
                    Some(routes) => routes.get(&entry.collection_name).cloned().ok_or(Error::AmbiguousImport)?,
                    None => transfer_destination(entry.collection_name.as_deref(), &parsed.ambiguous_collections, &vaults, &writable_vaults),
                };
                match destination {
                    Existing(id) | Personal(Some(id)) => id,
                    Personal(None) => {
                        let id = self.ensure_personal_vault()?;
                        writable_vaults.insert(id);
                        id
                    }
                    Create => {
                        // An existing login in another vault must not leave an empty vault behind.
                        if !matches!(cxf_match(&all_existing, &entry.draft, None, true, reviewed.then_some(&writable_vaults)), CxfMatch::New) {
                            passkeys_unmatched += key_count;
                            review.push(record(&entry.draft, "unmatched_login"));
                            deferrals.unmatched_login += 1;
                            continue;
                        }
                        let kind = self.apple_import_vault_kind()?.ok_or(Error::AccessDenied)?;
                        let id = self.create_vault_inner(name, kind)?;
                        writable_vaults.insert(id);
                        if let Some(routes) = &mut destinations {
                            routes.insert(entry.collection_name.clone(), Existing(id));
                        }
                        id
                    }
                    Unassigned => {
                        passkeys_vault_deferred += key_count;
                        review.push(record(&entry.draft, "unassigned"));
                        deferrals.unassigned += 1;
                        continue;
                    }
                    Missing => {
                        passkeys_vault_deferred += key_count;
                        review.push(record(&entry.draft, "missing_vault"));
                        deferrals.missing_vault += 1;
                        continue;
                    }
                    Ambiguous => {
                        passkeys_vault_deferred += key_count;
                        review.push(record(&entry.draft, "ambiguous_vault"));
                        deferrals.ambiguous_vault += 1;
                        continue;
                    }
                    ReadOnly => {
                        passkeys_vault_deferred += key_count;
                        review.push(record(&entry.draft, "read_only"));
                        deferrals.read_only += 1;
                        continue;
                    }
                }
            } else if !name.is_empty() {
                self.resolve_1pux_target_vault(name, "", &mut vaults_created)?
            } else if entry.collection_name.is_none() {
                default_vault.ok_or(Error::AmbiguousImport)?
            } else {
                passkeys_vault_deferred += key_count;
                review.push(record(&entry.draft, "ambiguous_vault"));
                deferrals.ambiguous_vault += 1;
                continue;
            };
            let draft = entry.draft;
            let matched_idx = if transfer || provider_keys.is_some() {
                match cxf_match(&all_existing, &draft, Some(resolved_vault_id), transfer, reviewed.then_some(&writable_vaults)) {
                    CxfMatch::Existing(index) => Some(index),
                    CxfMatch::New if target_vault_id.is_none() => None,
                    // Selecting one key must never create a second login, even on a stale device.
                    outcome => {
                        let reason = match outcome {
                            CxfMatch::Deferred(reason) => reason,
                            _ => "no_login",
                        };
                        passkeys_unmatched += key_count;
                        review.push(record(&draft, reason));
                        deferrals.unmatched_login += 1;
                        continue;
                    }
                }
            } else {
                let scoped = target_vault_id.is_some() || entry.collection_name.is_some();
                find_item(&all_existing, &draft, scoped.then_some(resolved_vault_id), false)?
            };

            let receipt = if provider_keys.is_some() {
                let [key] = draft.passkeys.as_slice() else { continue };
                if let Some(index) = matched_idx
                    && matching_key(&all_existing[index].passkeys, key).is_err()
                {
                    continue;
                }
                Some((key.rp_id.clone(), key.credential_id.clone()))
            } else {
                None
            };
            if let Some(idx) = matched_idx {
                if all_existing[idx].vault_id != resolved_vault_id {
                    return Err(Error::AmbiguousImport);
                }
                let mut existing = all_existing[idx].clone();
                // Only a scoped, key-only file can supplement an archived credential.
                // Live transfers never edit archives, linked entries, or ambiguous accounts.
                if existing.link_id.is_some() || (existing.archived && (transfer
                    || (target_vault_id.is_none() && entry.collection_name.is_none())
                    || draft.passkeys.is_empty() || !draft.password.is_empty() || draft.totp_uri.is_some()))
                {
                    passkeys_unmatched += key_count;
                    review.push(record(&draft, "protected"));
                    deferrals.unmatched_login += 1;
                    continue;
                }
                let mut changed = false;

                for pk in draft.passkeys {
                    // Only classify repeats after matching. Never bypass conflict or date checks.
                    let first_occurrence = seen_keys.insert(key_identity(&pk));
                    match merge_key(&mut existing.passkeys, pk, &existing.tags)? {
                        KeyMerge::Added => passkeys_imported += 1,
                        KeyMerge::DateRepaired => passkey_dates_repaired += 1,
                        KeyMerge::Unchanged => {
                            passkeys_skipped += 1;
                            passkeys_repeated += u64::from(!first_occurrence);
                            continue;
                        }
                    }
                    changed = true;
                }

                // Backfill missing fields without overwriting existing user data
                if existing.username.trim().is_empty() && !draft.username.trim().is_empty() {
                    existing.username = draft.username;
                    changed = true;
                }
                if existing.password.is_empty() && !draft.password.is_empty() {
                    existing.password = draft.password;
                    passwords_added += 1;
                    changed = true;
                }
                if existing.totp_uri.is_none() && draft.totp_uri.is_some() {
                    existing.totp_uri = draft.totp_uri;
                    totps_added += 1;
                    changed = true;
                }
                if existing.urls.is_empty() && !draft.urls.is_empty() {
                    existing.urls = draft.urls;
                    changed = true;
                }

                if changed {
                    let updated_draft = ItemDraft {
                        id: Some(existing.id),
                        kind: existing.kind,
                        title: existing.title.clone(),
                        urls: existing.urls.clone(),
                        username: existing.username.clone(),
                        password: existing.password.clone(),
                        totp_uri: existing.totp_uri.clone(),
                        notes: existing.notes.clone(),
                        custom_fields: existing.custom_fields.clone(),
                        tags: existing.tags.clone(),
                        favorite: existing.favorite,
                        attachments: existing.attachments.clone(),
                        passkeys: existing.passkeys.clone(),
                    };
                    let saved = self.with_origin(ItemOrigin::Import, |store| store.put_item(existing.vault_id, updated_draft))?;
                    all_existing[idx] = saved;
                    items_updated += 1;
                }
            } else {
                let pk_count = draft.passkeys.len() as u64;
                seen_keys.extend(draft.passkeys.iter().map(key_identity));
                let saved = self.with_origin(ItemOrigin::Import, |store| store.put_item(resolved_vault_id, draft))?;
                passwords_added += u64::from(!saved.password.is_empty());
                totps_added += u64::from(saved.totp_uri.is_some());
                all_existing.push(saved);
                items_created += 1;
                passkeys_imported += pk_count;
            }
            if let (Some(keys), Some(receipt)) = (provider_keys.as_deref_mut(), receipt) {
                keys.push(receipt);
            }
        }

        // Each received occurrence has exactly one outcome, even on a partial import.
        let passkeys_deferred = parsed.passkeys_count
            - passkeys_imported - passkeys_skipped - passkey_dates_repaired;
        Ok(CxfImportReport {
            review,
            passkeys_count: parsed.passkeys_count,
            passkey_dates_repaired,
            passkeys_repeated,
            passkeys_deferred,
            passkeys_unmatched,
            passkeys_vault_deferred,
            passwords_added,
            totps_added,
            exporter: parsed.exporter,
            items_created,
            items_updated,
            passkeys_imported,
            passkeys_skipped,
            total_items,
            items_deferred: deferrals.total(),
            deferrals,
        })
    }

    fn resolve_1pux_target_vault(
        &mut self,
        name: &str,
        vault_type: &str,
        vaults_created: &mut Vec<String>,
    ) -> Result<uuid::Uuid> {
        let lower = name.trim().to_lowercase();
        let is_personal = vault_type.eq_ignore_ascii_case("P")
            || matches!(lower.as_str(), "personal" | "personnel" | "private" | "privé");
        if is_personal {
            return self.ensure_personal_vault();
        }
        let existing = self.list_vaults()?;
        let mut matches = existing.iter().filter(|vault| vault.name.trim().to_lowercase() == lower);
        if let Some(found) = matches.next() {
            if matches.next().is_some() {
                return Err(Error::Message("Several vaults have this name. Select a destination before importing.".into()));
            }
            self.ensure_can_write_vault(found.id)?;
            return Ok(found.id);
        }
        let clean_name = if name.trim().is_empty() {
            "Import 1Password"
        } else {
            name.trim()
        };
        let created_id = self.create_vault(clean_name, VaultKind::Shared)?;
        vaults_created.push(clean_name.to_string());
        Ok(created_id)
    }

    pub fn watermarks(&self) -> Result<Vec<Watermark>> {
        let mut stmt = self
            .conn
            .prepare("SELECT vault_id, actor_ed25519, hlc_ts, hlc_counter FROM ops_log")?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, Vec<u8>>(0)?,
                row.get::<_, Vec<u8>>(1)?,
                get_u64(row, 2)?,
                row.get::<_, u32>(3)?,
            ))
        })?;
        let mut best: HashMap<(uuid::Uuid, [u8; 32]), (u64, u32)> = HashMap::new();
        for row in rows {
            let (vault, actor, ts, counter) = row?;
            let vault_id = uuid_of(vault)?;
            let actor = as_array::<32>(actor)?;
            let slot = best.entry((vault_id, actor)).or_insert((0, 0));
            if (ts, counter) > *slot {
                *slot = (ts, counter);
            }
        }
        Ok(best
            .into_iter()
            .map(|((vault_id, actor), (ts, counter))| Watermark {
                vault_id,
                actor,
                ts,
                counter,
            })
            .collect())
    }

    pub fn export_ops_since(
        &self,
        vault_ids: &[uuid::Uuid],
        watermarks: &[Watermark],
    ) -> Result<SyncBundle> {
        let mut bundle = SyncBundle::default();
        let marks: HashMap<(uuid::Uuid, [u8; 32]), (u64, u32)> = watermarks
            .iter()
            .map(|mark| ((mark.vault_id, mark.actor), (mark.ts, mark.counter)))
            .collect();
        for vault_id in vault_ids {
            match self.vault_record(*vault_id) {
                Ok(vault) => bundle.vaults.push(vault),
                Err(Error::VaultNotFound) => continue,
                Err(err) => return Err(err),
            }
            bundle.members.extend(self.all_members(*vault_id)?);
            bundle.wrapped_keys.extend(self.all_wraps(*vault_id)?);
            bundle.labels.extend(self.labels_for(*vault_id)?);
            bundle.transfers.extend(self.transfers_for(*vault_id)?);
            bundle.vault_details.extend(self.vault_details_for(*vault_id)?);
            for op in self.all_ops(*vault_id)? {
                let after = match marks.get(&(op.vault_id, op.actor)) {
                    Some((ts, counter)) => {
                        op.hlc.ts > *ts || (op.hlc.ts == *ts && op.hlc.counter > *counter)
                    }
                    None => true,
                };
                if after {
                    bundle.ops.push(op);
                }
            }
        }
        Ok(bundle)
    }

    pub fn apply_remote_ops(&mut self, bundle: &SyncBundle) -> Result<ApplyReport> {
        let me = self.actor()?;
        let tx = self.conn.transaction()?;
        let mut report = ApplyReport::default();
        let mut ts = self.hlc_ts;
        let mut counter = self.hlc_counter;
        let mut revoked_for_me: Vec<uuid::Uuid> = Vec::new();
        let mut trusted: HashMap<uuid::Uuid, Trust> = HashMap::new();
        let mut first_sight: HashSet<uuid::Uuid> = HashSet::new();
        let vault_ids = bundle_vault_ids(bundle);
        for vault_id in &vault_ids {
            if load_vault(&tx, *vault_id)?.is_none() {
                first_sight.insert(*vault_id);
            }
            trusted.insert(*vault_id, vault_trust(&tx, bundle, *vault_id)?);
        }
        let mut deferred_vaults = Vec::new();
        for vault in &bundle.vaults {
            verify(
                vault.signer_ed25519_ok(),
                &vault_message(vault),
                &vault.signature,
            )?;
            let trust = trusted.get(&vault.id).ok_or(Error::AccessDenied)?;
            if !trust.admits(&vault.signer_ed25519)? {
                deferred_vaults.push(vault);
                continue;
            }
            apply_vault_record(&tx, bundle, vault)?;
        }
        // Administrator appointments first: once a vault has one, the rest of the bundle is
        // checked against its administrators.
        let (appointments, changes): (Vec<&MemberRecord>, Vec<&MemberRecord>) = bundle
            .members
            .iter()
            .partition(|member| member.role.is_principal() && !member.removed);
        for member in appointments {
            verify(
                &member.signer_ed25519,
                &member_message(member),
                &member.signature,
            )?;
            let allowed = match trusted.get(&member.vault_id).ok_or(Error::AccessDenied)? {
                Trust::Protected(admins) => {
                    (admins.contains(&member.signer_ed25519)
                        || (first_sight.contains(&member.vault_id)
                            && admins.contains(&member.ed25519)))
                        && newer_member(&tx, member, admins)?
                }
                // Only the creator may protect a vault that has no administrator yet.
                Trust::Legacy(owners) => {
                    let creator = match load_vault(&tx, member.vault_id)? {
                        Some(vault) => Some(vault.creator_ed25519),
                        None => bundle
                            .vaults
                            .iter()
                            .find(|vault| vault.id == member.vault_id)
                            .map(|vault| vault.creator_ed25519),
                    };
                    owners.contains(&member.signer_ed25519)
                        && creator == Some(member.signer_ed25519)
                }
            };
            if !allowed || stale_reactivation(&tx, bundle, member)? || x25519_taken(&tx, member)? {
                continue;
            }
            insert_member(&tx, member)?;
            observe_member_clock(&mut ts, &mut counter, member);
        }
        for vault_id in &vault_ids {
            let admins = db_admins(&tx, *vault_id)?;
            if !admins.is_empty() {
                trusted.insert(*vault_id, Trust::Protected(admins));
            }
        }
        let mut managers = vault_managers(&tx, &vault_ids)?;
        for vault in deferred_vaults {
            let trust = trusted.get(&vault.id).ok_or(Error::AccessDenied)?;
            if trust.admits(&vault.signer_ed25519)? {
                apply_vault_record(&tx, bundle, vault)?;
            }
        }
        // What the owner signed goes first: it may name the administrators who signed the rest.
        for by_owner in [true, false] {
            if !by_owner {
                managers = vault_managers(&tx, &vault_ids)?;
            }
            for member in &changes {
                let trust = trusted.get(&member.vault_id).ok_or(Error::AccessDenied)?;
                let signed_by_owner = matches!(trust, Trust::Protected(admins) if admins.contains(&member.signer_ed25519));
                if signed_by_owner != by_owner {
                    continue;
                }
                verify(
                    &member.signer_ed25519,
                    &member_message(member),
                    &member.signature,
                )?;
                let by_manager = !signed_by_owner
                    && trust.is_protected()
                    && managers
                        .get(&member.vault_id)
                        .is_some_and(|keys| keys.contains(&member.signer_ed25519));
                if by_manager {
                    // An administrator only handles the limited roles, never the owner nor
                    // another administrator.
                    let stored = load_member(&tx, member.vault_id, &member.ed25519)?;
                    let stored_limited = stored.as_ref().is_none_or(|stored| stored.role.is_limited());
                    // Or leaving the vault itself.
                    let leaves = member.ed25519 == member.signer_ed25519
                        && member.removed
                        && stored.as_ref().is_some_and(|stored| stored.role == member.role);
                    if !leaves && (!member.role.is_limited() || !stored_limited) {
                        continue;
                    }
                } else if !trust.admits(&member.signer_ed25519)? {
                    continue;
                }
                if let Trust::Protected(admins) = trust
                    && !newer_member(&tx, member, admins)?
                {
                    continue;
                }
                if stale_reactivation(&tx, bundle, member)? || x25519_taken(&tx, member)? {
                    continue;
                }
                insert_member(&tx, member)?;
                observe_member_clock(&mut ts, &mut counter, member);
                if member.ed25519 == me && member.removed {
                    revoked_for_me.push(member.vault_id);
                }
            }
        }
        for wrapped in &bundle.wrapped_keys {
            verify(
                &wrapped.signer_ed25519,
                &wrap_message(wrapped),
                &wrapped.signature,
            )?;
            let trust = trusted.get(&wrapped.vault_id).ok_or(Error::AccessDenied)?;
            if !trust.admits(&wrapped.signer_ed25519)?
                && !(admitted(trust, &managers, wrapped.vault_id, &wrapped.signer_ed25519)?
                    && manager_may_wrap(&tx, wrapped)?)
            {
                continue;
            }
            insert_wrap(&tx, wrapped)?;
        }
        for label in &bundle.labels {
            verify(
                &label.signer_ed25519,
                &label_message(label),
                &label.signature,
            )?;
            let trust = trusted.get(&label.vault_id).ok_or(Error::AccessDenied)?;
            if !trust.admits(&label.signer_ed25519)?
                && !(admitted(trust, &managers, label.vault_id, &label.signer_ed25519)?
                    && load_member(&tx, label.vault_id, &label.ed25519)?
                        .is_some_and(|member| member.role.is_limited()))
            {
                continue;
            }
            insert_label(&tx, label)?;
        }
        if !bundle.vault_details.is_empty() {
            ensure_vault_details(&tx)?;
        }
        for details in &bundle.vault_details {
            // A record that fails a check is left out: it never stops the rest of the sync.
            if verify(
                &details.signer_ed25519,
                &vault_details_message(details),
                &details.signature,
            )
            .is_err()
                || !vault_details_valid(&details.name, &details.icon, &details.description)
            {
                continue;
            }
            let Some(trust) = trusted.get(&details.vault_id) else {
                continue;
            };
            if !admitted(trust, &managers, details.vault_id, &details.signer_ed25519)
                .unwrap_or(false)
                || load_vault(&tx, details.vault_id)?.is_none()
            {
                continue;
            }
            // Counted as a change so the other connected devices receive it right away.
            if insert_vault_details(&tx, details)? {
                report.applied_ops += 1;
            }
        }
        for record in &bundle.transfers {
            verify(
                &record.signer_ed25519,
                &transfer_message(record),
                &record.signature,
            )?;
            let admins = db_admins(&tx, record.vault_id)?;
            if admins.is_empty() {
                continue;
            }
            let stored = load_transfer(&tx, record.transfer_id)?;
            if transfer_step_allowed(record, stored.as_ref(), &admins) {
                insert_transfer(&tx, record)?;
            }
        }
        for op in &bundle.ops {
            verify(&op.actor, &op_message(op), &op.signature)?;
            let Some(member) = load_member(&tx, op.vault_id, &op.actor)? else {
                // A protected vault may not have checked this author's membership yet.
                if trusted.get(&op.vault_id).is_some_and(Trust::is_protected) {
                    continue;
                }
                return Err(Error::AccessDenied);
            };
            if !member.role.can_write() {
                return Err(Error::AccessDenied);
            }
            if member.removed {
                let removal = (member.removal_ts, member.removal_counter);
                let op_clock = (op.hlc.ts, op.hlc.counter);
                if op_clock > removal {
                    return Err(Error::AccessDenied);
                }
            }
            if let Some(existing) = load_op(&tx, op.op_id)? {
                if existing.payload != op.payload || existing.signature != op.signature {
                    return Err(Error::Corrupt);
                }
                continue;
            }
            if let Some(current) = load_item(&tx, op.item_id)? {
                if current.hlc == op.hlc && current.payload != op.payload {
                    return Err(Error::Clock);
                }
                if current.hlc != op.hlc && current.payload != op.payload {
                    let (winner, loser) = if op.hlc.sort_key() >= current.hlc.sort_key() {
                        (op.hlc, current.hlc)
                    } else {
                        (current.hlc, op.hlc)
                    };
                    report.conflicts.push(Conflict {
                        item_id: op.item_id,
                        winner,
                        loser,
                    });
                }
                insert_op(&tx, op)?;
                if op.hlc.sort_key() >= current.hlc.sort_key() {
                    force_item(&tx, op)?;
                }
            } else {
                insert_op(&tx, op)?;
                force_item(&tx, op)?;
            }
            if op.hlc.ts > ts || (op.hlc.ts == ts && op.hlc.counter > counter) {
                ts = op.hlc.ts;
                counter = op.hlc.counter;
            }
            report.applied_ops += 1;
        }
        for vault_id in &revoked_for_me {
            tx.execute(
                "DELETE FROM wrapped_keys WHERE vault_id = ?1",
                params![vault_id.as_bytes().as_slice()],
            )?;
        }
        write_clock(&tx, ts, counter)?;
        tx.commit()?;
        self.hlc_ts = ts;
        self.hlc_counter = counter;
        if !revoked_for_me.is_empty()
            && let Some(unlocked) = self.unlocked.as_mut()
        {
            unlocked
                .deks
                .retain(|(vid, _), _| !revoked_for_me.contains(vid));
        }
        self.refresh_deks()?;
        self.reanchor_admin_records()?;
        self.renew_keys_after_removals()?;
        if bundle.vaults.iter().any(|vault| vault.kind == VaultKind::Imported) {
            self.relay_imported_vaults()?;
        }
        self.reconcile_full_access();
        Ok(report)
    }

    // Two phones may each be paired only to the same desktop. Relay a new vault
    // only when the linked creator admitted this device, never from a guest share.
    fn relay_imported_vaults(&mut self) -> Result<()> {
        let devices = self.linked_import_devices()?;
        if devices.len() < 2 {
            return Ok(());
        }
        let actor = self.actor()?;
        for vault in self.member_vaults()? {
            if vault.kind != VaultKind::Imported || vault.role != Role::Admin {
                continue;
            }
            let creator = self.vault_record(vault.id)?.creator_ed25519;
            let members = self.all_members(vault.id)?;
            let linked_creator = members.iter().any(|member| {
                member.ed25519 == creator && !member.removed && member.role == Role::Admin
                    && devices.iter().any(|device| device.ed25519 == creator && device.x25519 == member.x25519)
            });
            if !linked_creator || !members.iter().any(|m| m.ed25519 == actor && m.signer_ed25519 == creator) {
                continue;
            }
            for device in &devices {
                // A previous membership, including a revocation, takes precedence.
                if !members.iter().any(|m| m.ed25519 == device.ed25519 || m.x25519 == device.x25519) {
                    self.invite_unchecked(vault.id, device, Role::Admin)?;
                }
            }
        }
        Ok(())
    }

    pub fn export_backup(&self, passphrase: &str) -> Result<Vec<u8>> {
        let snapshot = self.snapshot()?;
        let mut json =
            serde_json::to_vec(&snapshot).map_err(|err| Error::Message(err.to_string()))?;
        let salt = random_bytes::<16>()?;
        let mut kek = self.kdf.derive(passphrase, &salt)?;
        let nonce = random_bytes::<24>()?;
        let cipher = aead_encrypt(&kek, &nonce, b"localvault-backup-v1", &json)?;
        json.zeroize();
        zeroize_key(&mut kek);
        let mut out = Vec::new();
        out.extend_from_slice(b"LVBK");
        out.push(1);
        out.extend_from_slice(&self.kdf.memory_kib.to_le_bytes());
        out.extend_from_slice(&self.kdf.iterations.to_le_bytes());
        out.extend_from_slice(&self.kdf.parallelism.to_le_bytes());
        out.extend_from_slice(&salt);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&cipher);
        Ok(out)
    }

    /// Exports an LVBK v2 backup padded to 256 KiB multiples so it can be written
    /// automatically in the background (without prompting for the master password)
    /// and later restored with either the master password or the printed recovery code.
    pub fn export_auto_backup(&self) -> Result<Vec<u8>> {
        let unlocked = self.unlocked()?;
        let mut identity = [0u8; 64];
        identity[..32].copy_from_slice(&unlocked.signing_seed[..]);
        identity[32..].copy_from_slice(&unlocked.exchange_seed[..]);
        let mut backup_key = derive_backup_v2_key(&identity)?;
        identity.zeroize();

        let snapshot = self.snapshot()?;
        let mut json =
            serde_json::to_vec(&snapshot).map_err(|err| Error::Message(err.to_string()))?;
        let plain_len = u32::try_from(json.len())
            .map_err(|_| Error::Message("sauvegarde trop volumineuse".into()))?;
        let padded_len = padded_backup_len(json.len());
        json.resize(padded_len, 0u8);

        let payload_nonce = random_bytes::<24>()?;
        let header = BackupV2Header {
            salt: snapshot.salt.clone(),
            memory_kib: snapshot.memory_kib,
            iterations: snapshot.iterations,
            parallelism: snapshot.parallelism,
            master_identity_nonce: snapshot.identity_nonce.clone(),
            master_identity_ct: snapshot.identity_ct.clone(),
            recovery_slot: snapshot.recovery_slot.clone(),
            payload_nonce: payload_nonce.to_vec(),
            plain_len,
        };
        let header_bytes =
            serde_json::to_vec(&header).map_err(|err| Error::Message(err.to_string()))?;
        let header_len = u32::try_from(header_bytes.len())
            .map_err(|_| Error::Message("en-tête de sauvegarde invalide".into()))?;
        let mut aad = Vec::with_capacity(20 + header_bytes.len());
        aad.extend_from_slice(b"localvault-backup-v2");
        aad.extend_from_slice(&header_bytes);
        let cipher = aead_encrypt(&backup_key, &payload_nonce, &aad, &json);
        json.zeroize();
        zeroize_key(&mut backup_key);
        let cipher = cipher?;

        let mut out = Vec::with_capacity(4 + 1 + 4 + header_bytes.len() + cipher.len());
        out.extend_from_slice(b"LVBK");
        out.push(2);
        out.extend_from_slice(&header_len.to_le_bytes());
        out.extend_from_slice(&header_bytes);
        out.extend_from_slice(&cipher);
        Ok(out)
    }

    pub fn inspect_backup(bytes: &[u8]) -> Result<BackupInfo> {
        if bytes.len() < 5 || &bytes[..4] != b"LVBK" {
            return Err(Error::BadBackup);
        }
        match bytes[4] {
            1 => {
                if bytes.len() < 4 + 1 + 12 + 16 + 24 {
                    return Err(Error::BadBackup);
                }
                Ok(BackupInfo {
                    version: 1,
                    has_recovery_slot: false,
                    size_bytes: bytes.len(),
                })
            }
            2 => {
                let (header, _, _) = parse_backup_v2(bytes)?;
                Ok(BackupInfo {
                    version: 2,
                    has_recovery_slot: header.recovery_slot.is_some(),
                    size_bytes: bytes.len(),
                })
            }
            _ => Err(Error::BadBackup),
        }
    }

    pub fn restore_backup(path: &Path, passphrase: &str, bytes: &[u8]) -> Result<()> {
        if path.exists() {
            return Err(Error::AlreadyExists);
        }
        if bytes.len() < 5 || &bytes[..4] != b"LVBK" {
            return Err(Error::BadBackup);
        }
        let snapshot = match bytes[4] {
            1 => decrypt_backup_v1(passphrase, bytes)?,
            2 => decrypt_backup_v2_with_password(passphrase, bytes, None)?,
            _ => return Err(Error::BadBackup),
        };
        write_restored_snapshot(path, &snapshot)
    }

    /// Restore a v2 file without a recovery kit. Verify the archived second
    /// factor before writing anything, and preserve the original password.
    pub fn restore_password_snapshot(
        path: &Path,
        password: &str,
        bytes: &[u8],
        code: &str,
    ) -> Result<()> {
        if path.exists() {
            return Err(Error::AlreadyExists);
        }
        let snapshot = decrypt_backup_v2_with_password(password, bytes, Some(code))?;
        write_restored_snapshot(path, &snapshot)
    }

    pub fn restore_backup_with_recovery_code(
        path: &Path,
        recovery_code: &str,
        new_master_password: &str,
        bytes: &[u8],
    ) -> Result<()> {
        Self::restore_kit_inner(path, recovery_code, new_master_password, bytes, None)
    }

    /// Validate the authenticator saved in this snapshot before writing any database.
    /// No new secret can be supplied by the caller.
    pub fn restore_kit_snapshot(
        path: &Path,
        recovery_code: &str,
        new_master_password: &str,
        bytes: &[u8],
        code: &str,
    ) -> Result<()> {
        Self::restore_kit_inner(path, recovery_code, new_master_password, bytes, Some(code))
    }

    fn restore_kit_inner(
        path: &Path,
        recovery_code: &str,
        new_master_password: &str,
        bytes: &[u8],
        proof: Option<&str>,
    ) -> Result<()> {
        if path.exists() {
            return Err(Error::AlreadyExists);
        }
        if new_master_password.chars().count() < 8 {
            return Err(Error::Message(
                "le nouveau mot de passe doit contenir au moins 8 caractères".into(),
            ));
        }
        let (header, header_bytes, cipher) = parse_backup_v2(bytes)?;
        let slot = header
            .recovery_slot
            .as_ref()
            .ok_or_else(|| {
                Error::Message("cette sauvegarde ne contient pas de code de récupération".into())
            })?;
        let mut raw = decode_recovery_code(recovery_code).map_err(|_| Error::BadBackup)?;
        let mut rec_key = derive_recovery_key(&raw)?;
        raw.zeroize();
        let rec_nonce = as_array::<24>(slot.nonce.clone()).map_err(|_| Error::BadBackup)?;
        let mut identity_vec = aead_decrypt(
            &rec_key,
            &rec_nonce,
            b"localvault-recovery-identity-v1",
            &slot.identity_ct,
        )
        .map_err(|_| Error::BadBackup)?;
        zeroize_key(&mut rec_key);
        if identity_vec.len() != 64 {
            identity_vec.zeroize();
            return Err(Error::BadBackup);
        }
        let mut identity = Zeroizing::new([0u8; 64]);
        identity.copy_from_slice(&identity_vec);
        identity_vec.zeroize();

        let mut snapshot = decrypt_backup_v2_payload(&identity, &header, header_bytes, cipher)?;
        if let Some(code) = proof {
            verify_snapshot_totp(&mut snapshot, &identity, code)?;
        }
        let kdf = KdfParams {
            memory_kib: snapshot.memory_kib,
            iterations: snapshot.iterations,
            parallelism: snapshot.parallelism,
        };
        let new_salt = random_bytes::<16>()?;
        let mut new_kek = kdf.derive(new_master_password, &new_salt)?;
        let new_nonce = random_bytes::<24>()?;
        let new_ct = aead_encrypt(&new_kek, &new_nonce, b"localvault-identity-v1", &identity[..])?;
        identity.zeroize();
        zeroize_key(&mut new_kek);

        snapshot.salt = new_salt.to_vec();
        snapshot.identity_nonce = new_nonce.to_vec();
        snapshot.identity_ct = new_ct;
        if proof.is_some() {
            return write_restored_snapshot(path, &snapshot);
        }
        // As with an Emergency Kit recovery on this device, the recovery code also resets the
        // account's two-factor code, on every device of the account.
        snapshot.totp_guard = None;
        write_restored_snapshot(path, &snapshot)?;
        let conn = open_conn(path, false)?;
        let reset_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| Error::Corrupt)?
            .as_millis() as u64;
        set_totp_guard_updated_at(&conn, reset_at)
    }

    #[cfg(any(test, feature = "test-utils"))]
    pub fn set_time_ms(&mut self, millis: u64) {
        self.time_override = Some(millis);
    }

    #[cfg(any(test, feature = "test-utils"))]
    pub fn testing_flip_payload(&self, item_id: uuid::Uuid) -> Result<()> {
        let row = self.find_item_row(item_id)?.ok_or(Error::ItemNotFound)?;
        let mut payload = row.payload;
        let last = payload.last_mut().ok_or(Error::Corrupt)?;
        *last ^= 0x01;
        self.conn.execute(
            "UPDATE items SET payload = ?1 WHERE item_id = ?2",
            params![payload, item_id.as_bytes().as_slice()],
        )?;
        Ok(())
    }

    pub(crate) fn ensure_can_write_vault(&self, vault_id: uuid::Uuid) -> Result<()> {
        let role = self.role_of(vault_id)?;
        if !role.can_write() {
            return Err(Error::AccessDenied);
        }
        Ok(())
    }

    pub(crate) fn commit_updated_item(&mut self, mut item: Item) -> Result<Item> {
        item.key_version = self.vault_version(item.vault_id)?;
        let mut ts = self.hlc_ts;
        let mut counter = self.hlc_counter;
        item.updated = Hlc::tick(&mut ts, &mut counter, self.now(), self.actor()?);
        self.commit_item(&item, ts, counter, ItemAction::Edited)?;
        Ok(item)
    }

    fn commit_item(&mut self, item: &Item, ts: u64, counter: u32, action: ItemAction) -> Result<()> {
        let op = self.item_op(item, action)?;
        self.commit_ops(&[op], ts, counter)
    }

    fn item_op(&self, item: &Item, action: ItemAction) -> Result<SignedOp> {
        self.require_open(item.vault_id)?;
        let dek = self.copy_dek(item.vault_id, item.key_version)?;
        let payload = seal_item(&dek, item, Stamp::new(self.write_origin(), action))?;
        self.sign_op(item, payload)
    }

    fn commit_ops(&mut self, ops: &[SignedOp], ts: u64, counter: u32) -> Result<()> {
        let tx = self.conn.transaction()?;
        for op in ops {
            insert_op(&tx, op)?;
            force_item(&tx, op)?;
        }
        write_clock(&tx, ts, counter)?;
        tx.commit()?;
        self.hlc_ts = ts;
        self.hlc_counter = counter;
        Ok(())
    }

    fn snapshot(&self) -> Result<Snapshot> {
        let meta = self.conn.query_row(
            "SELECT salt, memory_kib, iterations, parallelism, identity_nonce, identity_ct, ed25519_pub, x25519_pub, hlc_ts, hlc_counter FROM meta WHERE id = 1",
            [],
            |row| {
                Ok(Snapshot {
                    salt: row.get(0)?,
                    memory_kib: row.get(1)?,
                    iterations: row.get(2)?,
                    parallelism: row.get(3)?,
                    identity_nonce: row.get(4)?,
                    identity_ct: row.get(5)?,
                    ed25519_pub: as_array::<32>(row.get(6)?).map_err(|err| rusqlite::Error::ToSqlConversionFailure(Box::new(err)))?,
                    x25519_pub: as_array::<32>(row.get(7)?).map_err(|err| rusqlite::Error::ToSqlConversionFailure(Box::new(err)))?,
                    hlc_ts: get_u64(row, 8)?,
                    hlc_counter: row.get(9)?,
                    vaults: Vec::new(),
                    members: Vec::new(),
                    wrapped_keys: Vec::new(),
                    ops: Vec::new(),
                    items: Vec::new(),
                    labels: Vec::new(),
                    vault_details: Vec::new(),
                    recovery_slot: None,
                    totp_guard: None,
                })
            },
        )?;
        let mut snapshot = meta;
        snapshot.vaults = self.every_vault()?;
        snapshot.members = self.every_member()?;
        snapshot.wrapped_keys = self.every_wrap()?;
        snapshot.ops = self.every_op()?;
        snapshot.items = self.every_item_op()?;
        snapshot.labels = self.every_label()?;
        snapshot.vault_details = self.every_vault_details()?;
        ensure_recovery_slot(&self.conn)?;
        snapshot.recovery_slot = self
            .conn
            .query_row(
                "SELECT nonce, identity_ct, created_at FROM recovery_slot WHERE id = 1",
                [],
                |row| {
                    Ok(RecoverySlotRecord {
                        nonce: row.get(0)?,
                        identity_ct: row.get(1)?,
                        created_at: get_u64(row, 2)?,
                    })
                },
            )
            .optional()?;
        ensure_totp_guard(&self.conn)?;
        let updated_at = totp_guard_updated_at(&self.conn)?;
        snapshot.totp_guard = self
            .conn
            .query_row(
                "SELECT nonce, secret_ct, created_at, last_used_step FROM totp_guard WHERE id = 1",
                [],
                |row| {
                    Ok(TotpGuardBackup {
                        nonce: row.get(0)?,
                        secret_ct: row.get(1)?,
                        created_at: get_u64(row, 2)?,
                        last_used_step: get_u64(row, 3)?,
                        updated_at,
                    })
                },
            )
            .optional()?;
        Ok(snapshot)
    }

    fn every_vault(&self) -> Result<Vec<VaultRecord>> {
        let mut stmt = self.conn.prepare("SELECT id FROM vaults")?;
        let ids = stmt.query_map([], |row| row.get::<_, Vec<u8>>(0))?;
        let mut vaults = Vec::new();
        for id in ids {
            vaults.push(self.vault_record(uuid_of(id?)?)?);
        }
        Ok(vaults)
    }

    fn every_member(&self) -> Result<Vec<MemberRecord>> {
        let vaults = self.every_vault()?;
        let mut members = Vec::new();
        for vault in vaults {
            members.extend(self.all_members(vault.id)?);
        }
        Ok(members)
    }

    fn every_wrap(&self) -> Result<Vec<WrappedKeyRecord>> {
        let vaults = self.every_vault()?;
        let mut wraps = Vec::new();
        for vault in vaults {
            wraps.extend(self.all_wraps(vault.id)?);
        }
        Ok(wraps)
    }

    fn every_op(&self) -> Result<Vec<SignedOp>> {
        let vaults = self.every_vault()?;
        let mut ops = Vec::new();
        for vault in vaults {
            ops.extend(self.all_ops(vault.id)?);
        }
        Ok(ops)
    }

    fn every_item_op(&self) -> Result<Vec<SignedOp>> {
        let mut stmt = self.conn.prepare(
            "SELECT item_id, vault_id, key_version, payload, hlc_ts, hlc_counter, actor_ed25519, deleted FROM items",
        )?;
        let rows = stmt.query_map([], row_to_stored)?;
        let mut ops = Vec::new();
        for row in rows {
            let stored = row?;
            ops.push(stored_as_op(stored));
        }
        Ok(ops)
    }

    fn sign_vault(&self, mut record: VaultRecord) -> Result<VaultRecord> {
        record.signature = [0; 64];
        record.signature = self.sign_bytes(&vault_message(&record))?;
        Ok(record)
    }

    fn sign_member(&self, mut record: MemberRecord) -> Result<MemberRecord> {
        record.signature = [0; 64];
        record.signature = self.sign_bytes(&member_message(&record))?;
        Ok(record)
    }

    fn sign_wrap(
        &self,
        vault_id: uuid::Uuid,
        key_version: u32,
        member_x25519: [u8; 32],
        dek: &[u8; 32],
    ) -> Result<WrappedKeyRecord> {
        let wrapped = wrap_dek(dek, &member_x25519, vault_id.as_bytes(), key_version)?;
        let mut record = WrappedKeyRecord {
            vault_id,
            key_version,
            member_x25519,
            ephemeral_pub: wrapped.ephemeral_pub,
            nonce: wrapped.nonce,
            ciphertext: wrapped.ciphertext,
            signer_ed25519: self.actor()?,
            signature: [0; 64],
        };
        record.signature = self.sign_bytes(&wrap_message(&record))?;
        Ok(record)
    }

    fn sign_op(&self, item: &Item, payload: Vec<u8>) -> Result<SignedOp> {
        let mut op = SignedOp {
            op_id: random_uuid(),
            vault_id: item.vault_id,
            item_id: item.id,
            actor: item.updated.actor,
            hlc: item.updated,
            key_version: item.key_version,
            deleted: item.deleted,
            payload,
            signature: [0; 64],
        };
        op.signature = self.sign_bytes(&op_message(&op))?;
        Ok(op)
    }

    fn sign_bytes(&self, message: &[u8]) -> Result<[u8; 64]> {
        let unlocked = self.unlocked()?;
        let signing = ed25519_dalek::SigningKey::from_bytes(&unlocked.signing_seed);
        Ok(sign(&signing, message))
    }

    fn cache_dek(&mut self, vault_id: uuid::Uuid, version: u32, dek: [u8; 32]) {
        if let Some(unlocked) = self.unlocked.as_mut() {
            unlocked
                .deks
                .insert((vault_id, version), Zeroizing::new(dek));
        }
    }

    fn copy_dek(&self, vault_id: uuid::Uuid, version: u32) -> Result<[u8; 32]> {
        self.unlocked()?
            .deks
            .get(&(vault_id, version))
            .map(|dek| {
                let mut out = [0u8; 32];
                out.copy_from_slice(&dek[..]);
                out
            })
            .ok_or(Error::NoVaultKey)
    }

    fn decrypt_row(&self, row: &StoredItem) -> Result<Item> {
        self.require_open(row.vault_id)?;
        self.decrypt_row_for_rotation(row)
    }

    /// Decrypts without the app's access rule: only for changing a vault's key, a security step
    /// that shows nothing to the person and must work even in an app the vault is closed to.
    fn decrypt_row_for_rotation(&self, row: &StoredItem) -> Result<Item> {
        let dek = self.copy_dek(row.vault_id, row.key_version)?;
        let (nonce, cipher) = split_payload(&row.payload)?;
        let aad = item_aad(
            row.vault_id.as_bytes(),
            row.item_id.as_bytes(),
            row.key_version,
        );
        let mut plain = aead_decrypt(&dek, &nonce, &aad, cipher)?;
        let item: Item = serde_json::from_slice(&plain).map_err(|_| Error::Corrupt)?;
        plain.zeroize();
        if item.id != row.item_id || item.vault_id != row.vault_id {
            return Err(Error::Corrupt);
        }
        Ok(Item {
            updated: row.hlc,
            key_version: row.key_version,
            deleted: row.deleted,
            ..item
        })
    }

    fn refresh_deks(&mut self) -> Result<()> {
        let x25519 = self.x25519()?;
        let wraps = self.all_wraps_for(&x25519)?;
        let mut opened = Vec::new();
        {
            let mut seed = [0u8; 32];
            seed.copy_from_slice(&self.unlocked()?.exchange_seed[..]);
            let secret = x25519_dalek::StaticSecret::from(seed);
            for wrapped in &wraps {
                verify(
                    &wrapped.signer_ed25519,
                    &wrap_message(wrapped),
                    &wrapped.signature,
                )?;
                let dek = unwrap_dek(
                    &secret,
                    &WrappedDek {
                        ephemeral_pub: wrapped.ephemeral_pub,
                        nonce: wrapped.nonce,
                        ciphertext: wrapped.ciphertext.clone(),
                    },
                    wrapped.vault_id.as_bytes(),
                    wrapped.key_version,
                )?;
                opened.push((wrapped.vault_id, wrapped.key_version, dek));
            }
        }
        let cache = &mut self.unlocked.as_mut().ok_or(Error::Locked)?.deks;
        for (vault_id, version, dek) in opened {
            cache.insert((vault_id, version), Zeroizing::new(dek));
        }
        Ok(())
    }

    pub fn item_created_timestamps(&self) -> Result<HashMap<uuid::Uuid, u64>> {
        let mut stmt = self
            .conn
            .prepare("SELECT item_id, MIN(hlc_ts) FROM ops_log GROUP BY item_id")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, Vec<u8>>(0)?, get_u64(row, 1)?))
        })?;
        let mut out = HashMap::new();
        for row in rows {
            let (id_bytes, ts) = row?;
            if let Ok(id) = uuid_of(id_bytes) {
                out.insert(id, ts);
            }
        }
        Ok(out)
    }

    fn observe_own_history(&mut self) -> Result<()> {
        let actor = self.actor()?;
        let row = self
            .conn
            .query_row(
                "SELECT hlc_ts, hlc_counter FROM ops_log WHERE actor_ed25519 = ?1 ORDER BY hlc_ts DESC, hlc_counter DESC LIMIT 1",
                params![actor.as_slice()],
                |row| Ok((get_u64(row, 0)?, row.get::<_, u32>(1)?)),
            )
            .optional()?;
        if let Some((ts, counter)) = row {
            Hlc::observe(
                &mut self.hlc_ts,
                &mut self.hlc_counter,
                &Hlc { ts, counter, actor },
            );
        }
        Ok(())
    }

    fn now(&self) -> u64 {
        if let Some(millis) = self.time_override {
            return millis;
        }
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis() as u64)
            .unwrap_or(0)
    }

    fn unlocked(&self) -> Result<&Unlocked> {
        self.unlocked.as_ref().ok_or(Error::Locked)
    }

    fn actor(&self) -> Result<[u8; 32]> {
        Ok(self.unlocked()?.actor)
    }

    fn x25519(&self) -> Result<[u8; 32]> {
        Ok(self.unlocked()?.x25519)
    }

    pub fn vault_role(&self, vault_id: uuid::Uuid) -> Result<Role> {
        self.role_of(vault_id)
    }

    fn role_of(&self, vault_id: uuid::Uuid) -> Result<Role> {
        let actor = self.actor()?;
        let role = self
            .conn
            .query_row(
                "SELECT role FROM members WHERE vault_id = ?1 AND ed25519_pub = ?2 AND removed = 0",
                params![vault_id.as_bytes().as_slice(), actor.as_slice()],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .ok_or(Error::AccessDenied)?;
        Role::parse(&role).ok_or(Error::Corrupt)
    }

    fn vault_version(&self, vault_id: uuid::Uuid) -> Result<u32> {
        self.conn
            .query_row(
                "SELECT key_version FROM vaults WHERE id = ?1",
                params![vault_id.as_bytes().as_slice()],
                |row| row.get(0),
            )
            .optional()?
            .ok_or(Error::VaultNotFound)
    }

    fn vault_record(&self, vault_id: uuid::Uuid) -> Result<VaultRecord> {
        load_vault(&self.conn, vault_id)?.ok_or(Error::VaultNotFound)
    }

    fn member_record(
        &self,
        vault_id: uuid::Uuid,
        ed25519: &[u8; 32],
    ) -> Result<Option<MemberRecord>> {
        load_member(&self.conn, vault_id, ed25519)
    }

    fn owner_count(&self, vault_id: uuid::Uuid) -> Result<i64> {
        self.conn.query_row(
            "SELECT COUNT(*) FROM members WHERE vault_id = ?1 AND role IN ('owner', 'admin', 'coowner') AND removed = 0",
            params![vault_id.as_bytes().as_slice()],
            |row| row.get(0),
        ).map_err(Error::from)
    }

    fn admin_count(&self, vault_id: uuid::Uuid) -> Result<usize> {
        Ok(db_admins(&self.conn, vault_id)?.len())
    }

    fn active_members(&self, vault_id: uuid::Uuid) -> Result<Vec<MemberRecord>> {
        Ok(self
            .all_members(vault_id)?
            .into_iter()
            .filter(|member| !member.removed)
            .collect())
    }

    fn require_known_vault(&self, vault_id: uuid::Uuid) -> Result<()> {
        self.role_of(vault_id).map(|_| ())
    }

    fn labels_for(&self, vault_id: uuid::Uuid) -> Result<Vec<MemberLabel>> {
        let mut stmt = self.conn.prepare(
            "SELECT vault_id, ed25519_pub, label, signer_ed25519, signature FROM member_labels WHERE vault_id = ?1",
        )?;
        let rows = stmt.query_map(params![vault_id.as_bytes().as_slice()], label_from_row)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Error::from)
    }

    fn every_label(&self) -> Result<Vec<MemberLabel>> {
        let vaults = self.every_vault()?;
        let mut labels = Vec::new();
        for vault in vaults {
            labels.extend(self.labels_for(vault.id)?);
        }
        Ok(labels)
    }

    fn all_members(&self, vault_id: uuid::Uuid) -> Result<Vec<MemberRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT vault_id, x25519_pub, ed25519_pub, role, removed, removal_ts, removal_counter, signer_ed25519, signature
             FROM members WHERE vault_id = ?1",
        )?;
        let rows = stmt.query_map(params![vault_id.as_bytes().as_slice()], member_from_row)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Error::from)
    }

    fn all_wraps(&self, vault_id: uuid::Uuid) -> Result<Vec<WrappedKeyRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT vault_id, key_version, member_x25519, ephemeral_pub, nonce, ciphertext, signer_ed25519, signature
             FROM wrapped_keys WHERE vault_id = ?1",
        )?;
        let rows = stmt.query_map(params![vault_id.as_bytes().as_slice()], wrap_from_row)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Error::from)
    }

    fn all_wraps_for(&self, x25519: &[u8; 32]) -> Result<Vec<WrappedKeyRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT vault_id, key_version, member_x25519, ephemeral_pub, nonce, ciphertext, signer_ed25519, signature
             FROM wrapped_keys WHERE member_x25519 = ?1",
        )?;
        let rows = stmt.query_map(params![x25519.as_slice()], wrap_from_row)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Error::from)
    }

    fn all_ops(&self, vault_id: uuid::Uuid) -> Result<Vec<SignedOp>> {
        let mut stmt = self.conn.prepare(
            "SELECT op_id, vault_id, item_id, actor_ed25519, hlc_ts, hlc_counter, key_version, deleted, payload, signature
             FROM ops_log WHERE vault_id = ?1",
        )?;
        let rows = stmt.query_map(params![vault_id.as_bytes().as_slice()], op_from_row)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Error::from)
    }

    fn raw_items(&self, vault_id: uuid::Uuid) -> Result<Vec<StoredItem>> {
        let mut stmt = self.conn.prepare(
            "SELECT item_id, vault_id, key_version, payload, hlc_ts, hlc_counter, actor_ed25519, deleted
             FROM items WHERE vault_id = ?1",
        )?;
        let rows = stmt.query_map(params![vault_id.as_bytes().as_slice()], row_to_stored)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Error::from)
    }

    fn find_item_row(&self, item_id: uuid::Uuid) -> Result<Option<StoredItem>> {
        self.conn
            .query_row(
                "SELECT item_id, vault_id, key_version, payload, hlc_ts, hlc_counter, actor_ed25519, deleted FROM items WHERE item_id = ?1",
                params![item_id.as_bytes().as_slice()],
                row_to_stored,
            )
            .optional()
            .map_err(Error::from)
    }
}

fn seal_item(dek: &[u8; 32], item: &Item, provenance: Stamp) -> Result<Vec<u8>> {
    let mut json = serde_json::to_vec(&StampedItem { item, provenance }).map_err(|err| Error::Message(err.to_string()))?;
    let nonce = random_bytes::<24>()?;
    let aad = item_aad(
        item.vault_id.as_bytes(),
        item.id.as_bytes(),
        item.key_version,
    );
    let cipher = aead_encrypt(dek, &nonce, &aad, &json)?;
    json.zeroize();
    let mut payload = nonce.to_vec();
    payload.extend(cipher);
    Ok(payload)
}

fn split_payload(payload: &[u8]) -> Result<([u8; 24], &[u8])> {
    if payload.len() < 24 {
        return Err(Error::Corrupt);
    }
    Ok((as_array::<24>(payload[..24].to_vec())?, &payload[24..]))
}

struct StoredItem {
    item_id: uuid::Uuid,
    vault_id: uuid::Uuid,
    key_version: u32,
    payload: Vec<u8>,
    hlc: Hlc,
    deleted: bool,
}

fn row_to_stored(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredItem> {
    let actor = as_array::<32>(row.get(6)?)
        .map_err(|err| rusqlite::Error::ToSqlConversionFailure(Box::new(err)))?;
    let item_id = uuid_of(row.get(0)?)
        .map_err(|err| rusqlite::Error::ToSqlConversionFailure(Box::new(err)))?;
    let vault_id = uuid_of(row.get(1)?)
        .map_err(|err| rusqlite::Error::ToSqlConversionFailure(Box::new(err)))?;
    Ok(StoredItem {
        item_id,
        vault_id,
        key_version: row.get(2)?,
        payload: row.get(3)?,
        hlc: Hlc {
            ts: get_u64(row, 4)?,
            counter: row.get(5)?,
            actor,
        },
        deleted: row.get::<_, i64>(7)? != 0,
    })
}

fn stored_as_op(stored: StoredItem) -> SignedOp {
    SignedOp {
        op_id: stored.item_id,
        vault_id: stored.vault_id,
        item_id: stored.item_id,
        actor: stored.hlc.actor,
        hlc: stored.hlc,
        key_version: stored.key_version,
        deleted: stored.deleted,
        payload: stored.payload,
        signature: [0; 64],
    }
}

const BACKUP_PAD_BUCKET: usize = 256 * 1024;
const MAX_BACKUP_V2_HEADER: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BackupInfo {
    pub version: u8,
    pub has_recovery_slot: bool,
    pub size_bytes: usize,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct RecoverySlotRecord {
    nonce: Vec<u8>,
    identity_ct: Vec<u8>,
    created_at: u64,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct BackupV2Header {
    salt: Vec<u8>,
    memory_kib: u32,
    iterations: u32,
    parallelism: u32,
    master_identity_nonce: Vec<u8>,
    master_identity_ct: Vec<u8>,
    #[serde(default)]
    recovery_slot: Option<RecoverySlotRecord>,
    payload_nonce: Vec<u8>,
    plain_len: u32,
}

fn padded_backup_len(raw_len: usize) -> usize {
    if raw_len == 0 {
        return BACKUP_PAD_BUCKET;
    }
    let rem = raw_len % BACKUP_PAD_BUCKET;
    if rem == 0 {
        raw_len
    } else {
        raw_len + (BACKUP_PAD_BUCKET - rem)
    }
}

fn parse_backup_v2(bytes: &[u8]) -> Result<(BackupV2Header, &[u8], &[u8])> {
    if bytes.len() < 9 || &bytes[..4] != b"LVBK" || bytes[4] != 2 {
        return Err(Error::BadBackup);
    }
    let header_len = u32::from_le_bytes(bytes[5..9].try_into().map_err(|_| Error::BadBackup)?) as usize;
    if header_len == 0 || header_len > MAX_BACKUP_V2_HEADER || bytes.len() < 9 + header_len + 16 {
        return Err(Error::BadBackup);
    }
    let header_bytes = &bytes[9..9 + header_len];
    let cipher = &bytes[9 + header_len..];
    let header: BackupV2Header = serde_json::from_slice(header_bytes).map_err(|_| Error::BadBackup)?;
    Ok((header, header_bytes, cipher))
}

fn decrypt_backup_v1(passphrase: &str, bytes: &[u8]) -> Result<Snapshot> {
    if bytes.len() < 4 + 1 + 12 + 16 + 24 {
        return Err(Error::BadBackup);
    }
    let memory_kib = u32::from_le_bytes(bytes[5..9].try_into().map_err(|_| Error::BadBackup)?);
    let iterations = u32::from_le_bytes(bytes[9..13].try_into().map_err(|_| Error::BadBackup)?);
    let parallelism = u32::from_le_bytes(bytes[13..17].try_into().map_err(|_| Error::BadBackup)?);
    let kdf = KdfParams {
        memory_kib,
        iterations,
        parallelism,
    };
    let salt = &bytes[17..33];
    let nonce = as_array::<24>(bytes[33..57].to_vec())?;
    let mut kek = kdf.derive(passphrase, salt).map_err(|_| Error::BadBackup)?;
    let plain = aead_decrypt(&kek, &nonce, b"localvault-backup-v1", &bytes[57..]);
    zeroize_key(&mut kek);
    let plain = plain.map_err(|_| Error::BadBackup)?;
    serde_json::from_slice(&plain).map_err(|_| Error::BadBackup)
}

fn verify_snapshot_totp(snapshot: &mut Snapshot, identity: &[u8; 64], code: &str) -> Result<()> {
    let guard = snapshot.totp_guard.as_mut().ok_or_else(|| Error::Message(
        "Cette sauvegarde ne contient pas la double authentification du compte.".into()))?;
    let key = Zeroizing::new(derive_totp_guard_key(identity)?);
    let nonce = as_array::<24>(guard.nonce.clone())?;
    let plain = Zeroizing::new(aead_decrypt(&key, &nonce, b"localvault-totp-guard-v1", &guard.secret_ct)?);
    let secret = std::str::from_utf8(&plain).map_err(|_| Error::Corrupt)?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|_| Error::Clock)?.as_secs();
    guard.last_used_step = crate::totp::verify_totp_code(secret, code, now, Some(guard.last_used_step))?
        .ok_or_else(|| Error::Totp("code 2FA incorrect, expiré ou déjà utilisé".into()))?;
    Ok(())
}

fn decrypt_backup_v2_with_password(
    passphrase: &str,
    bytes: &[u8],
    device_code: Option<&str>,
) -> Result<Snapshot> {
    let (header, header_bytes, cipher) = parse_backup_v2(bytes)?;
    if device_code.is_some() && header.recovery_slot.is_some() {
        return Err(Error::BadBackup);
    }
    let kdf = KdfParams {
        memory_kib: header.memory_kib,
        iterations: header.iterations,
        parallelism: header.parallelism,
    };
    let mut kek = kdf
        .derive(passphrase, &header.salt)
        .map_err(|_| Error::BadBackup)?;
    let id_nonce =
        as_array::<24>(header.master_identity_nonce.clone()).map_err(|_| Error::BadBackup)?;
    let mut identity_vec = aead_decrypt(
        &kek,
        &id_nonce,
        b"localvault-identity-v1",
        &header.master_identity_ct,
    )
    .map_err(|_| Error::BadBackup)?;
    zeroize_key(&mut kek);
    if identity_vec.len() != 64 {
        identity_vec.zeroize();
        return Err(Error::BadBackup);
    }
    let mut identity = Zeroizing::new([0u8; 64]);
    identity.copy_from_slice(&identity_vec);
    identity_vec.zeroize();
    let mut snapshot = decrypt_backup_v2_payload(&identity, &header, header_bytes, cipher)?;
    if let Some(code) = device_code {
        verify_snapshot_totp(&mut snapshot, &identity, code)?;
    }
    Ok(snapshot)
}

fn decrypt_backup_v2_payload(
    identity: &[u8; 64],
    header: &BackupV2Header,
    header_bytes: &[u8],
    cipher: &[u8],
) -> Result<Snapshot> {
    let mut backup_key = derive_backup_v2_key(identity)?;
    let payload_nonce = as_array::<24>(header.payload_nonce.clone()).map_err(|_| Error::BadBackup)?;
    let mut aad = Vec::with_capacity(20 + header_bytes.len());
    aad.extend_from_slice(b"localvault-backup-v2");
    aad.extend_from_slice(header_bytes);
    let mut plain = aead_decrypt(&backup_key, &payload_nonce, &aad, cipher).map_err(|_| Error::BadBackup)?;
    zeroize_key(&mut backup_key);
    let plain_len = header.plain_len as usize;
    if plain_len > plain.len() {
        plain.zeroize();
        return Err(Error::BadBackup);
    }
    let snapshot: Snapshot =
        serde_json::from_slice(&plain[..plain_len]).map_err(|_| Error::BadBackup)?;
    plain.zeroize();
    Ok(snapshot)
}

fn write_restored_snapshot(path: &Path, snapshot: &Snapshot) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| Error::Db(err.to_string()))?;
    }
    let mut conn = open_conn(path, true)?;
    conn.execute_batch(SCHEMA)?;
    ensure_recovery_slot(&conn)?;
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT INTO meta (id, salt, memory_kib, iterations, parallelism, identity_nonce, identity_ct, ed25519_pub, x25519_pub, hlc_ts, hlc_counter)
         VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            snapshot.salt.as_slice(),
            snapshot.memory_kib,
            snapshot.iterations,
            snapshot.parallelism,
            snapshot.identity_nonce.as_slice(),
            snapshot.identity_ct,
            snapshot.ed25519_pub.as_slice(),
            snapshot.x25519_pub.as_slice(),
            sql_i64(snapshot.hlc_ts),
            snapshot.hlc_counter,
        ],
    )?;
    if let Some(slot) = &snapshot.recovery_slot {
        tx.execute(
            "INSERT OR REPLACE INTO recovery_slot (id, nonce, identity_ct, created_at)
             VALUES (1, ?1, ?2, ?3)",
            params![slot.nonce.as_slice(), slot.identity_ct.as_slice(), sql_i64(slot.created_at)],
        )?;
    }
    if let Some(guard) = &snapshot.totp_guard {
        ensure_totp_guard(&tx)?;
        tx.execute(
            "INSERT OR REPLACE INTO totp_guard (id, nonce, secret_ct, created_at, last_used_step)
             VALUES (1, ?1, ?2, ?3, ?4)",
            params![
                guard.nonce.as_slice(),
                guard.secret_ct.as_slice(),
                sql_i64(guard.created_at),
                sql_i64(guard.last_used_step)
            ],
        )?;
        set_totp_guard_updated_at(&tx, guard.updated_at)?;
    }
    for vault in &snapshot.vaults {
        insert_vault(&tx, vault)?;
    }
    for member in &snapshot.members {
        insert_member(&tx, member)?;
    }
    for wrapped in &snapshot.wrapped_keys {
        insert_wrap(&tx, wrapped)?;
    }
    for op in &snapshot.ops {
        insert_op(&tx, op)?;
    }
    for op in &snapshot.items {
        force_item(&tx, op)?;
    }
    for label in &snapshot.labels {
        insert_label(&tx, label)?;
    }
    if !snapshot.vault_details.is_empty() {
        ensure_vault_details(&tx)?;
    }
    for details in &snapshot.vault_details {
        insert_vault_details(&tx, details)?;
    }
    tx.commit()?;
    Ok(())
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Snapshot {
    salt: Vec<u8>,
    memory_kib: u32,
    iterations: u32,
    parallelism: u32,
    identity_nonce: Vec<u8>,
    identity_ct: Vec<u8>,
    ed25519_pub: [u8; 32],
    x25519_pub: [u8; 32],
    hlc_ts: u64,
    hlc_counter: u32,
    vaults: Vec<VaultRecord>,
    members: Vec<MemberRecord>,
    wrapped_keys: Vec<WrappedKeyRecord>,
    ops: Vec<SignedOp>,
    items: Vec<SignedOp>,
    #[serde(default)]
    labels: Vec<MemberLabel>,
    #[serde(default)]
    vault_details: Vec<VaultDetailsRecord>,
    #[serde(default)]
    recovery_slot: Option<RecoverySlotRecord>,
    /// The account's two-factor code, still sealed with the account's own key, so a restored
    /// vault keeps asking for it.
    #[serde(default)]
    totp_guard: Option<TotpGuardBackup>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct TotpGuardBackup {
    nonce: Vec<u8>,
    secret_ct: Vec<u8>,
    created_at: u64,
    last_used_step: u64,
    updated_at: u64,
}

trait SignerOk {
    fn signer_ed25519_ok(&self) -> &[u8; 32];
}

impl SignerOk for VaultRecord {
    fn signer_ed25519_ok(&self) -> &[u8; 32] {
        &self.signer_ed25519
    }
}

fn open_conn(path: &Path, create: bool) -> Result<Connection> {
    use rusqlite::OpenFlags;
    let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    if create {
        flags |= OpenFlags::SQLITE_OPEN_CREATE;
    }
    let conn = Connection::open_with_flags(path, flags)?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    Ok(conn)
}

fn write_clock(tx: &Transaction<'_>, ts: u64, counter: u32) -> Result<()> {
    tx.execute(
        "UPDATE meta SET hlc_ts = ?1, hlc_counter = ?2 WHERE id = 1",
        params![sql_i64(ts), counter],
    )?;
    Ok(())
}

fn insert_vault(tx: &Transaction<'_>, vault: &VaultRecord) -> Result<()> {
    tx.execute(
        "INSERT INTO vaults (id, kind, name, key_version, creator_ed25519, signer_ed25519, signature)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(id) DO UPDATE SET
           name = excluded.name,
           kind = excluded.kind,
           key_version = excluded.key_version,
           signer_ed25519 = excluded.signer_ed25519,
           signature = excluded.signature",
        params![
            vault.id.as_bytes().as_slice(),
            vault.kind.as_str(),
            vault.name,
            vault.key_version,
            vault.creator_ed25519.as_slice(),
            vault.signer_ed25519.as_slice(),
            vault.signature.as_slice(),
        ],
    )?;
    Ok(())
}

fn insert_label(tx: &Transaction<'_>, label: &MemberLabel) -> Result<()> {
    tx.execute(
        "INSERT INTO member_labels (vault_id, ed25519_pub, label, signer_ed25519, signature)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(vault_id, ed25519_pub) DO UPDATE SET
           label = excluded.label,
           signer_ed25519 = excluded.signer_ed25519,
           signature = excluded.signature",
        params![
            label.vault_id.as_bytes().as_slice(),
            label.ed25519.as_slice(),
            label.label,
            label.signer_ed25519.as_slice(),
            label.signature.as_slice(),
        ],
    )?;
    Ok(())
}

/// Keeps the most recent details of a vault; on the same instant, the larger signer key wins on
/// every device alike.
/// Returns whether the stored details changed.
fn insert_vault_details(tx: &Transaction<'_>, details: &VaultDetailsRecord) -> Result<bool> {
    let changed = tx.execute(
        "INSERT INTO vault_details (vault_id, name, icon, description, updated_at, signer_ed25519, signature,
                                    open_desktop, open_mobile, open_browser, open_cli, agents)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
         ON CONFLICT(vault_id) DO UPDATE SET
           name = excluded.name,
           icon = excluded.icon,
           description = excluded.description,
           open_desktop = excluded.open_desktop,
           open_mobile = excluded.open_mobile,
           open_browser = excluded.open_browser,
           open_cli = excluded.open_cli,
           agents = excluded.agents,
           updated_at = excluded.updated_at,
           signer_ed25519 = excluded.signer_ed25519,
           signature = excluded.signature
         WHERE excluded.updated_at > vault_details.updated_at
            OR (excluded.updated_at = vault_details.updated_at
                AND excluded.signer_ed25519 > vault_details.signer_ed25519)",
        params![
            details.vault_id.as_bytes().as_slice(),
            details.name,
            details.icon,
            details.description,
            sql_i64(details.updated_at),
            details.signer_ed25519.as_slice(),
            details.signature.as_slice(),
            details.access.desktop,
            details.access.mobile,
            details.access.browser,
            details.access.cli,
            details.access.agents.as_str(),
        ],
    )?;
    Ok(changed > 0)
}

fn vault_details_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<VaultDetailsRecord> {
    Ok(VaultDetailsRecord {
        vault_id: uuid_of(row.get(0)?).map_err(sql_err)?,
        name: row.get(1)?,
        icon: row.get(2)?,
        description: row.get(3)?,
        updated_at: get_u64(row, 4)?,
        signer_ed25519: as_array::<32>(row.get(5)?).map_err(sql_err)?,
        signature: as_array::<64>(row.get(6)?).map_err(sql_err)?,
        access: access_from_row(row, 7)?,
    })
}

/// Reads the five access columns starting at `first`.
fn access_from_row(row: &rusqlite::Row<'_>, first: usize) -> rusqlite::Result<VaultAccess> {
    let agents: String = row.get(first + 4)?;
    Ok(VaultAccess {
        desktop: row.get(first)?,
        mobile: row.get(first + 1)?,
        browser: row.get(first + 2)?,
        cli: row.get(first + 3)?,
        agents: AgentAccess::parse(&agents).ok_or_else(|| sql_err(Error::Corrupt))?,
    })
}

fn label_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<MemberLabel> {
    Ok(MemberLabel {
        vault_id: uuid_of(row.get(0)?).map_err(sql_err)?,
        ed25519: as_array::<32>(row.get(1)?).map_err(sql_err)?,
        label: row.get(2)?,
        signer_ed25519: as_array::<32>(row.get(3)?).map_err(sql_err)?,
        signature: as_array::<64>(row.get(4)?).map_err(sql_err)?,
    })
}

fn insert_member(tx: &Transaction<'_>, member: &MemberRecord) -> Result<()> {
    tx.execute(
        "INSERT INTO members (vault_id, x25519_pub, ed25519_pub, role, removed, removal_ts, removal_counter, signer_ed25519, signature)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(vault_id, ed25519_pub) DO UPDATE SET
           x25519_pub = excluded.x25519_pub,
           role = excluded.role,
           removed = excluded.removed,
           removal_ts = excluded.removal_ts,
           removal_counter = excluded.removal_counter,
           signer_ed25519 = excluded.signer_ed25519,
           signature = excluded.signature",
        params![
            member.vault_id.as_bytes().as_slice(),
            member.x25519.as_slice(),
            member.ed25519.as_slice(),
            member.role.as_str(),
            i64::from(member.removed),
            sql_i64(member.removal_ts),
            member.removal_counter,
            member.signer_ed25519.as_slice(),
            member.signature.as_slice(),
        ],
    )?;
    Ok(())
}

fn insert_wrap(tx: &Transaction<'_>, wrapped: &WrappedKeyRecord) -> Result<()> {
    tx.execute(
        "INSERT INTO wrapped_keys (vault_id, key_version, member_x25519, ephemeral_pub, nonce, ciphertext, signer_ed25519, signature)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(vault_id, key_version, member_x25519) DO UPDATE SET
           ephemeral_pub = excluded.ephemeral_pub,
           nonce = excluded.nonce,
           ciphertext = excluded.ciphertext,
           signer_ed25519 = excluded.signer_ed25519,
           signature = excluded.signature",
        params![
            wrapped.vault_id.as_bytes().as_slice(),
            wrapped.key_version,
            wrapped.member_x25519.as_slice(),
            wrapped.ephemeral_pub.as_slice(),
            wrapped.nonce.as_slice(),
            wrapped.ciphertext,
            wrapped.signer_ed25519.as_slice(),
            wrapped.signature.as_slice(),
        ],
    )?;
    Ok(())
}

fn insert_op(tx: &Transaction<'_>, op: &SignedOp) -> Result<()> {
    tx.execute(
        "INSERT INTO ops_log (op_id, vault_id, item_id, actor_ed25519, hlc_ts, hlc_counter, key_version, deleted, payload, signature)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            op.op_id.as_bytes().as_slice(),
            op.vault_id.as_bytes().as_slice(),
            op.item_id.as_bytes().as_slice(),
            op.actor.as_slice(),
            sql_i64(op.hlc.ts),
            op.hlc.counter,
            op.key_version,
            i64::from(op.deleted),
            op.payload,
            op.signature.as_slice(),
        ],
    )?;
    Ok(())
}

fn force_item(tx: &Transaction<'_>, op: &SignedOp) -> Result<()> {
    tx.execute(
        "INSERT INTO items (item_id, vault_id, key_version, payload, hlc_ts, hlc_counter, actor_ed25519, deleted)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(item_id) DO UPDATE SET
           vault_id = excluded.vault_id,
           key_version = excluded.key_version,
           payload = excluded.payload,
           hlc_ts = excluded.hlc_ts,
           hlc_counter = excluded.hlc_counter,
           actor_ed25519 = excluded.actor_ed25519,
           deleted = excluded.deleted",
        params![
            op.item_id.as_bytes().as_slice(),
            op.vault_id.as_bytes().as_slice(),
            op.key_version,
            op.payload,
            sql_i64(op.hlc.ts),
            op.hlc.counter,
            op.actor.as_slice(),
            i64::from(op.deleted),
        ],
    )?;
    Ok(())
}

fn load_vault(conn: &Connection, id: uuid::Uuid) -> Result<Option<VaultRecord>> {
    conn.query_row(
        "SELECT id, kind, name, key_version, creator_ed25519, signer_ed25519, signature FROM vaults WHERE id = ?1",
        params![id.as_bytes().as_slice()],
        |row| {
            Ok(VaultRecord {
                id: uuid_of(row.get(0)?).map_err(sql_err)?,
                kind: VaultKind::parse(&row.get::<_, String>(1)?).ok_or_else(|| sql_err(Error::Corrupt))?,
                name: row.get(2)?,
                key_version: row.get(3)?,
                creator_ed25519: as_array::<32>(row.get(4)?).map_err(sql_err)?,
                signer_ed25519: as_array::<32>(row.get(5)?).map_err(sql_err)?,
                signature: as_array::<64>(row.get(6)?).map_err(sql_err)?,
            })
        },
    )
    .optional()
    .map_err(Error::from)
}

fn load_member(
    conn: &Connection,
    vault_id: uuid::Uuid,
    ed25519: &[u8; 32],
) -> Result<Option<MemberRecord>> {
    conn.query_row(
        "SELECT vault_id, x25519_pub, ed25519_pub, role, removed, removal_ts, removal_counter, signer_ed25519, signature
         FROM members WHERE vault_id = ?1 AND ed25519_pub = ?2",
        params![vault_id.as_bytes().as_slice(), ed25519.as_slice()],
        member_from_row,
    )
    .optional()
    .map_err(Error::from)
}

fn load_item(conn: &Connection, item_id: uuid::Uuid) -> Result<Option<StoredItem>> {
    conn.query_row(
        "SELECT item_id, vault_id, key_version, payload, hlc_ts, hlc_counter, actor_ed25519, deleted FROM items WHERE item_id = ?1",
        params![item_id.as_bytes().as_slice()],
        row_to_stored,
    )
    .optional()
    .map_err(Error::from)
}

fn load_op(conn: &Connection, op_id: uuid::Uuid) -> Result<Option<SignedOp>> {
    conn.query_row(
        "SELECT op_id, vault_id, item_id, actor_ed25519, hlc_ts, hlc_counter, key_version, deleted, payload, signature
         FROM ops_log WHERE op_id = ?1",
        params![op_id.as_bytes().as_slice()],
        op_from_row,
    )
    .optional()
    .map_err(Error::from)
}

fn member_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<MemberRecord> {
    Ok(MemberRecord {
        vault_id: uuid_of(row.get(0)?).map_err(sql_err)?,
        x25519: as_array::<32>(row.get(1)?).map_err(sql_err)?,
        ed25519: as_array::<32>(row.get(2)?).map_err(sql_err)?,
        role: Role::parse(&row.get::<_, String>(3)?).ok_or_else(|| sql_err(Error::Corrupt))?,
        removed: row.get::<_, i64>(4)? != 0,
        removal_ts: get_u64(row, 5)?,
        removal_counter: row.get(6)?,
        signer_ed25519: as_array::<32>(row.get(7)?).map_err(sql_err)?,
        signature: as_array::<64>(row.get(8)?).map_err(sql_err)?,
    })
}

fn wrap_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<WrappedKeyRecord> {
    Ok(WrappedKeyRecord {
        vault_id: uuid_of(row.get(0)?).map_err(sql_err)?,
        key_version: row.get(1)?,
        member_x25519: as_array::<32>(row.get(2)?).map_err(sql_err)?,
        ephemeral_pub: as_array::<32>(row.get(3)?).map_err(sql_err)?,
        nonce: as_array::<24>(row.get(4)?).map_err(sql_err)?,
        ciphertext: row.get(5)?,
        signer_ed25519: as_array::<32>(row.get(6)?).map_err(sql_err)?,
        signature: as_array::<64>(row.get(7)?).map_err(sql_err)?,
    })
}

fn op_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SignedOp> {
    let actor = as_array::<32>(row.get(3)?).map_err(sql_err)?;
    Ok(SignedOp {
        op_id: uuid_of(row.get(0)?).map_err(sql_err)?,
        vault_id: uuid_of(row.get(1)?).map_err(sql_err)?,
        item_id: uuid_of(row.get(2)?).map_err(sql_err)?,
        actor,
        hlc: Hlc {
            ts: get_u64(row, 4)?,
            counter: row.get(5)?,
            actor,
        },
        key_version: row.get(6)?,
        deleted: row.get::<_, i64>(7)? != 0,
        payload: row.get(8)?,
        signature: as_array::<64>(row.get(9)?).map_err(sql_err)?,
    })
}

fn db_owners(conn: &Connection, vault_id: uuid::Uuid) -> Result<HashSet<[u8; 32]>> {
    let mut stmt = conn.prepare(
        "SELECT ed25519_pub FROM members WHERE vault_id = ?1 AND role IN ('owner', 'admin', 'coowner') AND removed = 0",
    )?;
    let rows = stmt.query_map(params![vault_id.as_bytes().as_slice()], |row| {
        row.get::<_, Vec<u8>>(0)
    })?;
    let mut owners = HashSet::new();
    for row in rows {
        owners.insert(as_array::<32>(row?)?);
    }
    Ok(owners)
}

/// Who may sign a vault's keys and memberships, as seen when a bundle arrives.
enum Trust {
    /// No administrator: any owner, and a record from anyone else rejects the whole bundle.
    Legacy(HashSet<[u8; 32]>),
    /// Administrators only; what others signed is ignored, so an older or tampered peer cannot
    /// remove an administrator, rotate the key or stop the sync.
    Protected(HashSet<[u8; 32]>),
}

impl Trust {
    fn admits(&self, signer: &[u8; 32]) -> Result<bool> {
        match self {
            Self::Protected(admins) => Ok(admins.contains(signer)),
            Self::Legacy(owners) if owners.contains(signer) => Ok(true),
            Self::Legacy(_) => Err(Error::AccessDenied),
        }
    }

    fn is_protected(&self) -> bool {
        matches!(self, Self::Protected(_))
    }
}

fn vault_trust(conn: &Connection, bundle: &SyncBundle, vault_id: uuid::Uuid) -> Result<Trust> {
    let admins = db_admins(conn, vault_id)?;
    if !admins.is_empty() {
        return Ok(Trust::Protected(admins));
    }
    let owners = db_owners(conn, vault_id)?;
    if !owners.is_empty() {
        return Ok(Trust::Legacy(owners));
    }
    let Some(vault) = bundle.vaults.iter().find(|vault| vault.id == vault_id) else {
        return Ok(Trust::Legacy(owners));
    };
    if let Some(admins) = bundled_admins(bundle, vault)? {
        return Ok(Trust::Protected(admins));
    }
    Ok(Trust::Legacy(bootstrap_signers(bundle, vault)?))
}

/// First sight of a protected vault, from a share file or a paired device: its administrators are
/// those the bundle names, and one of them must have signed the vault.
fn bundled_admins(bundle: &SyncBundle, vault: &VaultRecord) -> Result<Option<HashSet<[u8; 32]>>> {
    let named: Vec<&MemberRecord> = bundle
        .members
        .iter()
        .filter(|member| {
            member.vault_id == vault.id && member.role.is_principal() && !member.removed
        })
        .collect();
    if named.is_empty() {
        return Ok(None);
    }
    let mut admins = HashSet::new();
    for member in &named {
        verify(&member.signer_ed25519, &member_message(member), &member.signature)?;
        admins.insert(member.ed25519);
    }
    if !admins.contains(&vault.signer_ed25519) {
        return Err(Error::BadSignature);
    }
    Ok(Some(admins))
}

/// Stores a vault record whose signer was trusted, unless an equal or newer key is already known.
fn apply_vault_record(tx: &Transaction<'_>, bundle: &SyncBundle, vault: &VaultRecord) -> Result<()> {
    if let Some(existing) = load_vault(tx, vault.id)? {
        // A vault never changes creator or kind: a shared vault turned Personal would make its
        // members pass for the person's own devices.
        if existing.creator_ed25519 != vault.creator_ed25519 || existing.kind != vault.kind {
            return Err(Error::Corrupt);
        }
        if vault.key_version < existing.key_version {
            return Ok(());
        }
    }
    if !bundle.wrapped_keys.iter().any(|key| {
        key.vault_id == vault.id
            && key.key_version == vault.key_version
            && key.signer_ed25519 == vault.signer_ed25519
    }) {
        return Err(Error::Corrupt);
    }
    insert_vault(tx, vault)
}

/// A membership change accepted from another device moves this device's clock past it, so the
/// next change made here is dated after it even when the two computers' clocks disagree.
fn observe_member_clock(ts: &mut u64, counter: &mut u32, member: &MemberRecord) {
    if (member.removal_ts, member.removal_counter) > (*ts, *counter) {
        *ts = member.removal_ts;
        *counter = member.removal_counter;
    }
}

/// In a protected vault a membership only moves forward in time: a replayed older record, even
/// one an administrator signed, never undoes a newer one. The same change re-signed by an
/// administrator replaces the copy someone else signed.
fn newer_member(
    tx: &Transaction<'_>,
    member: &MemberRecord,
    admins: &HashSet<[u8; 32]>,
) -> Result<bool> {
    let Some(stored) = load_member(tx, member.vault_id, &member.ed25519)? else {
        return Ok(true);
    };
    // A replay, a demotion or a device-removal operation must not replace
    // an independent principal, even if signed by another owner.
    if stored.role == Role::CoOwner && !stored.removed {
        return Ok(false);
    }
    let incoming = (member.removal_ts, member.removal_counter);
    let current = (stored.removal_ts, stored.removal_counter);
    if incoming != current {
        return Ok(incoming > current);
    }
    let same_change = stored.x25519 == member.x25519
        && stored.role == member.role
        && stored.removed == member.removed;
    Ok(same_change && !admins.contains(&stored.signer_ed25519))
}

/// The administrators (not the owner) of each protected vault in a bundle.
fn vault_managers(
    conn: &Connection,
    vault_ids: &[uuid::Uuid],
) -> Result<HashMap<uuid::Uuid, HashSet<[u8; 32]>>> {
    let mut stmt = conn.prepare(
        "SELECT ed25519_pub FROM members WHERE vault_id = ?1 AND role = 'manager' AND removed = 0",
    )?;
    let mut managers = HashMap::new();
    for vault_id in vault_ids {
        let rows = stmt.query_map(params![vault_id.as_bytes().as_slice()], |row| {
            row.get::<_, Vec<u8>>(0)
        })?;
        let mut keys = HashSet::new();
        for row in rows {
            keys.insert(as_array::<32>(row?)?);
        }
        managers.insert(*vault_id, keys);
    }
    Ok(managers)
}

/// Two members never share an encryption key: keys are handed out per encryption key, so a
/// copied one would let a removal look like someone else's.
fn x25519_taken(tx: &Transaction<'_>, member: &MemberRecord) -> Result<bool> {
    let taken: i64 = tx.query_row(
        "SELECT COUNT(*) FROM members WHERE vault_id = ?1 AND x25519_pub = ?2 AND ed25519_pub != ?3",
        params![
            member.vault_id.as_bytes().as_slice(),
            member.x25519.as_slice(),
            member.ed25519.as_slice()
        ],
        |row| row.get(0),
    )?;
    Ok(taken > 0)
}

/// An administrator only hands the current key to a newcomer with a limited role: it never
/// replaces a key someone already holds, nor sends one to the owner or another administrator,
/// so it can neither lock the owner out nor change the key (only the owner rotates it).
fn manager_may_wrap(tx: &Transaction<'_>, wrapped: &WrappedKeyRecord) -> Result<bool> {
    let Some(vault) = load_vault(tx, wrapped.vault_id)? else {
        return Ok(false);
    };
    if vault.key_version != wrapped.key_version {
        return Ok(false);
    }
    let held: i64 = tx.query_row(
        "SELECT COUNT(*) FROM wrapped_keys WHERE vault_id = ?1 AND key_version = ?2 AND member_x25519 = ?3",
        params![
            wrapped.vault_id.as_bytes().as_slice(),
            wrapped.key_version,
            wrapped.member_x25519.as_slice()
        ],
        |row| row.get(0),
    )?;
    if held > 0 {
        return Ok(false);
    }
    let role: Option<String> = tx
        .query_row(
            "SELECT role FROM members WHERE vault_id = ?1 AND x25519_pub = ?2 AND removed = 0",
            params![
                wrapped.vault_id.as_bytes().as_slice(),
                wrapped.member_x25519.as_slice()
            ],
            |row| row.get(0),
        )
        .optional()?;
    Ok(role
        .as_deref()
        .and_then(Role::parse)
        .is_some_and(Role::is_limited))
}

/// Whether a label or the vault's details may come from this signer: the owner, or in a
/// protected vault one of its administrators.
fn admitted(
    trust: &Trust,
    managers: &HashMap<uuid::Uuid, HashSet<[u8; 32]>>,
    vault_id: uuid::Uuid,
    signer: &[u8; 32],
) -> Result<bool> {
    if trust.is_protected()
        && managers
            .get(&vault_id)
            .is_some_and(|keys| keys.contains(signer))
    {
        return Ok(true);
    }
    trust.admits(signer)
}

fn db_admins(conn: &Connection, vault_id: uuid::Uuid) -> Result<HashSet<[u8; 32]>> {
    let mut stmt = conn.prepare(
        "SELECT ed25519_pub FROM members WHERE vault_id = ?1 AND role IN ('admin', 'coowner') AND removed = 0",
    )?;
    let rows = stmt.query_map(params![vault_id.as_bytes().as_slice()], |row| {
        row.get::<_, Vec<u8>>(0)
    })?;
    let mut admins = HashSet::new();
    for row in rows {
        admins.insert(as_array::<32>(row?)?);
    }
    Ok(admins)
}

fn last_admin() -> Error {
    Error::Message("le propriétaire reste : transférez le coffre à un administrateur".into())
}

fn owner_untouchable() -> Error {
    Error::Message(
        "le propriétaire ne se retire ni ne change de rôle : seul un transfert le remplace".into(),
    )
}

fn below_only() -> Error {
    Error::Message(
        "un administrateur ne gère que les rôles en dessous du sien : édition, lecture seule et remplissage seul"
            .into(),
    )
}

/// A transfer only moves forward, each step signed by the side it belongs to.
fn transfer_step_allowed(
    record: &TransferRecord,
    stored: Option<&TransferRecord>,
    admins: &HashSet<[u8; 32]>,
) -> bool {
    let Some(stored) = stored else {
        return record.state == TransferState::Offered
            && record.signer_ed25519 == record.from_ed25519
            && record.from_ed25519 != record.to_ed25519
            && admins.contains(&record.from_ed25519);
    };
    let same_offer = stored.vault_id == record.vault_id
        && stored.from_ed25519 == record.from_ed25519
        && stored.to_ed25519 == record.to_ed25519
        && stored.offered_at == record.offered_at;
    if !same_offer || record.state.rank() <= stored.state.rank() {
        return false;
    }
    match record.state {
        TransferState::Offered => false,
        TransferState::Accepted | TransferState::Declined => {
            record.signer_ed25519 == record.to_ed25519 && stored.state == TransferState::Offered
        }
        TransferState::Cancelled => {
            record.signer_ed25519 == record.from_ed25519 || admins.contains(&record.signer_ed25519)
        }
        TransferState::Done => {
            record.signer_ed25519 == record.from_ed25519 && stored.state == TransferState::Accepted
        }
    }
}

fn ensure_transfers(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS vault_transfers (
            transfer_id BLOB PRIMARY KEY,
            vault_id BLOB NOT NULL,
            from_ed25519 BLOB NOT NULL,
            to_ed25519 BLOB NOT NULL,
            offered_at INTEGER NOT NULL,
            state TEXT NOT NULL,
            signer_ed25519 BLOB NOT NULL,
            signature BLOB NOT NULL
        );",
    )?;
    Ok(())
}

fn insert_transfer(tx: &Transaction<'_>, record: &TransferRecord) -> Result<()> {
    tx.execute(
        "INSERT INTO vault_transfers (transfer_id, vault_id, from_ed25519, to_ed25519, offered_at, state, signer_ed25519, signature)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(transfer_id) DO UPDATE SET
           state = excluded.state,
           signer_ed25519 = excluded.signer_ed25519,
           signature = excluded.signature",
        params![
            record.transfer_id.as_bytes().as_slice(),
            record.vault_id.as_bytes().as_slice(),
            record.from_ed25519.as_slice(),
            record.to_ed25519.as_slice(),
            sql_i64(record.offered_at),
            record.state.as_str(),
            record.signer_ed25519.as_slice(),
            record.signature.as_slice(),
        ],
    )?;
    Ok(())
}

const TRANSFER_COLUMNS: &str =
    "transfer_id, vault_id, from_ed25519, to_ed25519, offered_at, state, signer_ed25519, signature";

fn transfer_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<TransferRecord> {
    Ok(TransferRecord {
        transfer_id: uuid_of(row.get(0)?).map_err(sql_err)?,
        vault_id: uuid_of(row.get(1)?).map_err(sql_err)?,
        from_ed25519: as_array::<32>(row.get(2)?).map_err(sql_err)?,
        to_ed25519: as_array::<32>(row.get(3)?).map_err(sql_err)?,
        offered_at: get_u64(row, 4)?,
        state: TransferState::parse(&row.get::<_, String>(5)?)
            .ok_or_else(|| sql_err(Error::Corrupt))?,
        signer_ed25519: as_array::<32>(row.get(6)?).map_err(sql_err)?,
        signature: as_array::<64>(row.get(7)?).map_err(sql_err)?,
    })
}

fn load_transfer(conn: &Connection, transfer_id: uuid::Uuid) -> Result<Option<TransferRecord>> {
    conn.query_row(
        &format!("SELECT {TRANSFER_COLUMNS} FROM vault_transfers WHERE transfer_id = ?1"),
        params![transfer_id.as_bytes().as_slice()],
        transfer_from_row,
    )
    .optional()
    .map_err(Error::from)
}

fn all_transfers(conn: &Connection) -> Result<Vec<TransferRecord>> {
    let mut stmt = conn.prepare(&format!("SELECT {TRANSFER_COLUMNS} FROM vault_transfers"))?;
    let rows = stmt.query_map([], transfer_from_row)?;
    let mut records = Vec::new();
    for row in rows {
        records.push(row?);
    }
    Ok(records)
}

fn ensure_vault_details(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS vault_details (
            vault_id BLOB PRIMARY KEY,
            name TEXT NOT NULL,
            icon TEXT NOT NULL,
            description TEXT NOT NULL,
            updated_at INTEGER NOT NULL,
            signer_ed25519 BLOB NOT NULL,
            signature BLOB NOT NULL,
            open_desktop INTEGER NOT NULL DEFAULT 1,
            open_mobile INTEGER NOT NULL DEFAULT 1,
            open_browser INTEGER NOT NULL DEFAULT 1,
            open_cli INTEGER NOT NULL DEFAULT 1,
            agents TEXT NOT NULL DEFAULT 'write',
            FOREIGN KEY (vault_id) REFERENCES vaults(id)
        );",
    )?;
    // A table made before the access rule existed gets its columns.
    let mut stmt = conn.prepare("SELECT name FROM pragma_table_info('vault_details')")?;
    let columns: HashSet<String> = stmt
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<std::result::Result<_, _>>()?;
    for (column, definition) in [
        ("open_desktop", "INTEGER NOT NULL DEFAULT 1"),
        ("open_mobile", "INTEGER NOT NULL DEFAULT 1"),
        ("open_browser", "INTEGER NOT NULL DEFAULT 1"),
        ("open_cli", "INTEGER NOT NULL DEFAULT 1"),
        ("agents", "TEXT NOT NULL DEFAULT 'write'"),
    ] {
        if !columns.contains(column) {
            conn.execute_batch(&format!(
                "ALTER TABLE vault_details ADD COLUMN {column} {definition};"
            ))?;
        }
    }
    Ok(())
}

fn ensure_labels(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS member_labels (
            vault_id BLOB NOT NULL,
            ed25519_pub BLOB NOT NULL,
            label TEXT NOT NULL,
            signer_ed25519 BLOB NOT NULL,
            signature BLOB NOT NULL,
            PRIMARY KEY (vault_id, ed25519_pub),
            FOREIGN KEY (vault_id) REFERENCES vaults(id)
        );",
    )?;
    Ok(())
}

fn ensure_recovery_slot(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS recovery_slot (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            nonce BLOB NOT NULL,
            identity_ct BLOB NOT NULL,
            created_at INTEGER NOT NULL
        );",
    )?;
    Ok(())
}

const ACCOUNT_GUARD_CONTEXT: &[u8] = b"localvault-account-guard-secret-v1";
/// How far ahead of this device's clock a two-factor change may be dated.
const ACCOUNT_GUARD_CLOCK_SKEW_MS: u64 = 10 * 60 * 1000;

/// How long each owner device waits for the previous one to renew a vault key before doing it.
const KEY_RENEWAL_RELAY_MS: u64 = 60 * 60 * 1000;

/// When this device first saw that a vault key must be renewed (someone removed still holds it).
fn ensure_renewal_watch(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS key_renewal_watch (
            vault_id BLOB PRIMARY KEY,
            key_version INTEGER NOT NULL,
            first_seen_ms INTEGER NOT NULL
        );",
    )?;
    Ok(())
}

fn no_vault_to_administer() -> Error {
    Error::Message(
        "Créez d'abord un coffre partagé : un administrateur reçoit tous vos coffres partagés, jamais le coffre Personnel."
            .into(),
    )
}

/// The people this device gives every shared vault it owns. Kept on this device only.
fn ensure_full_access(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS full_access (
            ed25519 BLOB PRIMARY KEY,
            x25519 BLOB NOT NULL,
            label TEXT NOT NULL
        );",
    )?;
    Ok(())
}

fn ensure_own_devices(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS own_device (
            x25519 BLOB PRIMARY KEY,
            ed25519 BLOB NOT NULL,
            enrolled INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS totp_guard_sync (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            updated_at INTEGER NOT NULL
        );",
    )?;
    Ok(())
}

/// When the account's two-factor code last changed: set, replaced or removed. Before devices
/// shared it, only its creation was known.
fn totp_guard_updated_at(conn: &Connection) -> Result<u64> {
    ensure_own_devices(conn)?;
    ensure_totp_guard(conn)?;
    let synced: Option<i64> = conn
        .query_row("SELECT updated_at FROM totp_guard_sync WHERE id = 1", [], |row| {
            row.get(0)
        })
        .optional()?;
    if let Some(at) = synced {
        return Ok(at.max(0) as u64);
    }
    let created: Option<i64> = conn
        .query_row("SELECT created_at FROM totp_guard WHERE id = 1", [], |row| row.get(0))
        .optional()?;
    Ok(created.map_or(0, |at| at.max(0) as u64))
}

fn set_totp_guard_updated_at(conn: &Connection, at: u64) -> Result<()> {
    ensure_own_devices(conn)?;
    conn.execute(
        "INSERT OR REPLACE INTO totp_guard_sync (id, updated_at) VALUES (1, ?1)",
        params![at as i64],
    )?;
    Ok(())
}

/// One row per device on which the account's two-factor code has been proven, keyed by a hash of
/// the device's own identifier: a copy of the file on another device matches no row.
fn ensure_device_trust(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS device_trust (
            tag BLOB PRIMARY KEY,
            trusted_at INTEGER NOT NULL
        );",
    )?;
    Ok(())
}

fn ensure_totp_guard(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS totp_guard (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            nonce BLOB NOT NULL,
            secret_ct BLOB NOT NULL,
            created_at INTEGER NOT NULL,
            last_used_step INTEGER NOT NULL DEFAULT 0
        );",
    )?;
    Ok(())
}

fn ensure_activity_and_alerts_tables(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS activity_log (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            created_at INTEGER NOT NULL,
            nonce BLOB NOT NULL,
            payload_ct BLOB NOT NULL
        );
        CREATE INDEX IF NOT EXISTS activity_time ON activity_log(created_at, id);
        CREATE TABLE IF NOT EXISTS dismissed_alerts (
            alert_key TEXT PRIMARY KEY,
            dismissed_at INTEGER NOT NULL
        );",
    )?;
    Ok(())
}

fn stale_reactivation(
    tx: &Transaction<'_>,
    bundle: &SyncBundle,
    member: &MemberRecord,
) -> Result<bool> {
    let Some(existing) = load_member(tx, member.vault_id, &member.ed25519)? else {
        return Ok(false);
    };
    if !existing.removed || member.removed {
        return Ok(false);
    }
    let local_version = load_vault(tx, member.vault_id)?
        .map(|vault| vault.key_version)
        .unwrap_or(0);
    let incoming_version = bundle
        .vaults
        .iter()
        .find(|vault| vault.id == member.vault_id)
        .map(|vault| vault.key_version)
        .unwrap_or(0);
    let has_current_wrap = incoming_version >= local_version
        && bundle.wrapped_keys.iter().any(|wrap| {
            wrap.vault_id == member.vault_id
                && wrap.key_version == incoming_version
                && wrap.member_x25519 == member.x25519
        });
    Ok(!has_current_wrap)
}

fn trusted_owner(member: &MemberRecord, vault: &VaultRecord) -> bool {
    member.vault_id == vault.id
        && !member.removed
        && member.role == Role::Owner
        && (member.ed25519 == vault.creator_ed25519
            || member.signer_ed25519 == vault.creator_ed25519)
}

fn push_member(members: &mut Vec<MemberRecord>, member: MemberRecord) {
    if !members
        .iter()
        .any(|existing| existing.ed25519 == member.ed25519)
    {
        members.push(member);
    }
}

fn bootstrap_signers(bundle: &SyncBundle, vault: &VaultRecord) -> Result<HashSet<[u8; 32]>> {
    trust_bootstrap(bundle, vault)?;
    let mut signers = HashSet::new();
    signers.insert(vault.creator_ed25519);
    for member in &bundle.members {
        if member.vault_id != vault.id || member.removed || member.role != Role::Owner {
            continue;
        }
        if member.signer_ed25519 != vault.creator_ed25519 {
            continue;
        }
        verify(
            &member.signer_ed25519,
            &member_message(member),
            &member.signature,
        )?;
        signers.insert(member.ed25519);
    }
    Ok(signers)
}

fn trust_bootstrap(bundle: &SyncBundle, vault: &VaultRecord) -> Result<()> {
    verify(
        &vault.signer_ed25519,
        &vault_message(vault),
        &vault.signature,
    )?;
    if vault.signer_ed25519 != vault.creator_ed25519 {
        return Err(Error::BadSignature);
    }
    let member = bundle
        .members
        .iter()
        .find(|member| {
            member.vault_id == vault.id
                && member.ed25519 == vault.creator_ed25519
                && member.role == Role::Owner
                && !member.removed
                && member.signer_ed25519 == vault.creator_ed25519
        })
        .ok_or(Error::BadSignature)?;
    verify(
        &member.signer_ed25519,
        &member_message(member),
        &member.signature,
    )?;
    Ok(())
}

fn bundle_vault_ids(bundle: &SyncBundle) -> Vec<uuid::Uuid> {
    let mut ids = Vec::new();
    for id in bundle
        .vaults
        .iter()
        .map(|vault| vault.id)
        .chain(bundle.members.iter().map(|member| member.vault_id))
        .chain(bundle.wrapped_keys.iter().map(|key| key.vault_id))
        .chain(bundle.ops.iter().map(|op| op.vault_id))
    {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    ids
}

fn uuid_of(bytes: Vec<u8>) -> Result<uuid::Uuid> {
    let bytes = as_array::<16>(bytes)?;
    Ok(uuid::Uuid::from_bytes(bytes))
}

fn as_array<const N: usize>(bytes: Vec<u8>) -> Result<[u8; N]> {
    bytes.try_into().map_err(|_| Error::Corrupt)
}

fn get_u64(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<u64> {
    let value: i64 = row.get(index)?;
    u64::try_from(value).map_err(|_| {
        rusqlite::Error::InvalidColumnType(index, "entier".into(), rusqlite::types::Type::Integer)
    })
}

fn sql_i64(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn sql_err(err: Error) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(Box::new(err))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppleVaultTarget {
    Personal(Option<uuid::Uuid>),
    Existing(uuid::Uuid),
    Create,
    Ambiguous,
    ReadOnly,
    Missing,
    Unassigned,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppleVaultRoute {
    pub source: Option<String>,
    pub entries: u64,
    pub target: AppleVaultTarget,
}

fn transfer_destination(
    source: Option<&str>,
    ambiguous: &HashSet<String>,
    vaults: &[VaultInfo],
    writable: &HashSet<uuid::Uuid>,
) -> AppleVaultTarget {
    use AppleVaultTarget::*;
    let Some(name) = source else { return Unassigned };
    let lower = name.trim().to_lowercase();
    let personal = matches!(lower.as_str(), "personal" | "personnel" | "private" | "privé");
    let mut candidates = vaults.iter().filter(|v| {
        if personal { v.kind == VaultKind::Personal }
        else { v.kind != VaultKind::Personal && v.name.trim().to_lowercase() == lower }
    });
    let candidate = candidates.next();
    if lower.is_empty() || ambiguous.contains(&lower) || candidates.next().is_some() {
        Ambiguous
    } else if let Some(vault) = candidate {
        if !writable.contains(&vault.id) {
            ReadOnly
        } else if personal {
            Personal(Some(vault.id))
        } else {
            Existing(vault.id)
        }
    } else {
        Missing
    }
}

enum CxfMatch {
    New,
    Existing(usize),
    Deferred(&'static str),
}

// Keep loopback ports local to import matching. Changing domain normalization
// globally would also change browser autofill and passkey scope.
fn loopback_service(urls: &[String]) -> Option<(String, u16)> {
    let [address] = urls else { return None };
    let url = url::Url::parse(address.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let local = match url.host()? {
        url::Host::Domain(name) => name == "localhost",
        url::Host::Ipv4(ip) => ip.is_loopback(),
        url::Host::Ipv6(ip) => ip.is_loopback(),
    };
    if !local { return None; }
    Some((url.host_str()?.to_owned(), url.port_or_known_default()?))
}

fn cxf_match(
    existing: &[Item],
    draft: &ItemDraft,
    vault_id: Option<uuid::Uuid>,
    transfer: bool,
    reviewed_vaults: Option<&HashSet<uuid::Uuid>>,
) -> CxfMatch {
    let user = draft.username.trim();
    let mut matched = None;
    let mut elsewhere = false;
    let mut related = false;
    let local = if transfer && draft.passkeys.is_empty() { loopback_service(&draft.urls) } else { None };
    let hosts: HashSet<_> = draft.urls.iter().filter_map(|url| crate::model::normalize_host(url))
        .chain(draft.passkeys.iter().map(|pk| pk.rp_id.to_lowercase())).collect();
    for (index, item) in existing.iter().enumerate() {
        let same_key = draft.passkeys.iter().any(|pk| !pk.credential_id.is_empty()
            && item.passkeys.iter().any(|known| normalize_b64url_str(&known.credential_id) == normalize_b64url_str(&pk.credential_id)
                && known.rp_id.eq_ignore_ascii_case(&pk.rp_id)));
        let same_user = item.username.trim().eq_ignore_ascii_case(user);
        if !same_key && (draft.kind != item.kind
            || (!same_user && !user.is_empty() && !item.username.trim().is_empty())) {
            continue;
        }
        if let Some((host, port)) = &local
            && item.passkeys.is_empty()
            && let Some((other_host, other_port)) = loopback_service(&item.urls)
            && host == &other_host && *port != other_port
        {
            continue;
        }
        let same_title = draft.title.trim().eq_ignore_ascii_case(item.title.trim());
        let same_host = item.urls.iter().filter_map(|url| crate::model::normalize_host(url))
            .any(|host| hosts.contains(&host)
                || draft.passkeys.iter().any(|pk| !pk.rp_id.is_empty()
                    && (host == format!("www.{}", pk.rp_id.to_lowercase()) || same_title || (!pk.rp_name.is_empty() && pk.rp_name.trim().eq_ignore_ascii_case(item.title.trim())))
                    && host.ends_with(&format!(".{}", pk.rp_id.to_lowercase()))
                    && hosts_match(&host, &pk.rp_id)))
            || item.passkeys.iter().any(|pk| hosts.contains(&pk.rp_id.to_lowercase()));
        if !same_key && !same_host {
            if transfer && same_user && item.urls.iter().any(|url| hosts.iter().any(|host| hosts_match(url, host))) {
                if Some(item.vault_id) != vault_id || item.archived || item.link_id.is_some() {
                    return CxfMatch::Deferred("related");
                }
                related = true;
                continue;
            }
            if !same_title { continue; }
        }
        if Some(item.vault_id) != vault_id {
            // The order of a bulk import must not matter. A password-only
            // login in another writable vault cannot identify a named account
            // on the same site when both have distinct passwords.
            if same_host && !same_key && !item.archived && item.link_id.is_none()
                && reviewed_vaults.is_some_and(|ids| ids.contains(&item.vault_id))
                && user.is_empty() != item.username.trim().is_empty()
                && (if user.is_empty() {
                    draft.passkeys.is_empty() && draft.totp_uri.is_none()
                } else {
                    item.passkeys.is_empty() && item.totp_uri.is_none()
                })
                && !item.password.is_empty() && !draft.password.is_empty()
                && item.password != draft.password
            {
                continue;
            }
            if transfer && same_key {
                return CxfMatch::Deferred("other_vault");
            }
            elsewhere = true;
            continue;
        }
        // A password-only replay can be recognized, but must never enrich an
        // unidentified login. Only an exact replay has no fields to backfill.
        let unchanged_password = user.is_empty() && same_user && same_title && same_host
            && reviewed_vaults.is_some_and(|ids| ids.contains(&item.vault_id))
            && draft.passkeys.is_empty() && draft.totp_uri.is_none()
            && !draft.password.is_empty() && draft.password == item.password
            && draft.urls == item.urls;
        // Never guess between identities, restore an archive, or attach a secret to a namesake.
        if item.archived || item.link_id.is_some() || matched.is_some() || !same_user || item.kind != draft.kind
            || (!same_key && !same_host && !hosts.is_empty() && !item.urls.is_empty())
            || (transfer && !same_key && !unchanged_password && (user.is_empty() || !same_host))
        {
            return CxfMatch::Deferred(if item.archived || item.link_id.is_some() {
                "protected"
            } else if matched.is_some() {
                "multiple"
            } else {
                "identity"
            });
        }
        matched = Some(index);
    }
    // A sibling host alone proves nothing. Only accept an independently
    // confirmed, unique replay on the exact site in the reviewed vault.
    if related {
        let proven = matched.is_some_and(|index| {
            let item = &existing[index];
            !elsewhere && reviewed_vaults.is_some_and(|ids| ids.contains(&item.vault_id))
                && !user.is_empty() && user == item.username.trim()
                && !draft.password.is_empty() && draft.password == item.password
                && hosts.len() == 1 && item.urls.iter().filter_map(|url| crate::model::normalize_host(url))
                    .any(|host| hosts.contains(&host))
        });
        if !proven { return CxfMatch::Deferred("related"); }
    }
    match matched {
        Some(index) => CxfMatch::Existing(index),
        None if transfer && elsewhere => CxfMatch::Deferred("other_vault"),
        None => CxfMatch::New,
    }
}

/// The keys of one vault, kept by the desktop app in the system keychain so AI agents can read
/// that vault while the app is locked (see [`AgentVaultReader`]). Every key version is kept, so
/// entries written before the vault's key was renewed stay readable.
pub struct AgentVaultKeys {
    pub vault_id: uuid::Uuid,
    keys: Vec<(u32, Zeroizing<[u8; 32]>)>,
}

impl AgentVaultKeys {
    /// Domain-separated key for this device's project bindings. Old versions stay
    /// readable after a vault rotation, but every rewrite uses the latest key.
    pub fn project_key(&self, version: Option<u32>) -> Result<(u32, Zeroizing<[u8;32]>)> {
        let (version, key) = self.keys.iter().filter(|(v,_)| version.is_none_or(|wanted| wanted == *v))
            .max_by_key(|(v,_)| *v).ok_or(Error::NoVaultKey)?;
        let mut output = Zeroizing::new([0u8;32]);
        hkdf::Hkdf::<sha2::Sha256>::new(Some(self.vault_id.as_bytes()), key.as_slice())
            .expand(b"localvault-device-project-bindings-v1", output.as_mut())
            .map_err(|_| Error::Crypto("hkdf".into()))?;
        Ok((*version,output))
    }

    /// The text form stored in the keychain: `version:hex` pairs separated by commas.
    pub fn to_secret_string(&self) -> Zeroizing<String> {
        let mut out = Zeroizing::new(String::new());
        for (index, (version, key)) in self.keys.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            out.push_str(&version.to_string());
            out.push(':');
            for byte in key.iter() {
                out.push_str(&format!("{byte:02x}"));
            }
        }
        out
    }

    pub fn from_secret_string(vault_id: uuid::Uuid, text: &str) -> Result<Self> {
        let mut keys = Vec::new();
        for pair in text.split(',').filter(|pair| !pair.is_empty()) {
            let (version, hex) = pair.split_once(':').ok_or(Error::Corrupt)?;
            let version: u32 = version.parse().map_err(|_| Error::Corrupt)?;
            if hex.len() != 64 {
                return Err(Error::Corrupt);
            }
            let mut key = Zeroizing::new([0u8; 32]);
            for (index, slot) in key.iter_mut().enumerate() {
                *slot = u8::from_str_radix(&hex[index * 2..index * 2 + 2], 16)
                    .map_err(|_| Error::Corrupt)?;
            }
            keys.push((version, key));
        }
        if keys.is_empty() {
            return Err(Error::Corrupt);
        }
        Ok(Self { vault_id, keys })
    }
}

impl Store {
    /// The keys AI agents need to read `vault_id` while the app is locked. Refused unless this
    /// device may reveal the vault's secrets and the vault is open to agents.
    pub fn agent_vault_keys(&self, vault_id: uuid::Uuid) -> Result<AgentVaultKeys> {
        if !self.role_of(vault_id)?.can_reveal_secret() {
            return Err(Error::AccessDenied);
        }
        if self.agent_access(vault_id)? == AgentAccess::None {
            return Err(Error::Message(
                "ce coffre est fermé aux agents IA par la personne qui le gère".into(),
            ));
        }
        let mut keys: Vec<(u32, Zeroizing<[u8; 32]>)> = self
            .unlocked()?
            .deks
            .iter()
            .filter(|((id, _), _)| *id == vault_id)
            .map(|((_, version), key)| (*version, key.clone()))
            .collect();
        if keys.is_empty() {
            return Err(Error::NoVaultKey);
        }
        keys.sort_by_key(|(version, _)| *version);
        Ok(AgentVaultKeys { vault_id, keys })
    }
}

/// Reads one vault of a locked vault file with keys kept apart from the master password. It
/// only reads: nothing is written, signed or synced through it.
pub struct AgentVaultReader {
    conn: Connection,
    keys: AgentVaultKeys,
}

impl AgentVaultReader {
    pub fn open(path: &Path, keys: AgentVaultKeys) -> Result<Self> {
        let conn = Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        Ok(Self { conn, keys })
    }

    pub fn vault_id(&self) -> uuid::Uuid {
        self.keys.vault_id
    }

    fn decrypt(&self, row: &StoredItem) -> Option<Item> {
        let (_, key) = self
            .keys
            .keys
            .iter()
            .find(|(version, _)| *version == row.key_version)?;
        let (nonce, cipher) = split_payload(&row.payload).ok()?;
        let aad = item_aad(row.vault_id.as_bytes(), row.item_id.as_bytes(), row.key_version);
        let mut plain = aead_decrypt(key, &nonce, &aad, cipher).ok()?;
        let parsed: serde_json::Result<Item> = serde_json::from_slice(&plain);
        plain.zeroize();
        let item = parsed.ok()?;
        if item.id != row.item_id || item.vault_id != row.vault_id {
            return None;
        }
        Some(Item {
            updated: row.hlc,
            key_version: row.key_version,
            deleted: row.deleted,
            ..item
        })
    }

    /// The vault's live entries, archived and deleted ones left out, sorted by title. An entry
    /// written with a key this reader does not hold yet is skipped until the next unlock.
    pub fn list_items(&self) -> Result<Vec<Item>> {
        let mut stmt = self.conn.prepare(
            "SELECT item_id, vault_id, key_version, payload, hlc_ts, hlc_counter, actor_ed25519, deleted
             FROM items WHERE vault_id = ?1 AND deleted = 0",
        )?;
        let rows = stmt
            .query_map(params![self.keys.vault_id.as_bytes().as_slice()], row_to_stored)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let mut items: Vec<Item> = rows
            .iter()
            .filter_map(|row| self.decrypt(row))
            .filter(|item| !item.archived && !item.purged)
            .collect();
        items.sort_by(|left, right| {
            left.title
                .to_lowercase()
                .cmp(&right.title.to_lowercase())
                .then(left.id.cmp(&right.id))
        });
        Ok(items)
    }

    pub fn get_item(&self, item_id: uuid::Uuid) -> Result<Item> {
        self.list_items()?
            .into_iter()
            .find(|item| item.id == item_id)
            .ok_or(Error::ItemNotFound)
    }
}

fn ensure_score_history(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS score_history (day INTEGER PRIMARY KEY, score INTEGER NOT NULL);",
    )?;
    Ok(())
}

// One random content key per delta, wrapped independently for each active member
// of this vault. No stable device identifier in the header or filename.
const FOLDER_CONTEXT: &[u8] = b"LocalVault/folder/key/v2";
const SLOT_LEN: usize = 32 + 24 + 48;
const MAX_SLOTS: usize = 512;

impl Store {
    pub fn seal_folder_delta(&self, vault_id: uuid::Uuid, plain: &[u8]) -> Result<Vec<u8>> {
        let members = self.all_members(vault_id)?;
        let active: Vec<_> = members.iter().filter(|m| !m.removed).collect();
        let me = self.x25519()?;
        if active.len() > MAX_SLOTS || !active.iter().any(|m| m.x25519 == me) {
            return Err(Error::AccessDenied);
        }
        let key = crate::random_secret()?;
        let mut header = b"LVD2".to_vec();
        header.extend_from_slice(&(active.len() as u16).to_le_bytes());
        for member in active {
            let slot = seal_for(&member.x25519, FOLDER_CONTEXT, &key[..])?;
            header.extend_from_slice(&slot.ephemeral_pub);
            header.extend_from_slice(&slot.nonce);
            header.extend_from_slice(&slot.ciphertext);
        }
        let payload = crate::seal_local(&key, &header, plain)?;
        header.extend_from_slice(&payload);
        Ok(header)
    }

    pub fn open_folder_delta(&self, bytes: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        if bytes.len() < 6 || !bytes.starts_with(b"LVD2") {
            return Err(Error::Corrupt);
        }
        let count = usize::from(u16::from_le_bytes([bytes[4], bytes[5]]));
        let end = 6 + count * SLOT_LEN;
        if !(1..=MAX_SLOTS).contains(&count) || bytes.len() < end + 40 {
            return Err(Error::Corrupt);
        }
        let mut seed = [0; 32];
        seed.copy_from_slice(&self.unlocked()?.exchange_seed[..]);
        let secret = x25519_dalek::StaticSecret::from(seed);
        seed.zeroize();
        for entry in bytes[6..end].as_chunks::<SLOT_LEN>().0 {
            let slot = Sealed {
                ephemeral_pub: entry[..32].try_into().map_err(|_| Error::Corrupt)?,
                nonce: entry[32..56].try_into().map_err(|_| Error::Corrupt)?,
                ciphertext: entry[56..].to_vec(),
            };
            if let Ok(key) = open_sealed(&secret, FOLDER_CONTEXT, &slot) {
                let key = Zeroizing::new(key);
                let key = key.as_slice().try_into().map_err(|_| Error::Corrupt)?;
                return crate::open_local(key, &bytes[..end], &bytes[end..]).map(Zeroizing::new);
            }
        }
        Err(Error::AccessDenied)
    }
}
