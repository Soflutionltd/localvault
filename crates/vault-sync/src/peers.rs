use rusqlite::{Connection, OptionalExtension, params};

use crate::error::{Error, Result};

pub(crate) struct TrustedPeer {
    pub endpoint_id: String,
    pub device_name: String,
    pub x25519: [u8; 32],
    pub ed25519: [u8; 32],
    pub present_token: Option<String>,
    pub addrs: Vec<String>,
    pub endpoint_signature: Option<String>,
}

pub(crate) struct PeerUpsert<'a> {
    pub endpoint_id: &'a str,
    pub device_name: &'a str,
    pub x25519: &'a [u8; 32],
    pub ed25519: &'a [u8; 32],
    pub present_token: Option<&'a str>,
    pub addrs: Option<&'a [String]>,
    pub endpoint_signature: Option<&'a str>,
}

pub(crate) struct GuardianRecord {
    pub endpoint_id: String,
    pub label: String,
    pub device_name: String,
    pub addrs: Vec<String>,
    pub enrolled_unix: u64,
    pub last_pushed_unix: Option<u64>,
    pub last_blob_bytes: Option<u64>,
    pub last_error: Option<String>,
}

pub(crate) struct GuardedVaultRecord {
    pub owner_ed25519_hex: String,
    pub owner_label: String,
    pub blob_filename: String,
    pub size_bytes: u64,
    pub updated_unix: u64,
}

pub(crate) struct GuardianUpsert<'a> {
    pub endpoint_id: &'a str,
    pub label: &'a str,
    pub device_name: &'a str,
    pub ed25519: &'a [u8; 32],
    pub x25519: &'a [u8; 32],
    pub addrs: &'a [String],
    pub enrolled_unix: u64,
}

pub(crate) struct PeerDb {
    conn: Connection,
}

impl PeerDb {
    pub(crate) fn open(path: &std::path::Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| Error::Db(err.to_string()))?;
        }
        let conn = Connection::open(path).map_err(|err| Error::Db(err.to_string()))?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS trusted (
                endpoint_id TEXT PRIMARY KEY,
                device_name TEXT NOT NULL,
                x25519 BLOB NOT NULL,
                ed25519 BLOB NOT NULL,
                present_token TEXT,
                addrs_json TEXT,
                endpoint_signature TEXT
            );
            CREATE TABLE IF NOT EXISTS issued_tokens (
                token TEXT PRIMARY KEY,
                expires_unix INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS folder_applied (
                folder_path TEXT NOT NULL,
                filename TEXT NOT NULL,
                applied_at INTEGER NOT NULL,
                PRIMARY KEY (folder_path, filename)
            );
            CREATE TABLE IF NOT EXISTS folder_marks (
                folder_path TEXT NOT NULL,
                vault_id BLOB NOT NULL,
                actor BLOB NOT NULL,
                ts INTEGER NOT NULL,
                counter INTEGER NOT NULL,
                PRIMARY KEY (folder_path, vault_id, actor)
            );
            CREATE TABLE IF NOT EXISTS folder_meta (
                folder_path TEXT PRIMARY KEY,
                meta_hash TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS guardians (
                endpoint_id TEXT PRIMARY KEY,
                label TEXT NOT NULL,
                device_name TEXT NOT NULL,
                ed25519 BLOB NOT NULL,
                x25519 BLOB NOT NULL,
                addrs_json TEXT,
                enrolled_unix INTEGER NOT NULL,
                last_pushed_unix INTEGER,
                last_blob_bytes INTEGER,
                last_error TEXT
            );
            CREATE TABLE IF NOT EXISTS guarded_vaults (
                owner_ed25519_hex TEXT PRIMARY KEY,
                owner_label TEXT NOT NULL,
                blob_filename TEXT NOT NULL,
                size_bytes INTEGER NOT NULL,
                updated_unix INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS guardian_restore_tokens (
                token TEXT PRIMARY KEY,
                owner_ed25519_hex TEXT NOT NULL,
                expires_unix INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS sent_invitations (
                token TEXT PRIMARY KEY,
                vault_id TEXT NOT NULL,
                role TEXT NOT NULL,
                email TEXT NOT NULL,
                expires_unix INTEGER NOT NULL,
                state TEXT NOT NULL DEFAULT 'sent',
                req_endpoint_id TEXT,
                req_device_name TEXT,
                req_x25519 BLOB,
                req_ed25519 BLOB,
                req_addrs_json TEXT,
                req_signature TEXT,
                req_unix INTEGER
            );
            CREATE TABLE IF NOT EXISTS joined_invitations (
                token TEXT PRIMARY KEY,
                inviter_endpoint_id TEXT NOT NULL,
                vault_id TEXT NOT NULL,
                vault_name TEXT NOT NULL,
                inviter_label TEXT NOT NULL,
                joined_unix INTEGER NOT NULL,
                added_peer INTEGER NOT NULL DEFAULT 0
            );",
        )
        .map_err(|err| Error::Db(err.to_string()))?;
        let _ = conn.execute("ALTER TABLE trusted ADD COLUMN addrs_json TEXT", []);
        let _ = conn.execute("ALTER TABLE trusted ADD COLUMN endpoint_signature TEXT", []);
        let _ = conn.execute(
            "ALTER TABLE sent_invitations ADD COLUMN full_access INTEGER NOT NULL DEFAULT 0",
            [],
        );
        let _ = conn.execute("ALTER TABLE sent_invitations ADD COLUMN selected_vaults TEXT", []);
        Ok(Self { conn })
    }

    pub(crate) fn upsert(&self, record: PeerUpsert<'_>) -> Result<()> {
        let addrs_json = record
            .addrs
            .filter(|list| !list.is_empty())
            .map(serde_json::to_string)
            .transpose()
            .map_err(|_| Error::Protocol)?;
        self.conn
            .execute(
                "INSERT INTO trusted (endpoint_id, device_name, x25519, ed25519, present_token, addrs_json, endpoint_signature)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(endpoint_id) DO UPDATE SET
                    device_name = excluded.device_name,
                    x25519 = excluded.x25519,
                    ed25519 = excluded.ed25519,
                    present_token = COALESCE(excluded.present_token, trusted.present_token),
                    addrs_json = COALESCE(excluded.addrs_json, trusted.addrs_json),
                    endpoint_signature = COALESCE(excluded.endpoint_signature, trusted.endpoint_signature)",
                params![
                    record.endpoint_id,
                    record.device_name,
                    record.x25519.as_slice(),
                    record.ed25519.as_slice(),
                    record.present_token,
                    addrs_json,
                    record.endpoint_signature
                ],
            )
            .map_err(|err| Error::Db(err.to_string()))?;
        Ok(())
    }

    pub(crate) fn get(&self, endpoint_id: &str) -> Result<Option<TrustedPeer>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT endpoint_id, device_name, x25519, ed25519, present_token, addrs_json, endpoint_signature
                 FROM trusted WHERE endpoint_id = ?1",
            )
            .map_err(|err| Error::Db(err.to_string()))?;
        let row = stmt
            .query_row(params![endpoint_id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Vec<u8>>(2)?,
                    row.get::<_, Vec<u8>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, Option<String>>(6)?,
                ))
            })
            .optional()
            .map_err(|err| Error::Db(err.to_string()))?;
        let Some((
            endpoint_id,
            device_name,
            x25519,
            ed25519,
            present_token,
            addrs_json,
            endpoint_signature,
        )) = row
        else {
            return Ok(None);
        };
        Ok(Some(TrustedPeer {
            endpoint_id,
            device_name,
            x25519: fixed(x25519)?,
            ed25519: fixed(ed25519)?,
            present_token,
            addrs: decode_addrs(addrs_json),
            endpoint_signature,
        }))
    }

    pub(crate) fn list_peers(&self) -> Result<Vec<TrustedPeer>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT endpoint_id, device_name, x25519, ed25519, present_token, addrs_json, endpoint_signature
                 FROM trusted ORDER BY device_name",
            )
            .map_err(|err| Error::Db(err.to_string()))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Vec<u8>>(2)?,
                    row.get::<_, Vec<u8>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, Option<String>>(6)?,
                ))
            })
            .map_err(|err| Error::Db(err.to_string()))?;
        let mut out = Vec::new();
        for row in rows {
            let (
                endpoint_id,
                device_name,
                x25519,
                ed25519,
                present_token,
                addrs_json,
                endpoint_signature,
            ) = row.map_err(|err| Error::Db(err.to_string()))?;
            out.push(TrustedPeer {
                endpoint_id,
                device_name,
                x25519: fixed(x25519)?,
                ed25519: fixed(ed25519)?,
                present_token,
                addrs: decode_addrs(addrs_json),
                endpoint_signature,
            });
        }
        Ok(out)
    }

    pub(crate) fn present_token(&self, endpoint_id: &str) -> Result<Option<String>> {
        Ok(self.get(endpoint_id)?.and_then(|peer| peer.present_token))
    }

    pub(crate) fn clear_present_token(&self, endpoint_id: &str) -> Result<()> {
        self.conn
            .execute(
                "UPDATE trusted SET present_token = NULL WHERE endpoint_id = ?1",
                params![endpoint_id],
            )
            .map_err(|err| Error::Db(err.to_string()))?;
        Ok(())
    }

    pub(crate) fn issue(&self, token: &str, expires_unix: u64) -> Result<()> {
        let expires = i64::try_from(expires_unix).map_err(|_| Error::Clock)?;
        self.conn
            .execute(
                "INSERT INTO issued_tokens (token, expires_unix) VALUES (?1, ?2)",
                params![token, expires],
            )
            .map_err(|err| Error::Db(err.to_string()))?;
        Ok(())
    }

    /// A pairing code of this device is still valid: a new device of the user may connect.
    pub(crate) fn pairing_open(&self, now: u64) -> Result<bool> {
        let now = i64::try_from(now).map_err(|_| Error::Clock)?;
        self.conn
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM issued_tokens WHERE expires_unix >= ?1)",
                params![now],
                |row| row.get(0),
            )
            .map_err(|err| Error::Db(err.to_string()))
    }

    pub(crate) fn take_live_token(&self, token: &str, now: u64) -> Result<bool> {
        let expires: Option<i64> = self
            .conn
            .query_row(
                "SELECT expires_unix FROM issued_tokens WHERE token = ?1",
                params![token],
                |row| row.get(0),
            )
            .optional()
            .map_err(|err| Error::Db(err.to_string()))?;
        self.conn
            .execute("DELETE FROM issued_tokens WHERE token = ?1", params![token])
            .map_err(|err| Error::Db(err.to_string()))?;
        let Some(expires) = expires else {
            return Ok(false);
        };
        let expires = u64::try_from(expires).unwrap_or(0);
        Ok(expires >= now)
    }

    pub(crate) fn list_ids(&self) -> Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT endpoint_id FROM trusted")
            .map_err(|err| Error::Db(err.to_string()))?;
        let rows = stmt
            .query_map([], |row| row.get(0))
            .map_err(|err| Error::Db(err.to_string()))?;
        let mut ids = Vec::new();
        for row in rows {
            ids.push(row.map_err(|err| Error::Db(err.to_string()))?);
        }
        Ok(ids)
    }

    pub(crate) fn is_folder_file_applied(&self, folder_path: &str, filename: &str) -> Result<bool> {
        let found: Option<i64> = self
            .conn
            .query_row(
                "SELECT 1 FROM folder_applied WHERE folder_path = ?1 AND filename = ?2",
                params![folder_path, filename],
                |row| row.get(0),
            )
            .optional()
            .map_err(|err| Error::Db(err.to_string()))?;
        Ok(found.is_some())
    }

    pub(crate) fn mark_folder_file_applied(
        &self,
        folder_path: &str,
        filename: &str,
        applied_at: u64,
    ) -> Result<()> {
        let ts = i64::try_from(applied_at).unwrap_or(i64::MAX);
        self.conn
            .execute(
                "INSERT OR IGNORE INTO folder_applied (folder_path, filename, applied_at)
                 VALUES (?1, ?2, ?3)",
                params![folder_path, filename, ts],
            )
            .map_err(|err| Error::Db(err.to_string()))?;
        Ok(())
    }

    pub(crate) fn folder_marks(&self, folder_path: &str) -> Result<Vec<vault_core::Watermark>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT vault_id, actor, ts, counter FROM folder_marks WHERE folder_path = ?1",
            )
            .map_err(|err| Error::Db(err.to_string()))?;
        let rows = stmt
            .query_map(params![folder_path], |row| {
                Ok((
                    row.get::<_, Vec<u8>>(0)?,
                    row.get::<_, Vec<u8>>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, u32>(3)?,
                ))
            })
            .map_err(|err| Error::Db(err.to_string()))?;
        let mut out = Vec::new();
        for row in rows {
            let (vault_bytes, actor_bytes, ts, counter) =
                row.map_err(|err| Error::Db(err.to_string()))?;
            let vault_id = uuid::Uuid::from_slice(&vault_bytes)
                .map_err(|_| Error::Db("identifiant de coffre invalide".into()))?;
            let actor = fixed(actor_bytes)?;
            out.push(vault_core::Watermark {
                vault_id,
                actor,
                ts: u64::try_from(ts).unwrap_or(0),
                counter,
            });
        }
        Ok(out)
    }

    pub(crate) fn set_folder_marks(
        &self,
        folder_path: &str,
        marks: &[vault_core::Watermark],
    ) -> Result<()> {
        for mark in marks {
            let ts = i64::try_from(mark.ts).unwrap_or(i64::MAX);
            self.conn
                .execute(
                    "INSERT INTO folder_marks (folder_path, vault_id, actor, ts, counter)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT(folder_path, vault_id, actor) DO UPDATE SET
                        ts = CASE
                            WHEN excluded.ts > folder_marks.ts
                              OR (excluded.ts = folder_marks.ts AND excluded.counter > folder_marks.counter)
                            THEN excluded.ts
                            ELSE folder_marks.ts
                        END,
                        counter = CASE
                            WHEN excluded.ts > folder_marks.ts
                              OR (excluded.ts = folder_marks.ts AND excluded.counter > folder_marks.counter)
                            THEN excluded.counter
                            ELSE folder_marks.counter
                        END",
                    params![
                        folder_path,
                        mark.vault_id.as_bytes().as_slice(),
                        mark.actor.as_slice(),
                        ts,
                        mark.counter
                    ],
                )
                .map_err(|err| Error::Db(err.to_string()))?;
        }
        Ok(())
    }

    pub(crate) fn folder_meta_hash(&self, folder_path: &str) -> Result<Option<String>> {
        self.conn
            .query_row(
                "SELECT meta_hash FROM folder_meta WHERE folder_path = ?1",
                params![folder_path],
                |row| row.get(0),
            )
            .optional()
            .map_err(|err| Error::Db(err.to_string()))
    }

    pub(crate) fn set_folder_meta_hash(&self, folder_path: &str, hash: &str) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO folder_meta (folder_path, meta_hash) VALUES (?1, ?2)
                 ON CONFLICT(folder_path) DO UPDATE SET meta_hash = excluded.meta_hash",
                params![folder_path, hash],
            )
            .map_err(|err| Error::Db(err.to_string()))?;
        Ok(())
    }

    pub(crate) fn remove_peer(&self, endpoint_id: &str) -> Result<Option<TrustedPeer>> {
        let existing = self.get(endpoint_id)?;
        if existing.is_some() {
            self.conn
                .execute(
                    "DELETE FROM trusted WHERE endpoint_id = ?1",
                    params![endpoint_id],
                )
                .map_err(|err| Error::Db(err.to_string()))?;
        }
        Ok(existing)
    }

    pub(crate) fn upsert_guardian(&self, rec: GuardianUpsert<'_>) -> Result<()> {
        let addrs_json = if rec.addrs.is_empty() {
            None
        } else {
            Some(serde_json::to_string(rec.addrs).map_err(|_| Error::Protocol)?)
        };
        let enrolled = i64::try_from(rec.enrolled_unix).unwrap_or(i64::MAX);
        self.conn
            .execute(
                "INSERT INTO guardians (endpoint_id, label, device_name, ed25519, x25519, addrs_json, enrolled_unix)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(endpoint_id) DO UPDATE SET
                    label = excluded.label,
                    device_name = excluded.device_name,
                    ed25519 = excluded.ed25519,
                    x25519 = excluded.x25519,
                    addrs_json = COALESCE(excluded.addrs_json, guardians.addrs_json)",
                params![
                    rec.endpoint_id,
                    rec.label,
                    rec.device_name,
                    rec.ed25519.as_slice(),
                    rec.x25519.as_slice(),
                    addrs_json,
                    enrolled,
                ],
            )
            .map_err(|err| Error::Db(err.to_string()))?;
        Ok(())
    }

    pub(crate) fn get_guardian(&self, endpoint_id: &str) -> Result<Option<GuardianRecord>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT endpoint_id, label, device_name, addrs_json, enrolled_unix, last_pushed_unix, last_blob_bytes, last_error
                 FROM guardians WHERE endpoint_id = ?1",
            )
            .map_err(|err| Error::Db(err.to_string()))?;
        let row = stmt
            .query_row(params![endpoint_id], map_guardian_row)
            .optional()
            .map_err(|err| Error::Db(err.to_string()))?;
        row.map(finish_guardian_row).transpose()
    }

    pub(crate) fn list_guardians(&self) -> Result<Vec<GuardianRecord>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT endpoint_id, label, device_name, addrs_json, enrolled_unix, last_pushed_unix, last_blob_bytes, last_error
                 FROM guardians ORDER BY label, device_name",
            )
            .map_err(|err| Error::Db(err.to_string()))?;
        let rows = stmt
            .query_map([], map_guardian_row)
            .map_err(|err| Error::Db(err.to_string()))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(finish_guardian_row(row.map_err(|err| Error::Db(err.to_string()))?)?);
        }
        Ok(out)
    }

    pub(crate) fn record_guardian_push(
        &self,
        endpoint_id: &str,
        pushed_unix: Option<u64>,
        blob_bytes: Option<u64>,
        last_error: Option<&str>,
    ) -> Result<()> {
        let ts = pushed_unix.map(|v| i64::try_from(v).unwrap_or(i64::MAX));
        let size = blob_bytes.map(|v| i64::try_from(v).unwrap_or(i64::MAX));
        self.conn
            .execute(
                "UPDATE guardians
                 SET last_pushed_unix = COALESCE(?2, last_pushed_unix),
                     last_blob_bytes = COALESCE(?3, last_blob_bytes),
                     last_error = ?4
                 WHERE endpoint_id = ?1",
                params![endpoint_id, ts, size, last_error],
            )
            .map_err(|err| Error::Db(err.to_string()))?;
        Ok(())
    }

    pub(crate) fn remove_guardian(&self, endpoint_id: &str) -> Result<Option<GuardianRecord>> {
        let existing = self.get_guardian(endpoint_id)?;
        if existing.is_some() {
            self.conn
                .execute(
                    "DELETE FROM guardians WHERE endpoint_id = ?1",
                    params![endpoint_id],
                )
                .map_err(|err| Error::Db(err.to_string()))?;
        }
        Ok(existing)
    }

    pub(crate) fn upsert_guarded_vault(
        &self,
        owner_ed25519_hex: &str,
        owner_label: &str,
        blob_filename: &str,
        size_bytes: u64,
        updated_unix: u64,
    ) -> Result<()> {
        let size = i64::try_from(size_bytes).unwrap_or(i64::MAX);
        let ts = i64::try_from(updated_unix).unwrap_or(i64::MAX);
        self.conn
            .execute(
                "INSERT INTO guarded_vaults (owner_ed25519_hex, owner_label, blob_filename, size_bytes, updated_unix)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(owner_ed25519_hex) DO UPDATE SET
                    owner_label = excluded.owner_label,
                    blob_filename = excluded.blob_filename,
                    size_bytes = excluded.size_bytes,
                    updated_unix = excluded.updated_unix",
                params![owner_ed25519_hex, owner_label, blob_filename, size, ts],
            )
            .map_err(|err| Error::Db(err.to_string()))?;
        Ok(())
    }

    pub(crate) fn get_guarded_vault(
        &self,
        owner_ed25519_hex: &str,
    ) -> Result<Option<GuardedVaultRecord>> {
        self.conn
            .query_row(
                "SELECT owner_ed25519_hex, owner_label, blob_filename, size_bytes, updated_unix
                 FROM guarded_vaults WHERE owner_ed25519_hex = ?1",
                params![owner_ed25519_hex],
                |row| {
                    Ok(GuardedVaultRecord {
                        owner_ed25519_hex: row.get(0)?,
                        owner_label: row.get(1)?,
                        blob_filename: row.get(2)?,
                        size_bytes: u64::try_from(row.get::<_, i64>(3)?).unwrap_or(0),
                        updated_unix: u64::try_from(row.get::<_, i64>(4)?).unwrap_or(0),
                    })
                },
            )
            .optional()
            .map_err(|err| Error::Db(err.to_string()))
    }

    pub(crate) fn list_guarded_vaults(&self) -> Result<Vec<GuardedVaultRecord>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT owner_ed25519_hex, owner_label, blob_filename, size_bytes, updated_unix
                 FROM guarded_vaults ORDER BY updated_unix DESC",
            )
            .map_err(|err| Error::Db(err.to_string()))?;
        let rows = stmt
            .query_map([], |row| {
                Ok(GuardedVaultRecord {
                    owner_ed25519_hex: row.get(0)?,
                    owner_label: row.get(1)?,
                    blob_filename: row.get(2)?,
                    size_bytes: u64::try_from(row.get::<_, i64>(3)?).unwrap_or(0),
                    updated_unix: u64::try_from(row.get::<_, i64>(4)?).unwrap_or(0),
                })
            })
            .map_err(|err| Error::Db(err.to_string()))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|err| Error::Db(err.to_string()))?);
        }
        Ok(out)
    }

    pub(crate) fn remove_guarded_vault(
        &self,
        owner_ed25519_hex: &str,
    ) -> Result<Option<GuardedVaultRecord>> {
        let existing = self.get_guarded_vault(owner_ed25519_hex)?;
        if existing.is_some() {
            self.conn
                .execute(
                    "DELETE FROM guarded_vaults WHERE owner_ed25519_hex = ?1",
                    params![owner_ed25519_hex],
                )
                .map_err(|err| Error::Db(err.to_string()))?;
            self.conn
                .execute(
                    "DELETE FROM guardian_restore_tokens WHERE owner_ed25519_hex = ?1",
                    params![owner_ed25519_hex],
                )
                .map_err(|err| Error::Db(err.to_string()))?;
        }
        Ok(existing)
    }

    pub(crate) fn issue_guardian_restore_token(
        &self,
        token: &str,
        owner_ed25519_hex: &str,
        expires_unix: u64,
    ) -> Result<()> {
        let expires = i64::try_from(expires_unix).map_err(|_| Error::Clock)?;
        self.conn
            .execute(
                "INSERT INTO guardian_restore_tokens (token, owner_ed25519_hex, expires_unix)
                 VALUES (?1, ?2, ?3)",
                params![token, owner_ed25519_hex, expires],
            )
            .map_err(|err| Error::Db(err.to_string()))?;
        Ok(())
    }

    pub(crate) fn take_guardian_restore_token(
        &self,
        token: &str,
        owner_ed25519_hex: &str,
        now: u64,
    ) -> Result<bool> {
        let row: Option<(String, i64)> = self
            .conn
            .query_row(
                "SELECT owner_ed25519_hex, expires_unix FROM guardian_restore_tokens WHERE token = ?1",
                params![token],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|err| Error::Db(err.to_string()))?;
        self.conn
            .execute(
                "DELETE FROM guardian_restore_tokens WHERE token = ?1",
                params![token],
            )
            .map_err(|err| Error::Db(err.to_string()))?;
        let Some((expected_owner, expires)) = row else {
            return Ok(false);
        };
        let expires = u64::try_from(expires).unwrap_or(0);
        Ok(expected_owner == owner_ed25519_hex && expires >= now)
    }
}

type RawGuardianRow = (
    String,
    String,
    String,
    Option<String>,
    i64,
    Option<i64>,
    Option<i64>,
    Option<String>,
);

fn map_guardian_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawGuardianRow> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
        row.get(7)?,
    ))
}

fn finish_guardian_row(raw: RawGuardianRow) -> Result<GuardianRecord> {
    let (
        endpoint_id,
        label,
        device_name,
        addrs_json,
        enrolled_unix,
        last_pushed_unix,
        last_blob_bytes,
        last_error,
    ) = raw;
    Ok(GuardianRecord {
        endpoint_id,
        label,
        device_name,
        addrs: decode_addrs(addrs_json),
        enrolled_unix: u64::try_from(enrolled_unix).unwrap_or(0),
        last_pushed_unix: last_pushed_unix.map(|v| u64::try_from(v).unwrap_or(0)),
        last_blob_bytes: last_blob_bytes.map(|v| u64::try_from(v).unwrap_or(0)),
        last_error,
    })
}

fn fixed(bytes: Vec<u8>) -> Result<[u8; 32]> {
    bytes
        .try_into()
        .map_err(|_| Error::Db("clé publique tronquée".into()))
}

fn decode_addrs(raw: Option<String>) -> Vec<String> {
    raw.and_then(|json| serde_json::from_str::<Vec<String>>(&json).ok())
        .unwrap_or_default()
}

impl PeerDb {
    pub(crate) fn add_sent_invitation(
        &self,
        token: &str,
        vault_id: &str,
        role: &str,
        email: &str,
        expires_unix: u64,
        (full_access, selected_vaults): (bool, Option<&str>),
    ) -> Result<()> {
        let expires = i64::try_from(expires_unix).map_err(|_| Error::Clock)?;
        self.conn
            .execute(
                "INSERT INTO sent_invitations (token, vault_id, role, email, expires_unix, full_access, selected_vaults)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![token, vault_id, role, email, expires, full_access, selected_vaults],
            )
            .map_err(|err| Error::Db(err.to_string()))?;
        Ok(())
    }

    /// Records who answered a live invitation. A later answer from another device is refused:
    /// the first one to open the file is the one the inviter is asked about.
    pub(crate) fn record_invitation_request(
        &self,
        token: &str,
        now: u64,
        request: &InvitationRequestUpsert<'_>,
    ) -> Result<Option<bool>> {
        let now = i64::try_from(now).map_err(|_| Error::Clock)?;
        let addrs_json = serde_json::to_string(request.addrs).map_err(|_| Error::Protocol)?;
        let was_waiting: bool = self
            .conn
            .query_row(
                "SELECT state = 'sent' FROM sent_invitations WHERE token = ?1",
                params![token],
                |row| row.get(0),
            )
            .optional()
            .map_err(|err| Error::Db(err.to_string()))?
            .unwrap_or(false);
        let changed = self
            .conn
            .execute(
                "UPDATE sent_invitations SET state = 'requested', req_endpoint_id = ?2,
                   req_device_name = ?3, req_x25519 = ?4, req_ed25519 = ?5,
                   req_addrs_json = ?6, req_signature = ?7, req_unix = ?8
                 WHERE token = ?1 AND expires_unix >= ?8
                   AND (state = 'sent' OR (state = 'requested' AND req_endpoint_id = ?2
                     AND req_x25519 = ?4 AND req_ed25519 = ?5))",
                params![
                    token,
                    request.endpoint_id,
                    request.device_name,
                    request.x25519.as_slice(),
                    request.ed25519.as_slice(),
                    addrs_json,
                    request.endpoint_signature,
                    now
                ],
            )
            .map_err(|err| Error::Db(err.to_string()))?;
        // Some(true) the first time someone answers, Some(false) when the same device asks again.
        Ok((changed > 0).then_some(was_waiting))
    }

    /// Forgets the invitations sent from this device that can no longer be opened.
    pub(crate) fn purge_expired_invitations(&self, now: u64) -> Result<()> {
        let now = i64::try_from(now).map_err(|_| Error::Clock)?;
        self.conn
            .execute("DELETE FROM sent_invitations WHERE expires_unix < ?1", params![now])
            .map_err(|err| Error::Db(err.to_string()))?;
        Ok(())
    }

    pub(crate) fn sent_invitations(&self) -> Result<Vec<SentInvitationRow>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT token, vault_id, role, email, expires_unix, state, req_endpoint_id,
                        req_device_name, req_x25519, req_ed25519, req_addrs_json, req_signature,
                        req_unix, full_access, selected_vaults
                 FROM sent_invitations ORDER BY expires_unix DESC",
            )
            .map_err(|err| Error::Db(err.to_string()))?;
        let rows = stmt
            .query_map([], |row| {
                Ok(SentInvitationRow {
                    token: row.get(0)?,
                    vault_id: row.get(1)?,
                    role: row.get(2)?,
                    email: row.get(3)?,
                    expires_unix: u64::try_from(row.get::<_, i64>(4)?).unwrap_or(0),
                    state: row.get(5)?,
                    req_endpoint_id: row.get(6)?,
                    req_device_name: row.get(7)?,
                    req_x25519: row.get(8)?,
                    req_ed25519: row.get(9)?,
                    req_addrs_json: row.get(10)?,
                    req_signature: row.get(11)?,
                    req_unix: row.get::<_, Option<i64>>(12)?.and_then(|v| u64::try_from(v).ok()),
                    full_access: row.get(13)?,
                    selected_vaults: row.get(14)?,
                })
            })
            .map_err(|err| Error::Db(err.to_string()))?;
        rows.collect::<std::result::Result<_, _>>()
            .map_err(|err| Error::Db(err.to_string()))
    }

    pub(crate) fn delete_sent_invitation(&self, token: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM sent_invitations WHERE token = ?1", params![token])
            .map_err(|err| Error::Db(err.to_string()))?;
        Ok(())
    }

    pub(crate) fn begin_join(&self) -> Result<rusqlite::Transaction<'_>> {
        self.conn.unchecked_transaction().map_err(|err| Error::Db(err.to_string()))
    }

    pub(crate) fn add_joined_invitation(&self, row: &JoinedInvitationRow) -> Result<()> {
        let joined = i64::try_from(row.joined_unix).map_err(|_| Error::Clock)?;
        self.conn
            .execute(
                "INSERT OR REPLACE INTO joined_invitations
                   (token, inviter_endpoint_id, vault_id, vault_name, inviter_label, joined_unix,
                    added_peer)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    row.token,
                    row.inviter_endpoint_id,
                    row.vault_id,
                    row.vault_name,
                    row.inviter_label,
                    joined,
                    row.added_peer
                ],
            )
            .map_err(|err| Error::Db(err.to_string()))?;
        Ok(())
    }

    pub(crate) fn joined_invitations(&self) -> Result<Vec<JoinedInvitationRow>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT token, inviter_endpoint_id, vault_id, vault_name, inviter_label, joined_unix,
                        added_peer
                 FROM joined_invitations ORDER BY joined_unix DESC",
            )
            .map_err(|err| Error::Db(err.to_string()))?;
        let rows = stmt
            .query_map([], |row| {
                Ok(JoinedInvitationRow {
                    token: row.get(0)?,
                    inviter_endpoint_id: row.get(1)?,
                    vault_id: row.get(2)?,
                    vault_name: row.get(3)?,
                    inviter_label: row.get(4)?,
                    joined_unix: u64::try_from(row.get::<_, i64>(5)?).unwrap_or(0),
                    added_peer: row.get(6)?,
                })
            })
            .map_err(|err| Error::Db(err.to_string()))?;
        rows.collect::<std::result::Result<_, _>>()
            .map_err(|err| Error::Db(err.to_string()))
    }

    pub(crate) fn delete_joined_invitation(&self, token: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM joined_invitations WHERE token = ?1", params![token])
            .map_err(|err| Error::Db(err.to_string()))?;
        Ok(())
    }
}

pub(crate) struct InvitationRequestUpsert<'a> {
    pub endpoint_id: &'a str,
    pub device_name: &'a str,
    pub x25519: &'a [u8; 32],
    pub ed25519: &'a [u8; 32],
    pub addrs: &'a [String],
    pub endpoint_signature: Option<&'a str>,
}

pub(crate) struct SentInvitationRow {
    pub token: String,
    pub vault_id: String,
    pub role: String,
    pub email: String,
    pub expires_unix: u64,
    pub state: String,
    pub req_endpoint_id: Option<String>,
    pub req_device_name: Option<String>,
    pub req_x25519: Option<Vec<u8>>,
    pub req_ed25519: Option<Vec<u8>>,
    pub req_addrs_json: Option<String>,
    pub req_signature: Option<String>,
    pub req_unix: Option<u64>,
    /// Once let in, the person receives every shared vault of the inviter.
    pub full_access: bool,
    pub selected_vaults: Option<String>,
}

pub(crate) struct JoinedInvitationRow {
    pub token: String,
    pub inviter_endpoint_id: String,
    pub vault_id: String,
    pub vault_name: String,
    pub inviter_label: String,
    pub joined_unix: u64,
    /// The inviter's device was unknown before the file was opened: it is forgotten again if
    /// the invitation is given up.
    pub added_peer: bool,
}
