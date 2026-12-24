//! The pilot's own vault: a file in the temporary folder, filled with made-up entries. The pilot
//! never opens the real accounts.

use std::path::{Path, PathBuf};

use vault_core::{
    CustomField, ItemDraft, ItemKind, KdfParams, PasswordOptions, Store, VaultKind,
    build_totp_otpauth_uri, generate_password, generate_totp_secret,
};
use zeroize::Zeroizing;

pub fn demo_vault_path() -> PathBuf {
    std::env::temp_dir()
        .join("localvault-gpui-pilot")
        .join("vault.db")
}

/// Opens the demo vault, creating it on first use. An empty one receives the sample entries.
pub fn open_demo_vault(path: &Path, password: &str) -> Result<Store, String> {
    let mut store = if path.exists() {
        Store::open(path, password).map_err(|_| "Mot de passe incorrect.".to_string())?
    } else {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|err| format!("Dossier de démonstration impossible à créer : {err}"))?;
        }
        Store::create(path, password, &KdfParams::default())
            .map_err(|err| format!("Coffre de démonstration impossible à créer : {err}"))?
    };
    store.set_app(vault_core::AppKind::Desktop);
    let personal = store
        .ensure_personal_vault()
        .map_err(|err| format!("Coffre Personnel indisponible : {err}"))?;
    let has_entries = !store
        .list_all_items()
        .map_err(|err| format!("Éléments illisibles : {err}"))?
        .is_empty();
    if !has_entries {
        seed(&mut store, personal).map_err(|err| format!("Exemples impossibles à créer : {err}"))?;
    }
    Ok(store)
}

struct Sample {
    kind: ItemKind,
    title: &'static str,
    username: &'static str,
    url: &'static str,
    favorite: bool,
    with_totp: bool,
    with_password: bool,
    notes: &'static str,
    tags: &'static [&'static str],
    fields: &'static [(&'static str, &'static str, &'static str)],
}

const fn login(title: &'static str, username: &'static str, url: &'static str) -> Sample {
    Sample {
        kind: ItemKind::Login,
        title,
        username,
        url,
        favorite: false,
        with_totp: false,
        with_password: true,
        notes: "",
        tags: &[],
        fields: &[],
    }
}

fn seed(store: &mut Store, personal: uuid::Uuid) -> vault_core::Result<()> {
    let restaurant = store.create_vault("Restaurant", VaultKind::Shared)?;
    store.set_vault_details(
        restaurant,
        "Restaurant",
        "fluent:fork-and-knife-with-plate",
        "Fournisseurs et tablettes",
    )?;
    let family = store.create_vault("Famille", VaultKind::Shared)?;

    let samples: [(uuid::Uuid, Sample); 8] = [
        (
            personal,
            Sample {
                favorite: true,
                with_totp: true,
                tags: &["perso"],
                ..login("Boulangerie en ligne", "camille@exemple.fr", "https://boulangerie.exemple.fr")
            },
        ),
        (
            personal,
            Sample {
                with_totp: true,
                ..login("Banque Démo", "camille.martin", "https://banque.exemple.fr")
            },
        ),
        (personal, login("Messagerie", "camille@exemple.fr", "https://mail.exemple.fr")),
        (
            restaurant,
            login("Fournisseur légumes", "commandes@exemple.fr", "https://legumes.exemple.fr"),
        ),
        (
            restaurant,
            Sample {
                kind: ItemKind::Wifi,
                url: "",
                fields: &[("Nom du réseau", "Salle-Invités", "text")],
                ..login("Wi-Fi de la salle", "", "")
            },
        ),
        (
            personal,
            Sample {
                kind: ItemKind::SecureNote,
                with_password: false,
                notes: "Le code change chaque trimestre. Demander le nouveau au gardien.",
                ..login("Code du local vélo", "", "")
            },
        ),
        (
            family,
            Sample {
                kind: ItemKind::Card,
                with_password: false,
                fields: &[
                    ("Titulaire", "Camille Martin", "text"),
                    ("Type", "mc", "text"),
                    // A number the networks publish for tests: it belongs to no one.
                    ("Numéro", "5555 5555 5555 4444", "text"),
                    ("Date d'expiration", "08 / 2029", "text"),
                ],
                ..login("Carte commune", "", "")
            },
        ),
        (
            family,
            Sample {
                favorite: true,
                tags: &["famille"],
                ..login("Vidéo à la demande", "famille@exemple.fr", "https://video.exemple.fr")
            },
        ),
    ];

    for (vault_id, sample) in samples {
        // Every secret is drawn at random: nothing readable is written in this file.
        let password = if sample.with_password {
            Zeroizing::new(generate_password(PasswordOptions::default())?)
        } else {
            Zeroizing::new(String::new())
        };
        let totp_uri = if sample.with_totp {
            let secret = generate_totp_secret()?;
            Some(Zeroizing::new(build_totp_otpauth_uri(
                sample.title,
                sample.username,
                &secret,
            )))
        } else {
            None
        };
        store.put_item(
            vault_id,
            ItemDraft {
                id: None,
                kind: sample.kind,
                title: sample.title.to_string(),
                urls: if sample.url.is_empty() {
                    Vec::new()
                } else {
                    vec![sample.url.to_string()]
                },
                username: sample.username.to_string(),
                password,
                totp_uri,
                notes: Zeroizing::new(sample.notes.to_string()),
                custom_fields: sample
                    .fields
                    .iter()
                    .map(|(name, value, kind)| CustomField {
                        name: (*name).to_string(),
                        value: Zeroizing::new((*value).to_string()),
                        kind: (*kind).to_string(),
                        section: String::new(),
                    })
                    .collect(),
                tags: sample.tags.iter().map(|tag| (*tag).to_string()).collect(),
                favorite: sample.favorite,
                attachments: Vec::new(),
                passkeys: Vec::new(),
            },
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::open_demo_vault;

    #[test]
    fn the_demo_vault_is_filled_once_then_opens_only_with_its_password() {
        let dir = std::env::temp_dir().join(format!("localvault-gpui-test-{}", std::process::id()));
        let path = dir.join("vault.db");
        let first = open_demo_vault(&path, "correct horse").unwrap();
        assert_eq!(first.member_vaults().unwrap().len(), 3);
        assert_eq!(first.list_all_items().unwrap().len(), 8);
        drop(first);
        let again = open_demo_vault(&path, "correct horse").unwrap();
        assert_eq!(again.list_all_items().unwrap().len(), 8, "the samples are added once");
        drop(again);
        assert_eq!(
            open_demo_vault(&path, "wrong").err().as_deref(),
            Some("Mot de passe incorrect.")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
