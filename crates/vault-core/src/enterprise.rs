//! Company membership is separate from device pairing and the account's avatar.
//! A local opt-in pins the shared vault whose signed memberships define the company.
//! A remote share alone must never opt us into sharing new vaults.
use super::*;
use uuid::Uuid;

type Grant = (MemberRecord, WrappedKeyRecord, Option<MemberLabel>);

impl Store {
    pub(super) fn company_anchor(&self) -> Result<Option<Uuid>> {
        self.conn.execute_batch("CREATE TABLE IF NOT EXISTS company_consent (
            singleton INTEGER PRIMARY KEY CHECK(singleton = 1), vault_id BLOB NOT NULL, proof_by BLOB NOT NULL
        )")?;
        let pinned = self
            .conn
            .query_row(
                "SELECT vault_id FROM company_consent WHERE singleton = 1",
                [],
                |row| row.get::<_, Vec<u8>>(0),
            )
            .optional()?
            .map(uuid_of)
            .transpose()?;
        if pinned.is_some() {
            return Ok(pinned);
        }
        // A linked device can inherit only a company attested by its paired key.
        // This also recovers the founder's consent from signed records after restore.
        let own = self.own_devices()?;
        let actor = self.actor()?;
        for vault in self.member_vaults()? {
            if vault.kind != VaultKind::Shared || !vault.role.is_principal() {
                continue;
            }
            let members = self.active_members(vault.id)?;
            if members.iter().any(|m| {
                m.ed25519 == actor
                    && own.contains(&m.signer_ed25519)
                    && members.iter().any(|owner| {
                        owner.role == Role::CoOwner && owner.ed25519 == m.signer_ed25519
                    })
            }) {
                return Ok(Some(vault.id));
            }
        }
        Ok(None)
    }

    pub(super) fn has_coowners(&self, id: Uuid) -> Result<bool> {
        Ok(self
            .active_members(id)?
            .iter()
            .any(|m| m.role == Role::CoOwner))
    }

    pub fn company_invitation_anchor(&self, requested: Uuid) -> Result<Uuid> {
        let eligible = self.full_access_vaults()?;
        let anchor = self.company_anchor()?.unwrap_or(requested);
        if self.has_account_totp()?.is_none()
            || !eligible.contains(&requested)
            || !eligible.contains(&anchor)
        {
            return Err(Error::AccessDenied);
        }
        Ok(anchor)
    }

    /// The invitee confirms on their own unlocked account. Never store or relay their code.
    pub fn consent_to_company(
        &mut self,
        anchor: Uuid,
        inviter: &[u8; 32],
        code: &str,
    ) -> Result<()> {
        if self.company_anchor()?.is_some() || self.is_own_device(inviter)? {
            return Err(Error::Message(
                "Ce compte est déjà lié à une entreprise ou une demande est en cours.".into(),
            ));
        }
        if self.has_account_totp()?.is_none() || !self.verify_account_totp(code)? {
            return Err(Error::Message("Code 2FA incorrect ou déjà utilisé.".into()));
        }
        if !self.full_access_vaults()?.is_empty() {
            return Err(Error::Message("Utilisez un compte dédié à cette entreprise pour garder vos autres coffres séparés.".into()));
        }
        self.conn.execute(
            "INSERT INTO company_consent VALUES (1, ?1, ?2)",
            params![anchor.as_bytes().as_slice(), inviter.as_slice()],
        )?;
        Ok(())
    }

    pub fn cancel_company_consent(&self, id: Uuid) -> Result<()> {
        if self.company_anchor()? == Some(id)
            && !self
                .member_record(id, &self.actor()?)?
                .is_some_and(|m| m.role == Role::CoOwner && !m.removed)
        {
            self.conn.execute(
                "DELETE FROM company_consent WHERE vault_id = ?1",
                params![id.as_bytes().as_slice()],
            )?;
        }
        Ok(())
    }

    fn company_keys(&self, id: Uuid) -> Result<Vec<MemberRecord>> {
        let Some(me) = self.member_record(id, &self.actor()?)? else {
            return Ok(Vec::new());
        };
        if me.removed || !me.role.is_principal() {
            return Ok(Vec::new());
        }
        let proof = self
            .conn
            .query_row(
                "SELECT proof_by FROM company_consent WHERE singleton = 1",
                [],
                |row| row.get::<_, Vec<u8>>(0),
            )
            .optional()?;
        if let Some(key) = proof
            && me.signer_ed25519.as_slice() != key
        {
            return Err(Error::AccessDenied);
        }
        Ok(self
            .active_members(id)?
            .into_iter()
            .filter(|m| m.role == Role::CoOwner)
            .collect())
    }

    pub(super) fn scoped_company_vaults(&self) -> Result<Vec<Uuid>> {
        let anchor = self.company_anchor()?;
        let mut trusted = self.own_devices()?;
        if let Some(id) = anchor {
            let roster = self.company_keys(id)?;
            if roster.is_empty() {
                return Ok(Vec::new());
            }
            trusted.extend(roster.iter().map(|m| m.ed25519));
            // A linked device may sign a new vault on its owner's behalf. Trust
            // that signature only when the anchor attests the device as well.
            // Device keys stay out of the roster of independent co-owners.
            for member in self.active_members(id)? {
                if member.role == Role::Admin
                    && roster.iter().any(|owner| owner.ed25519 == member.signer_ed25519)
                {
                    trusted.insert(member.ed25519);
                }
            }
        }
        let mut ids = Vec::new();
        for v in self.member_vaults()? {
            if v.kind != VaultKind::Shared || !v.role.is_principal() {
                continue;
            }
            if anchor.is_none() {
                if v.role == Role::Admin && !self.has_coowners(v.id)? {
                    ids.push(v.id);
                }
            } else if self.has_coowners(v.id)?
                && self
                    .member_record(v.id, &self.actor()?)?
                    .is_some_and(|m| trusted.contains(&m.signer_ed25519))
            {
                ids.push(v.id);
            }
        }
        Ok(ids)
    }

    pub(super) fn company_roster(&self) -> Result<Vec<MemberRecord>> {
        let Some(id) = self.company_anchor()? else {
            return Ok(Vec::new());
        };
        let mut people = self.company_keys(id)?;
        if people.is_empty() {
            return Err(Error::Message("Une demande pour devenir propriétaire est en attente. Terminez-la ou annulez-la avant de créer un coffre partagé.".into()));
        }
        if self.vault_record(id)?.kind != VaultKind::Shared || self.has_account_totp()?.is_none() {
            return Err(Error::AccessDenied);
        }
        let actor = self.actor()?;
        people.retain(|m| m.ed25519 != actor);
        Ok(people)
    }

    fn company_grant(
        &mut self,
        id: Uuid,
        version: u32,
        dek: &[u8; 32],
        person: &IdentityPublic,
        email: Option<&str>,
    ) -> Result<Grant> {
        let signer = self.actor()?;
        let mut record = MemberRecord {
            vault_id: id,
            ed25519: person.ed25519,
            x25519: person.x25519,
            role: Role::CoOwner,
            removed: false,
            removal_ts: 0,
            removal_counter: 0,
            signer_ed25519: signer,
            signature: [0; 64],
        };
        self.stamp_member(&mut record)?;
        let name = if let Some(email) = email {
            let mut label = MemberLabel {
                vault_id: id,
                ed25519: person.ed25519,
                label: email.to_owned(),
                signer_ed25519: signer,
                signature: [0; 64],
            };
            label.signature = self.sign_bytes(&label_message(&label))?;
            Some(label)
        } else {
            None
        };
        Ok((
            self.sign_member(record)?,
            self.sign_wrap(id, version, person.x25519, dek)?,
            name,
        ))
    }

    pub(super) fn company_grants(
        &mut self,
        id: Uuid,
        version: u32,
        dek: &[u8; 32],
        roster: &[MemberRecord],
    ) -> Result<Vec<Grant>> {
        let mut grants = Vec::new();
        for m in roster {
            let person = IdentityPublic {
                ed25519: m.ed25519,
                x25519: m.x25519,
            };
            let name = self
                .labels_for(m.vault_id)?
                .into_iter()
                .find(|l| l.ed25519 == m.ed25519);
            grants.push(self.company_grant(
                id,
                version,
                dek,
                &person,
                name.as_ref().map(|l| l.label.as_str()),
            )?);
        }
        Ok(grants)
    }

    /// Called only after approval of a signed owner invitation. Commit the entire set together.
    pub fn grant_company_ownership(
        &mut self,
        anchor: Uuid,
        person: &IdentityPublic,
        email: &str,
        inviter: &str,
    ) -> Result<()> {
        if self.company_invitation_anchor(anchor)? != anchor
            || self.is_own_device(&person.ed25519)?
        {
            return Err(Error::AccessDenied);
        }
        let email = crate::model::member_email(email).ok_or(Error::AccessDenied)?;
        let inviter = crate::model::member_email(inviter).ok_or(Error::AccessDenied)?;
        if email.eq_ignore_ascii_case(&inviter) {
            return Err(Error::AccessDenied);
        }
        let me = self.identity()?;
        let mut grants = Vec::new();
        let initial = self.company_anchor()?.is_none();
        let proof_by = if initial {
            me.ed25519
        } else {
            self.member_record(anchor, &me.ed25519)?
                .ok_or(Error::AccessDenied)?
                .signer_ed25519
        };
        for id in self.full_access_vaults()? {
            if self.transfers_for(id)?.iter().any(|t| t.state.rank() < 2) {
                return Err(Error::Message(
                    "Terminez ou annulez le transfert en cours avant d’inviter un propriétaire."
                        .into(),
                ));
            }
            let version = self.vault_version(id)?;
            let dek = self.copy_dek(id, version)?;
            for (who, label) in [(&me, &inviter), (person, &email)] {
                if !initial && who.ed25519 == me.ed25519 {
                    continue;
                }
                for existing in self.all_members(id)? {
                    if (existing.x25519 == who.x25519) != (existing.ed25519 == who.ed25519) {
                        return Err(Error::AccessDenied);
                    }
                }
                if let Some(existing) = self.member_record(id, &who.ed25519)? {
                    if existing.removed {
                        return Err(Error::AccessDenied);
                    }
                    if existing.role == Role::CoOwner {
                        continue;
                    }
                    if who.ed25519 != me.ed25519 && existing.role.is_owner() {
                        return Err(Error::AccessDenied);
                    }
                }
                grants.push(self.company_grant(id, version, &dek, who, Some(label))?);
            }
        }
        ensure_full_access(&self.conn)?;
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT OR IGNORE INTO company_consent VALUES (1, ?1, ?2)",
            params![anchor.as_bytes().as_slice(), proof_by.as_slice()],
        )?;
        tx.execute(
            "DELETE FROM full_access WHERE ed25519 = ?1",
            params![person.ed25519.as_slice()],
        )?;
        for (member, wrap, label) in grants {
            insert_member(&tx, &member)?;
            insert_wrap(&tx, &wrap)?;
            if let Some(label) = label {
                insert_label(&tx, &label)?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    // An owner may have been offline while someone created a vault or invited a colleague.
    // Only reconcile vaults explicitly marked as belonging to this business.
    pub(super) fn reconcile_coowners(&mut self) -> Result<()> {
        let roster = self.company_roster()?;
        if roster.is_empty() {
            return Ok(());
        }
        for id in self.scoped_company_vaults()? {
            let members = self.all_members(id)?;
            let missing: Vec<_> = roster
                .iter()
                .filter(|person| {
                    !members
                        .iter()
                        .any(|m| m.ed25519 == person.ed25519 || m.x25519 == person.x25519)
                })
                .cloned()
                .collect();
            if missing.is_empty() {
                continue;
            }
            let version = self.vault_version(id)?;
            let dek = self.copy_dek(id, version)?;
            let grants = self.company_grants(id, version, &dek, &missing)?;
            let tx = self.conn.transaction()?;
            for (member, wrap, label) in grants {
                insert_member(&tx, &member)?;
                insert_wrap(&tx, &wrap)?;
                if let Some(label) = label {
                    insert_label(&tx, &label)?;
                }
            }
            tx.commit()?;
        }
        Ok(())
    }
}
