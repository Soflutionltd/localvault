//! A local profile's kind is separate from editable preferences and artwork.
//! Vault membership and cryptographic proofs are still required independently.
use super::{Deserialize, Serialize, save_to_path, settings_path};
use std::path::{Path, PathBuf};
use vault_core::Role;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AccountType {
    #[default]
    Personal,
    Organization,
}

impl AccountType {
    fn path(id: &str) -> PathBuf {
        settings_path().with_file_name(format!("account-type-{}.json", hex::encode(id)))
    }

    pub fn load(id: &str) -> Self {
        Self::saved(id).unwrap_or_default()
    }

    pub fn saved(id: &str) -> Option<Self> {
        Self::read(&Self::path(id))
    }

    /// The first choice is made from the unlocked legacy profile. Never overwrite another session.
    pub fn classify_legacy(self, id: &str) -> Result<(), String> {
        let path = Self::path(id);
        let stage = path.with_extension(format!("{}.json", uuid::Uuid::new_v4()));
        save_to_path(&self, &stage)?;
        let saved = std::fs::hard_link(&stage, &path);
        let _ = std::fs::remove_file(stage);
        saved.map_err(|_| {
            "Impossible d’enregistrer le type de ce compte. Rouvrez les réglages.".to_owned()
        })
    }

    fn read(path: &Path) -> Option<Self> {
        serde_json::from_slice(&std::fs::read(path).ok()?).ok()
    }

    pub(crate) fn initialize(self, id: &str) -> Result<(), String> {
        save_to_path(&self, &Self::path(id))
    }

    pub fn is_organization(self) -> bool {
        self == Self::Organization
    }

    pub(crate) fn check_grant(self, role: Role, all: bool) -> Result<(), String> {
        if self.is_organization()
            || (!all && matches!(role, Role::Editor | Role::ReadOnly | Role::Autofill))
        {
            Ok(())
        } else {
            Err("Ce droit est réservé aux comptes d’organisation.".into())
        }
    }

    pub(crate) fn initialize_pairing(id: &str, payload: &str) -> Result<(), String> {
        match Self::paired(payload) {
            Some(kind) => kind.initialize(id),
            None => Ok(()),
        }
    }

    pub(crate) fn paired(payload: &str) -> Option<Self> {
        #[derive(Deserialize)]
        struct Profile {
            account_type: AccountType,
        }
        serde_json::from_str::<Profile>(payload)
            .ok()
            .map(|p| p.account_type)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_organizations_can_grant_management_or_global_access() {
        for role in [Role::Owner, Role::Admin, Role::Manager, Role::CoOwner] {
            assert!(AccountType::Personal.check_grant(role, false).is_err());
            assert!(AccountType::Organization.check_grant(role, true).is_ok());
        }
        for role in [Role::Editor, Role::ReadOnly, Role::Autofill] {
            assert!(AccountType::Personal.check_grant(role, false).is_ok());
            assert!(AccountType::Personal.check_grant(role, true).is_err());
        }
        assert_eq!(
            AccountType::paired(r#"{"account_type":"organization"}"#),
            Some(AccountType::Organization)
        );
        assert_eq!(AccountType::paired("{}"), None);
        assert_eq!(AccountType::paired(r#"{"account_type":"unknown"}"#), None);
    }
}
