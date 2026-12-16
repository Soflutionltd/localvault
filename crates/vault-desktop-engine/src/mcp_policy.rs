//! Device-local MCP permissions. Grants are scoped to one dispatch, never deserialized.
use super::{AppState, Item, Uuid, Value, settings, touch};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Allow,
    Ask,
    Deny,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    Search,
    Password,
    Totp,
    Create,
    Edit,
    Delete,
    Attachment,
}
use Decision::*;
use Permission::*;

impl Permission {
    pub const ALL: [Self; 7] = [Search, Password, Totp, Create, Edit, Delete, Attachment];
    pub fn label(self) -> &'static str {
        match self {
            Search => "Rechercher des identifiants",
            Password => "Lire les mots de passe",
            Totp => "Lire les codes 2FA",
            Create => "Créer une fiche",
            Edit => "Modifier une fiche",
            Delete => "Supprimer une fiche",
            Attachment => "Lire les pièces jointes",
        }
    }
}

type Rules = BTreeMap<Permission, Decision>;
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    defaults: Rules,
    vaults: BTreeMap<String, Rules>,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            defaults: Permission::ALL
                .into_iter()
                .map(|p| {
                    (
                        p,
                        match p {
                            Search => Allow,
                            Delete => Deny,
                            _ => Ask,
                        },
                    )
                })
                .collect(),
            vaults: BTreeMap::new(),
        }
    }
}

impl Policy {
    pub fn decision(&self, vault: Option<&str>, p: Permission) -> Decision {
        vault
            .and_then(|id| self.vaults.get(id))
            .and_then(|r| r.get(&p))
            .or_else(|| self.defaults.get(&p))
            .copied()
            .unwrap_or(Deny)
    }
    pub fn set(&mut self, vault: Option<&str>, p: Permission, d: Decision) {
        if let Some(id) = vault {
            self.vaults.entry(id.to_owned()).or_default().insert(p, d);
        } else {
            self.defaults.insert(p, d);
        }
    }
    pub fn customized(&self, id: &str) -> bool {
        self.vaults.contains_key(id)
    }
    pub fn reset(&mut self, id: &str) {
        self.vaults.remove(id);
    }
    fn path() -> std::path::PathBuf {
        settings::settings_path().with_file_name("mcp-permissions.json")
    }
    fn validate(self) -> Result<Self, String> {
        if self.defaults.len() != Permission::ALL.len()
            || self
                .vaults
                .keys()
                .any(|id| !Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == *id))
        {
            return Err("Autorisations MCP invalides.".into());
        }
        Ok(self)
    }
    pub fn load() -> Result<Self, String> {
        Self::read(&Self::path())
    }
    fn read(path: &std::path::Path) -> Result<Self, String> {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice::<Self>(&bytes)
                .map_err(|_| "Autorisations MCP illisibles.")?
                .validate(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("Lecture des autorisations MCP impossible ({e}).")),
        }
    }
    pub(super) async fn save(self, state: &AppState, previous: Self) -> Result<(), String> {
        let policy = self.validate()?;
        let generation = state.generation();
        let _guard = state.touch_unlock_lock.lock().await;
        touch::confirm_presence("modifier les autorisations des agents MCP").await?;
        if state.generation() != generation || Self::load()? != previous {
            return Err("Les réglages ont changé. Rouvrez les réglages MCP.".into());
        }
        settings::save_to_path(&policy, &Self::path())
    }
}

type Grants = BTreeSet<(Option<Uuid>, Permission)>;

/// A pending approval stops the operation before returning data or performing a write.
/// After the OS prompt we resolve the item and its vault again with the same request.
pub(super) struct Access {
    policy: Policy,
    approved: Grants,
    pending: Grants,
    pub(super) waits: bool,
}
impl Access {
    pub(super) fn new(policy: Policy) -> Self {
        Self {
            policy,
            approved: Grants::new(),
            pending: Grants::new(),
            waits: false,
        }
    }
    fn decision(&self, id: Option<Uuid>, p: Permission) -> Decision {
        self.policy
            .decision(id.map(|v| v.to_string()).as_deref(), p)
    }
    pub(super) fn require(
        &mut self,
        id: Option<Uuid>,
        permissions: &[Permission],
        plan: bool,
    ) -> Result<(), String> {
        if permissions.iter().any(|&p| self.decision(id, p) == Deny) {
            return Err("Action interdite par les autorisations MCP.".into());
        }
        for &p in permissions {
            if self.decision(id, p) == Ask && !self.approved.contains(&(id, p)) {
                self.waits = true;
                if !plan {
                    self.pending.insert((id, p));
                }
            }
        }
        if self.pending.is_empty() {
            Ok(())
        } else {
            Err("Confirmation requise.".into())
        }
    }
    pub(super) fn searchable(&mut self, id: Uuid) -> bool {
        self.require(Some(id), &[Search], false).is_ok()
    }
    pub(super) fn reveal(&mut self, item: &Item, code_only: bool) -> Result<Disclosure, String> {
        let id = Some(item.vault_id);
        let password = !code_only && self.decision(id, Password) != Deny;
        let code = code_only || (item.totp_uri.is_some() && self.decision(id, Totp) != Deny);
        let mut permissions = Vec::new();
        if password {
            permissions.push(Password);
        }
        if code {
            permissions.push(Totp);
        }
        if permissions.is_empty() {
            return Err("Lecture interdite par les autorisations MCP.".into());
        }
        self.require(id, &permissions, false)?;
        Ok(Disclosure { password, code })
    }
    pub(super) fn prompt(&self) -> Option<String> {
        if self.pending.is_empty() {
            return None;
        }
        let labels = self
            .pending
            .iter()
            .map(|(_, p)| *p)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(Permission::label)
            .collect::<Vec<_>>()
            .join(", ");
        Some(format!("autoriser cette demande MCP ({labels})"))
    }
    pub(super) fn approve(&mut self) {
        self.approved = std::mem::take(&mut self.pending);
    }
}

pub(super) struct Disclosure {
    password: bool,
    code: bool,
}
impl Disclosure {
    pub(super) fn filter(&self, mut item: Value) -> Value {
        if let Some(fields) = item.as_object_mut() {
            if !self.password {
                for key in ["password", "custom_fields", "notes"] {
                    fields.remove(key);
                }
            }
            if !self.code {
                fields.retain(|key, _| !key.starts_with("totp"));
            }
        }
        item
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overrides_are_sparse_persistent_and_corruption_blocks_access() {
        let dir = std::env::temp_dir().join(format!("lv-mcp-{}", Uuid::new_v4()));
        let path = dir.join("rules.json");
        let mut policy = Policy::read(&path).unwrap();
        let id = Uuid::new_v4().to_string();
        assert_eq!(policy.decision(None, Search), Allow);
        assert_eq!(policy.decision(None, Delete), Deny);
        for p in [Password, Totp, Create, Edit, Attachment] {
            assert_eq!(policy.decision(None, p), Ask);
        }
        policy.set(Some(&id), Password, Deny);
        policy.set(None, Totp, Allow);
        settings::save_to_path(&policy, &path).unwrap();
        let mut restored = Policy::read(&path).unwrap();
        assert_eq!(restored.decision(Some(&id), Totp), Allow);
        assert_eq!(restored.decision(Some(&id), Password), Deny);
        assert_eq!(restored.decision(None, Password), Ask);
        restored.reset(&id);
        assert_eq!(restored.decision(Some(&id), Password), Ask);
        std::fs::write(&path, b"{}").unwrap();
        assert!(Policy::read(&path).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
    #[test]
    fn grant_is_bound_to_the_requested_vault_and_action() {
        let mut access = Access::new(Policy::default());
        let id = Some(Uuid::new_v4());
        assert!(access.require(id, &[Attachment], false).is_err());
        access.approve();
        assert!(access.require(id, &[Attachment], false).is_ok());
        assert!(
            access
                .require(Some(Uuid::new_v4()), &[Attachment], false)
                .is_err()
        );
        assert!(access.require(id, &[Password], false).is_err());
    }
}
