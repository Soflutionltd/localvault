//! Local security events, separate from the signed history of item edits.
use super::*;
fn agent_read(detail: &str) -> bool {
    detail.ends_with("read by an agent") || detail.ends_with("read by an agent while locked")
}

impl ActivityEvent {
    pub fn is_usage(&self) -> bool {
        matches!(
            self.kind.as_str(),
            "field_copy"
                | "field_view"
                | "browser_fill"
                | "browser_read"
                | "browser_totp"
                | "passkey_sign"
        ) || (self.kind == "agent" && agent_read(&self.detail))
    }
}

impl Store {
    /// A zero duration selects six calendar months. The choice belongs to the device.
    pub fn set_activity_retention(&mut self, days: u8) -> Result<()> {
        self.unlocked()?;
        if !matches!(days, 0 | 7 | 14) {
            return Err(Error::Message("Invalid activity retention".into()));
        }
        ensure_activity_and_alerts_tables(&self.conn)?;
        self.activity_days = days;
        self.expire_activity()?;
        Ok(())
    }

    pub fn record_activity_at(
        &self,
        created_at: u64,
        kind: &str,
        title: &str,
        detail: &str,
        item_id: Option<uuid::Uuid>,
        vault_id: Option<uuid::Uuid>,
    ) -> Result<()> {
        self.unlocked()?;
        ensure_activity_and_alerts_tables(&self.conn)?;
        let cutoff = self.expire_activity()?;
        // Never resurrect expired events queued while a device was locked.
        if created_at < cutoff {
            return Ok(());
        }
        self.append_activity(created_at, kind, title, detail, item_id, vault_id)
    }

    // Subtract six UTC calendar months, clamping the day to the last day of the
    // target month. Keep the time of day and milliseconds, including leap days.
    fn expire_activity(&self) -> Result<u64> {
        let now = self.now();
        // Older failed unlocks used Unix seconds instead of milliseconds.
        if now >= 1_000_000_000_000 {
            self.conn.execute("UPDATE activity_log SET created_at = created_at * 1000 WHERE created_at BETWEEN 1000000000 AND 4102444799", [])?;
        }
        let cutoff = if self.activity_days == 0 {
            let start: i64 = self.conn.query_row(
            "SELECT strftime('%s', ?1, 'unixepoch', 'start of month', '-6 months') * 1000
               + (min(CAST(strftime('%d', ?1, 'unixepoch') AS INTEGER),
                      CAST(strftime('%d', ?1, 'unixepoch', 'start of month', '-5 months', '-1 day') AS INTEGER)) - 1) * 86400000",
            params![(now / 1000) as i64], |row| row.get(0)
        )?;
            (start + (now % 86_400_000) as i64).max(0) as u64
        } else {
            now.saturating_sub(u64::from(self.activity_days) * 86_400_000)
        };
        self.conn.execute(
            "DELETE FROM activity_log WHERE created_at < ?1",
            params![cutoff as i64],
        )?;
        Ok(cutoff)
    }

    fn append_activity(
        &self,
        created_at: u64,
        kind: &str,
        title: &str,
        detail: &str,
        item_id: Option<uuid::Uuid>,
        vault_id: Option<uuid::Uuid>,
    ) -> Result<()> {
        let unlocked = self.unlocked()?;
        let mut identity = [0u8; 64];
        identity[..32].copy_from_slice(&*unlocked.signing_seed);
        identity[32..].copy_from_slice(&*unlocked.exchange_seed);
        let log_key = Zeroizing::new(derive_activity_log_key(&identity)?);
        identity.zeroize();

        #[derive(serde::Serialize)]
        struct Payload<'a> {
            kind: &'a str,
            title: &'a str,
            detail: &'a str,
            item_id: Option<String>,
            vault_id: Option<String>,
        }

        let payload = Payload {
            kind,
            title,
            detail,
            item_id: item_id.map(|id| id.to_string()),
            vault_id: vault_id.map(|id| id.to_string()),
        };
        let mut plain = serde_json::to_vec(&payload)
            .map_err(|e| Error::Message(format!("activity json: {e}")))?;
        let nonce = random_bytes::<24>()?;
        let ct = aead_encrypt(&log_key, &nonce, b"localvault-activity-log-v1", &plain);
        plain.zeroize();
        let ct = ct?;

        self.conn.execute(
            "INSERT INTO activity_log (created_at, nonce, payload_ct) VALUES (?1, ?2, ?3)",
            params![created_at as i64, nonce.as_slice(), ct.as_slice()],
        )?;
        Ok(())
    }

    pub fn list_activity(&self, limit: usize) -> Result<Vec<ActivityEvent>> {
        self.unlocked()?;
        ensure_activity_and_alerts_tables(&self.conn)?;
        let cutoff = self.expire_activity()?;
        self.activity_range(cutoff, i64::MAX as u64, limit)
    }

    pub fn item_activity(&self, item_id: uuid::Uuid) -> Result<Vec<ActivityEvent>> {
        let item = self.get_item_any(item_id)?;
        self.role_of(item.vault_id)?;
        let id = item_id.to_string();
        let vault = item.vault_id.to_string();
        Ok(self
            .list_activity(usize::MAX)?
            .into_iter()
            .filter(|event| {
                event.item_id.as_ref() == Some(&id) && event.vault_id.as_ref() == Some(&vault)
            })
            .collect())
    }

    fn activity_range(&self, from: u64, until: u64, limit: usize) -> Result<Vec<ActivityEvent>> {
        let unlocked = self.unlocked()?;
        let cap = i64::try_from(limit).unwrap_or(i64::MAX);
        let mut stmt = self.conn.prepare(
            "SELECT id, created_at, nonce, payload_ct
             FROM activity_log
             WHERE created_at BETWEEN ?2 AND ?3 ORDER BY created_at DESC, id DESC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![cap, from as i64, until as i64], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, Vec<u8>>(2)?,
                r.get::<_, Vec<u8>>(3)?,
            ))
        })?;

        let mut identity = [0u8; 64];
        identity[..32].copy_from_slice(&*unlocked.signing_seed);
        identity[32..].copy_from_slice(&*unlocked.exchange_seed);
        let log_key = Zeroizing::new(derive_activity_log_key(&identity)?);
        identity.zeroize();

        #[derive(serde::Deserialize)]
        struct Payload {
            kind: String,
            title: String,
            detail: String,
            item_id: Option<String>,
            vault_id: Option<String>,
        }

        let mut out = Vec::new();
        for row in rows {
            let (id, created_at, nonce_vec, ct) = row?;
            let Ok(nonce): std::result::Result<[u8; 24], _> = nonce_vec.try_into() else {
                continue;
            };
            let Ok(mut plain) = aead_decrypt(&log_key, &nonce, b"localvault-activity-log-v1", &ct)
            else {
                continue;
            };
            let parsed: std::result::Result<Payload, _> = serde_json::from_slice(&plain);
            plain.zeroize();
            if let Ok(p) = parsed {
                out.push(ActivityEvent {
                    id,
                    created_at: created_at.max(0) as u64,
                    kind: p.kind,
                    title: p.title,
                    detail: p.detail,
                    item_id: p.item_id,
                    vault_id: p.vault_id,
                });
            }
        }
        Ok(out)
    }
}
