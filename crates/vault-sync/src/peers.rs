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
            );",
        )
        .map_err(|err| Error::Db(err.to_string()))?;
        let _ = conn.execute("ALTER TABLE trusted ADD COLUMN addrs_json TEXT", []);
        let _ = conn.execute("ALTER TABLE trusted ADD COLUMN endpoint_signature TEXT", []);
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
