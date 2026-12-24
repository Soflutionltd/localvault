//! Desktop templates use compatible base kinds plus a versioned encrypted custom field.
use crate::ui::{icon, kind_art};
use gpui_kit::{img, px, Img, Styled};
use vault_core::{CardNetwork, CustomField, Item, ItemKind};
use zeroize::Zeroizing;

pub(crate) const MARKER: &str = "localvault_category_v1";

// Presentation only. Keep the original indices for reveal, edit and save.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum FieldSlot { Email, Website, Other }

/// Imported card types may use short codes. Never infer a different network
/// from the number or reinterpret arbitrary custom fields.
pub(crate) fn display_field_value<'a>(item: ItemKind, name: &str, kind: &str, value: &'a str) -> &'a str {
    if item != ItemKind::Card || !matches!(kind, "" | "text" | "creditCardType") {
        return value;
    }
    if kind != "creditCardType" && !matches!(name.trim().to_ascii_lowercase().as_str(),
        "type" | "card type" | "type de carte" | "type de la carte" | "cc-type" | "cardtype") {
        return value;
    }
    let network = match value.trim().to_ascii_lowercase().as_str() {
        "mc" | "mastercard" | "master card" | "master-card" => return "MasterCard",
        "visa" => CardNetwork::Visa,
        "amex" | "am ex" | "americanexpress" | "american express" => CardNetwork::Amex,
        "discover" | "disc" => CardNetwork::Discover,
        "diners" | "dinersclub" | "diners club" | "dc" => CardNetwork::Diners,
        "jcb" => CardNetwork::Jcb,
        "unionpay" | "union pay" | "cup" => CardNetwork::UnionPay,
        "maestro" => CardNetwork::Maestro,
        "visaelectron" | "visa electron" => return "Visa Electron",
        "cb" => return "Cartes Bancaires",
        _ => return value,
    };
    network.label()
}

pub(crate) fn field_slot(kind: &str, name: &str, grouped: bool) -> FieldSlot {
    if grouped { return FieldSlot::Other; }
    match kind {
        "email" => FieldSlot::Email,
        "url" => FieldSlot::Website,
        "text" | "" if matches!(name.trim().to_ascii_lowercase().as_str(), "email" | "e-mail") => FieldSlot::Email,
        _ => FieldSlot::Other,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Template {
    Native(ItemKind),
    Password,
    Document,
    Media,
    Passport,
    Crypto,
    Driver,
    Email,
    Medical,
    Membership,
    Outdoor,
    Rewards,
    Social,
}

use Template::*;
pub const ALL: [Template; 23] = [
    Native(ItemKind::Login), Native(ItemKind::SecureNote), Native(ItemKind::Card), Native(ItemKind::Identity),
    Password, Document, Media, Native(ItemKind::Api), Passport, Native(ItemKind::Bank), Native(ItemKind::Ssh),
    Native(ItemKind::Database), Email, Medical, Native(ItemKind::License), Membership, Social,
    Driver, Outdoor, Crypto, Rewards, Native(ItemKind::Wifi), Native(ItemKind::Server),
];

impl From<ItemKind> for Template {
    fn from(value: ItemKind) -> Self { Native(value) }
}

fn illustration(svg: &'static str, size: f32) -> Img {
    img(crate::share_ui::svg_picture(svg)).size(px(size)).flex_none()
}

pub fn all_art(size: f32) -> Img {
    illustration(include_str!("../assets/categories/all.svg"), size)
}

impl Template {
    pub fn base(self) -> ItemKind {
        match self {
            Native(kind) => kind,
            Password | Email => ItemKind::Login,
            Passport | Driver | Membership | Social | Rewards | Medical => ItemKind::Identity,
            Outdoor => ItemKind::License,
            Document | Media | Crypto => ItemKind::SecureNote,
        }
    }

    pub fn of(item: &Item) -> Self {
        item.custom_fields.iter().filter(|f| f.kind == MARKER).find_map(|field| {
            ALL.into_iter().find(|t| t.base() == item.kind && t.key() == field.value.as_str())
        }).unwrap_or(Native(item.kind))
    }

    pub fn marker(self) -> Option<CustomField> {
        if matches!(self, Native(_)) { return None }
        Some(CustomField {
            name: "Catégorie".into(), section: String::new(),
            kind: MARKER.into(), value: Zeroizing::new(self.key().into()),
        })
    }

    pub fn key(self) -> &'static str { self.info().0 }
    pub fn label(self) -> &'static str { self.info().1 }
    pub fn plural(self) -> &'static str { self.info().2 }
    pub fn shortcut_label(self) -> &'static str {
        crate::language::tr(if self == Native(ItemKind::Card) { "Payment cards" } else { self.plural() })
    }

    pub fn primary(self) -> bool { ALL[..7].contains(&self) }

    fn info(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Native(kind) => {
                let meta = crate::main_screen::category(kind);
                (kind.as_str(), meta.label, meta.plural)
            }
            Password => ("password", "Mot de passe", "Mots de passe"),
            Media => ("media", "Photos et vidéos", "Photos et vidéos"),
            Document => ("document", "Document", "Documents"),
            Passport => ("passport", "Passeport", "Passeports"),
            Crypto => ("crypto", "Portefeuille crypto", "Portefeuilles crypto"),
            Driver => ("driver", "Permis de conduire", "Permis de conduire"),
            Email => ("email", "Compte e-mail", "Comptes e-mail"),
            Medical => ("medical", "Dossier médical", "Dossiers médicaux"),
            Membership => ("membership", "Adhésion", "Adhésions"),
            Outdoor => ("outdoor", "Permis de loisirs", "Permis de loisirs"),
            Rewards => ("reward", "Programme de fidélité", "Programmes de fidélité"),
            Social => ("social", "Numéro de sécurité sociale", "Numéros de sécurité sociale"),
        }
    }

    pub fn art(self, size: f32) -> Img {
        let (color, path) = match self {
            Native(ItemKind::Login) => return illustration(include_str!("../assets/categories/login.svg"), size),
            Native(ItemKind::SecureNote) => return illustration(include_str!("../assets/categories/note.svg"), size),
            Native(ItemKind::Card) => return illustration(include_str!("../assets/categories/card.svg"), size),
            Native(ItemKind::Identity) => return illustration(include_str!("../assets/categories/identity.svg"), size),
            Native(ItemKind::Api) => return illustration(include_str!("../assets/categories/api.svg"), size),
            Native(kind) => return kind_art(kind, size),
            Password => return illustration(include_str!("../assets/categories/password.svg"), size),
            Media => return illustration(include_str!("../assets/categories/media.svg"), size),
            Document => return illustration(include_str!("../assets/categories/document.svg"), size),
            Passport => return illustration(include_str!("../assets/categories/passport.svg"), size),
            Crypto => (0xea9711, "M3 5h16v14H3zM2 5l14-3v3m5 5h-7v5h7zm-4 2.5h.1"),
            Email => (0x2d98e5, "M2 5h20v14H2zM2 5l10 8L22 5"),
            Medical => (0xef5260, "M3 6h18v15H3zM9 6V3h6v3m-3 4v7m-3.5-3.5h7"),
            Driver => (0x45b4b1, "M3 13l3-7h12l3 7v6H3zm0 0h18m-14 3h1m8 0h1M5 19v2m14-2v2"),
            Outdoor => (0x399768, "M2 20 9 6l4 8 3-5 6 11ZM7 10l2 2 2-2"),
            Social => (0x8c79e9, "M4 3h16v18H4zM8 8h8m-8 4h8m-8 4h4"),
            Membership => (0x3da588, "M2 5h20v14H2zM6 10a2 2 0 1 0 4 0 2 2 0 1 0-4 0m-1 6q3-5 6 0m3-6h5m-5 4h4"),
            Rewards => (0xd79523, "m12 2 3 6.5 7 1-5 5 1 7-6-3-6 3 1-7-5-5 7-1z"),
        };
        icon(path, size, color)
    }

    pub fn fields(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Passport => &[("Pays d’émission", "text"), ("Numéro", "text"), ("Nom complet", "text"), ("Sexe", "text"),
                ("Nationalité", "text"), ("Date de naissance", "date"), ("Lieu de naissance", "text"),
                ("Date de délivrance", "date"), ("Date d’expiration", "date"), ("Autorité", "text")],
            Crypto => &[("Adresse du portefeuille", "text"), ("Réseau", "text"), ("Phrase de récupération", "password"), ("Clé privée", "password")],
            Driver => &[("Nom complet", "text"), ("Numéro", "text"), ("Catégories", "text"), ("Pays", "text"), ("Date d’expiration", "date")],
            Email => &[("Serveur entrant", "text"), ("Port entrant", "text"), ("Serveur sortant", "text"), ("Port sortant", "text"), ("Authentification", "text")],
            Medical => &[("Date", "date"), ("Patient", "text"), ("Professionnel de santé", "text"), ("Lieu", "text"), ("Motif", "text")],
            Membership => &[("Organisation", "text"), ("Nom", "text"), ("Numéro d’adhérent", "text"), ("Téléphone", "text"), ("Code PIN", "password")],
            Outdoor => &[("Activité", "text"), ("Titulaire", "text"), ("Numéro", "text"), ("Zone", "text"), ("Date d’expiration", "date")],
            Rewards => &[("Programme", "text"), ("Numéro de carte", "text"), ("Titulaire", "text"), ("Code PIN", "password")],
            Social => &[("Nom complet", "text"), ("Numéro de sécurité sociale", "password"), ("Pays", "text")],
            Native(_) | Password | Document | Media => &[],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn card_type_codes_are_expanded_only_for_payment_cards() {
        for (code, full) in [
            ("mc", "MasterCard"), (" MC ", "MasterCard"), ("mastercard", "MasterCard"),
            ("visa", "Visa"), ("amex", "American Express"), ("diners", "Diners Club"),
            ("discover", "Discover"), ("jcb", "JCB"), ("unionpay", "UnionPay"),
            ("maestro", "Maestro"), ("visaelectron", "Visa Electron"), ("cb", "Cartes Bancaires"),
            ("My own network", "My own network"), ("", ""),
        ] {
            assert_eq!(display_field_value(ItemKind::Card, "Type", "text", code), full);
        }
        assert_eq!(display_field_value(ItemKind::Card, "Card type", "", "MC"), "MasterCard");
        assert_eq!(display_field_value(ItemKind::Card, "Type de carte", "text", "AmEx"), "American Express");
        assert_eq!(display_field_value(ItemKind::Api, "Type", "text", "mc"), "mc");
        assert_eq!(display_field_value(ItemKind::Card, "Bank", "text", "mc"), "mc");
        assert_eq!(display_field_value(ItemKind::Card, "Type", "password", "mc"), "mc");
    }

    #[test]
    fn login_slots_keep_groups_and_secrets_in_place() {
        assert_eq!(field_slot("email", "Work", false), FieldSlot::Email);
        assert_eq!(field_slot("text", " E-mail ", false), FieldSlot::Email);
        assert_eq!(field_slot("url", "Portal", false), FieldSlot::Website);
        assert_eq!(field_slot("email", "Contact", true), FieldSlot::Other);
        assert_eq!(field_slot("security", "Email", false), FieldSlot::Other);
    }

    #[test]
    fn the_filter_starts_with_seven_primary_categories_then_api_and_passports() {
        let labels: Vec<_> = ALL.iter().take(9).map(|kind| kind.plural()).collect();
        assert_eq!(labels, ["Identifiants", "Notes sécurisées", "Cartes de crédit", "Identités",
            "Mots de passe", "Documents", "Photos et vidéos", "Identifiants de l'API", "Passeports"]);
        assert_eq!(ALL[5], Document);
        assert!(ALL[..7].iter().all(|kind| kind.primary()));
        assert!(!ALL[7].primary());
    }

    #[test]
    fn every_template_is_unique_and_keeps_its_category_after_serialization() {
        let mut keys = std::collections::HashSet::new();
        assert_eq!(ALL.len(), 23);
        for kind in ALL {
            assert!(keys.insert(kind.key()));
            assert!(!kind.label().is_empty() && !kind.plural().is_empty());
            if let Some(marker) = kind.marker() {
                let decoded: CustomField = serde_json::from_slice(&serde_json::to_vec(&marker).unwrap()).unwrap();
                assert_eq!(decoded.kind, MARKER);
                assert_eq!(decoded.value.as_str(), kind.key());
            }
        }
        assert_eq!(ALL.iter().filter(|t| t.primary()).count(), 7);
    }
}
