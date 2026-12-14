//! What a list shows under the title of an entry, the same in every app: the user name of a
//! login, the masked number and the network of a payment card, the name of an identity.

use crate::model::{Item, ItemKind};

/// The payment network a card number belongs to, read from its first digits (the issuer
/// identification number of ISO/IEC 7812).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardNetwork {
    Visa,
    Mastercard,
    Amex,
    Discover,
    Diners,
    Jcb,
    UnionPay,
    Maestro,
}

impl CardNetwork {
    /// The stable name the apps key their logo on.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Visa => "visa",
            Self::Mastercard => "mastercard",
            Self::Amex => "amex",
            Self::Discover => "discover",
            Self::Diners => "diners",
            Self::Jcb => "jcb",
            Self::UnionPay => "unionpay",
            Self::Maestro => "maestro",
        }
    }

    /// The name as the network writes it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Visa => "Visa",
            Self::Mastercard => "Mastercard",
            Self::Amex => "American Express",
            Self::Discover => "Discover",
            Self::Diners => "Diners Club",
            Self::Jcb => "JCB",
            Self::UnionPay => "UnionPay",
            Self::Maestro => "Maestro",
        }
    }
}

fn digits_of(number: &str) -> String {
    number.chars().filter(char::is_ascii_digit).collect()
}

/// The network of a card number, or none when its first digits belong to no network known here
/// or the number is too short to tell. Spaces and dashes are ignored.
pub fn card_network(number: &str) -> Option<CardNetwork> {
    let digits = digits_of(number);
    // The first `count` digits as a number, when the card has that many.
    let prefix = |count: usize| digits.get(..count).and_then(|head| head.parse::<u32>().ok());
    if digits.starts_with('4') {
        return Some(CardNetwork::Visa);
    }
    let (two, three, four) = (prefix(2)?, prefix(3), prefix(4));
    if matches!(two, 34 | 37) {
        return Some(CardNetwork::Amex);
    }
    if (51..=55).contains(&two) || four.is_some_and(|four| (2221..=2720).contains(&four)) {
        return Some(CardNetwork::Mastercard);
    }
    if four.is_some_and(|four| (3528..=3589).contains(&four)) {
        return Some(CardNetwork::Jcb);
    }
    if matches!(two, 30 | 36 | 38 | 39) {
        return Some(CardNetwork::Diners);
    }
    if four == Some(6011) || two == 65 || three.is_some_and(|three| (644..=649).contains(&three)) {
        return Some(CardNetwork::Discover);
    }
    if two == 62 {
        return Some(CardNetwork::UnionPay);
    }
    if four.is_some_and(|four| matches!(four, 5018 | 5020 | 5038 | 5893 | 6304 | 6759 | 6761 | 6762 | 6763)) {
        return Some(CardNetwork::Maestro);
    }
    None
}

/// A card number as a list may show it: the first four digits, stars, the last four
/// (`5354 **** 8085`). None when it has fewer than twelve digits: too little would stay hidden.
pub fn masked_card_number(number: &str) -> Option<String> {
    let digits = digits_of(number);
    (digits.len() >= 12).then(|| format!("{} **** {}", &digits[..4], &digits[digits.len() - 4..]))
}

/// The value of the first filled field whose name is one of `names`, or else contains one of
/// them, leaving out the fields whose name contains one of `excluded`. Names compare in lower case.
pub fn field_value<'a>(item: &'a Item, names: &[&str], excluded: &[&str]) -> Option<&'a str> {
    let named = |exact: bool| {
        item.custom_fields.iter().find(|field| {
            let name = field.name.trim().to_lowercase();
            !excluded.iter().any(|word| name.contains(word))
                && !field.value.trim().is_empty()
                && if exact { names.contains(&name.as_str()) } else { names.iter().any(|word| name.contains(word)) }
        })
    };
    named(true).or_else(|| named(false)).map(|field| field.value.as_str().trim())
}

/// The number of a payment card entry, as it was typed.
pub fn card_number(item: &Item) -> Option<&str> {
    field_value(
        item,
        &["numéro", "numero", "number", "ccnum", "card number"],
        // Other numbers a card entry may carry are not the number of the card.
        &[
            "vérification", "verification", "cvv", "cvc", "téléphone", "phone", "pin", "compte", "account", "client",
            "customer", "iban", "issue", "contrat",
        ],
    )
}

/// The line under the title of an entry in a list, and the network of a card.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ListLine {
    /// Empty when the entry has nothing to tell it apart by: the app then names its kind.
    pub subtitle: String,
    pub card_network: Option<CardNetwork>,
}

/// The longest beginning of a note a list shows, in characters.
const NOTE_EXCERPT_CHARS: usize = 80;

/// The first line of a note that says something, without the marks Markdown opens a line with,
/// cut to what a list has room for.
fn note_excerpt(notes: &str) -> String {
    notes
        .lines()
        .map(|line| line.trim_start_matches(['#', '>', '-', '*', ' ', '\t']).trim())
        .find(|line| !line.is_empty())
        .map(|line| line.chars().take(NOTE_EXCERPT_CHARS).collect())
        .unwrap_or_default()
}

/// What a list shows for an entry. A card shows its masked number, never the whole of it; an
/// identity shows the name it carries; a secure note shows how it begins; every other kind shows
/// its user name, or else its first address.
pub fn list_line(item: &Item) -> ListLine {
    let fallback = || {
        let username = item.username.trim();
        if username.is_empty() { item.urls.first().map(|url| url.trim().to_string()).unwrap_or_default() } else { username.to_string() }
    };
    match item.kind {
        ItemKind::Card => {
            let number = card_number(item).unwrap_or_default();
            ListLine { subtitle: masked_card_number(number).unwrap_or_default(), card_network: card_network(number) }
        }
        ItemKind::Identity => {
            let first = field_value(item, &["prénom", "prenom", "first name"], &["deuxième", "second", "middle"]).unwrap_or_default();
            // "prénom" contains "nom": a first name is never read as the family name.
            let last = field_value(
                item,
                &["nom", "nom de famille", "last name", "family name"],
                &["prénom", "prenom", "first", "utilisateur", "user", "organisation", "titulaire", "pseudo"],
            )
            .unwrap_or_default();
            let name = format!("{first} {last}");
            let name = name.trim();
            ListLine { subtitle: if name.is_empty() { fallback() } else { name.to_string() }, card_network: None }
        }
        ItemKind::SecureNote => ListLine { subtitle: note_excerpt(&item.notes), card_network: None },
        _ => ListLine { subtitle: fallback(), card_network: None },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hlc::Hlc;
    use crate::model::CustomField;
    use zeroize::Zeroizing;

    fn item(kind: ItemKind, fields: &[(&str, &str)]) -> Item {
        let custom_fields = fields
            .iter()
            .map(|(name, value)| CustomField {
                name: (*name).into(),
                value: Zeroizing::new((*value).into()),
                kind: "text".into(),
                section: String::new(),
            })
            .collect();
        Item {
            id: uuid::Uuid::new_v4(),
            vault_id: uuid::Uuid::new_v4(),
            kind,
            title: "Essai".into(),
            urls: Vec::new(),
            username: String::new(),
            password: Zeroizing::new(String::new()),
            totp_uri: None,
            notes: Zeroizing::new(String::new()),
            custom_fields,
            tags: Vec::new(),
            favorite: false,
            archived: false,
            attachments: Vec::new(),
            passkeys: Vec::new(),
            deleted: false,
            deleted_at: None,
            purged: false,
            updated: Hlc { ts: 0, counter: 0, actor: [0; 32] },
            key_version: 1,
            link_id: None,
        }
    }

    #[test]
    fn the_first_digits_name_the_network() {
        for (number, network) in [
            ("4111 1111 1111 1111", Some(CardNetwork::Visa)),
            ("5555 5555 5555 4444", Some(CardNetwork::Mastercard)),
            ("2221 0000 0000 0009", Some(CardNetwork::Mastercard)),
            ("2720-9900-0000-0007", Some(CardNetwork::Mastercard)),
            ("2721 0000 0000 0000", None),
            ("3782 822463 10005", Some(CardNetwork::Amex)),
            ("6011 1111 1111 1117", Some(CardNetwork::Discover)),
            ("6500 0000 0000 0002", Some(CardNetwork::Discover)),
            ("3056 9309 0259 04", Some(CardNetwork::Diners)),
            ("3530 1113 3330 0000", Some(CardNetwork::Jcb)),
            ("6200 0000 0000 0005", Some(CardNetwork::UnionPay)),
            ("6759 6498 2643 8453", Some(CardNetwork::Maestro)),
            ("9999 0000 0000 0000", None),
            ("4", Some(CardNetwork::Visa)),
            ("", None),
            ("5", None),
        ] {
            assert_eq!(card_network(number), network, "{number}");
        }
    }

    #[test]
    fn a_card_shows_its_ends_and_never_its_middle() {
        assert_eq!(masked_card_number("5555 5555 5555 4444").as_deref(), Some("5555 **** 4444"));
        assert_eq!(masked_card_number("3782 822463 10005").as_deref(), Some("3782 **** 0005"));
        assert_eq!(masked_card_number("1234 5678"), None);

        let card = item(
            ItemKind::Card,
            &[("Type", ""), ("Numéro", "4111 1111 1111 1111"), ("N° de vérification", "123"), ("Téléphone (local)", "0102030405")],
        );
        let line = list_line(&card);
        assert_eq!(line.subtitle, "4111 **** 1111");
        assert_eq!(line.card_network, Some(CardNetwork::Visa));

        // Another number of the entry is never shown as the card's.
        let other_number = item(ItemKind::Card, &[("Numéro", ""), ("Numéro de compte", "30004 00123 00012345678")]);
        assert_eq!(list_line(&other_number), ListLine::default());

        // A card with no number yet says nothing rather than something false.
        assert_eq!(list_line(&item(ItemKind::Card, &[("N° de vérification", "123456789012")])), ListLine::default());
    }

    #[test]
    fn a_note_shows_how_it_begins_and_no_other_kind_shows_its_notes() {
        let mut note = item(ItemKind::SecureNote, &[]);
        assert_eq!(list_line(&note).subtitle, "");
        note.notes = Zeroizing::new("\n\n# Code du portail\nLe reste ne se lit pas ici.".into());
        assert_eq!(list_line(&note).subtitle, "Code du portail");
        note.notes = Zeroizing::new("é".repeat(200));
        assert_eq!(list_line(&note).subtitle.chars().count(), 80);

        let mut login = item(ItemKind::Login, &[]);
        login.notes = Zeroizing::new("Question secrète : le nom du chat".into());
        assert_eq!(list_line(&login).subtitle, "");
    }

    #[test]
    fn an_identity_shows_its_name_and_a_login_its_user_name() {
        let identity = item(
            ItemKind::Identity,
            &[("Identifiant / Pseudo", "cam"), ("Prénom", "Camille"), ("Nom", "Martin"), ("Organisation", "Boulangerie")],
        );
        assert_eq!(list_line(&identity).subtitle, "Camille Martin");

        // A first name alone stays alone, and the family name is found under its longer label.
        let first_only = item(ItemKind::Identity, &[("Prénom", "Camille"), ("Nom", "")]);
        assert_eq!(list_line(&first_only).subtitle, "Camille");
        let long_label = item(ItemKind::Identity, &[("Prénom", "Camille"), ("Deuxième prénom", "Lou"), ("Nom de famille", "Martin")]);
        assert_eq!(list_line(&long_label).subtitle, "Camille Martin");

        let mut login = item(ItemKind::Login, &[]);
        login.urls = vec!["https://exemple.fr".into()];
        assert_eq!(list_line(&login).subtitle, "https://exemple.fr");
        login.username = "camille@exemple.fr".into();
        assert_eq!(list_line(&login).subtitle, "camille@exemple.fr");
    }
}
