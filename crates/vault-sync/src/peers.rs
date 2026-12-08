use rusqlite::{Connection, OptionalExtension, params};

use crate::error::{Error, Result};

pub(crate) struct TrustedPeer {
    pub x25519: [u8; 32],
    pub ed25519: [u8; 32],
    pub present_token: Option<String>,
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
                present_token TEXT
            );
            CREATE TABLE IF NOT EXISTS issued_tokens (
                token TEXT PRIMARY KEY,
                expires_unix INTEGER NOT NULL
            );",
        )
        .map_err(|err| Error::Db(err.to_string()))?;
        Ok(Self { conn })
    }

    pub(crate) fn upsert(
        &self,
        endpoint_id: &str,
        device_name: &str,
        x25519: &[u8; 32],
        ed25519: &[u8; 32],
        present_token: Option<&str>,
    ) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO trusted (endpoint_id, device_name, x25519, ed25519, present_token)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(endpoint_id) DO UPDATE SET
                    device_name = excluded.device_name,
                    x25519 = excluded.x25519,
                    ed25519 = excluded.ed25519,
                    present_token = COALESCE(excluded.present_token, trusted.present_token)",
                params![
                    endpoint_id,
                    device_name,
                    x25519.as_slice(),
                    ed25519.as_slice(),
                    present_token
                ],
            )
            .map_err(|err| Error::Db(err.to_string()))?;
        Ok(())
    }

    pub(crate) fn get(&self, endpoint_id: &str) -> Result<Option<TrustedPeer>> {
        let mut stmt = self
            .conn
            .prepare("SELECT x25519, ed25519, present_token FROM trusted WHERE endpoint_id = ?1")
            .map_err(|err| Error::Db(err.to_string()))?;
        let row = stmt
            .query_row(params![endpoint_id], |row| {
                Ok((
                    row.get::<_, Vec<u8>>(0)?,
                    row.get::<_, Vec<u8>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            })
            .optional()
            .map_err(|err| Error::Db(err.to_string()))?;
        let Some((x25519, ed25519, present_token)) = row else {
            return Ok(None);
        };
        Ok(Some(TrustedPeer {
            x25519: fixed(x25519)?,
            ed25519: fixed(ed25519)?,
            present_token,
        }))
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
}

fn fixed(bytes: Vec<u8>) -> Result<[u8; 32]> {
    bytes
        .try_into()
        .map_err(|_| Error::Db("clé publique tronquée".into()))
}
