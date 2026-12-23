//! The two windows that add or change an entry, copied from the web build's `drawItemModal()`:
//! the choice of a kind, then the form. Neither touches the vault: the form hands what was
//! typed to the main screen, which saves it.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui_kit::component::input::{Escape, Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use uuid::Uuid;
use vault_core::{CustomField, Item, ItemDraft, ItemKind, PasswordOptions, generate_password};
use zeroize::Zeroizing;

use crate::language::tr;
use crate::main_screen::{BadgeSize, Revision, item_badge, passkeys};
use crate::templates::{ALL, MARKER, Template, FieldSlot, field_slot};
use crate::ui::{
    accent_color, accent_hover_color, detail_color, surface_color, subtle_color, BORDER_ALPHA, BORDER_STRONG_ALPHA,
    ButtonTone, danger_color, FONT_MONO, HOVER_ALPHA, ink_color, secondary_color, tertiary_color, neutral_tint, icon,
    icon_button, modal_shadow, paths, popover_shadow, rgba_hex, shadow, small_button, tracked,
};

mod logos;
mod organize;

const SWITCH_ON: u32 = 0x34c759;
const STRICT_KIND: &str = "strict_host_match";
const CODES_KIND: &str = "recovery_codes";

/// `.modal-backdrop`: a veil over the main screen that takes every click.
fn backdrop(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .occlude()
        .bg(crate::ui::rgba_hex(0, 0.36))
        .flex()
        .items_center()
        .justify_center()
}

/// A text field without frame nor padding: the web build's bare `<input>` inside a row.
pub(crate) fn bare_input(state: &Entity<InputState>, size: f32, height: f32) -> Input {
    let input = Input::new(state)
        .appearance(false)
        .px_0()
        .py_0()
        .text_size(px(size))
        .text_color(rgb(ink_color()));
    Styled::h(input, px(height))
}

/// A text area without frame. The component keeps 10 px at its sides and 8 px above its text,
/// which the web build's bare `<textarea>` does not have: they are taken back here.
fn bare_area(state: &Entity<TextareaState>, size: f32) -> Div {
    div()
        .mx(px(-10.))
        .mt(px(-6.))
        .child(Textarea::new(state).appearance(false).text_size(px(size)).text_color(rgb(ink_color())))
}

fn line(value: &str, placeholder: &str, masked: bool, window: &mut Window, cx: &mut App) -> Entity<InputState> {
    cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(placeholder.to_string())
            .masked(masked)
            .default_value(value.to_string())
    })
}

/// The fields whose stored text cannot be shown as it is: a field on one line drops the line
/// breaks of a private key, for example. Left untouched, such a field keeps its stored text.
#[derive(Default)]
struct Kept(HashMap<EntityId, (SharedString, Zeroizing<String>)>);

impl Kept {
    fn line(&mut self, value: &str, placeholder: &str, masked: bool, window: &mut Window, cx: &mut App) -> Entity<InputState> {
        let state = line(value, placeholder, masked, window, cx);
        let shown = state.read(cx).value();
        if shown.as_ref() != value {
            self.0.insert(state.entity_id(), (shown, Zeroizing::new(value.to_string())));
        }
        state
    }

    fn text(&self, state: &Entity<InputState>, cx: &App) -> String {
        let now = state.read(cx).value();
        match self.0.get(&state.entity_id()) {
            Some((shown, stored)) if *shown == now => stored.to_string(),
            _ => now.to_string(),
        }
    }
}

fn kind_badge(kind: Template) -> Img {
    kind.art(34.)
}

// ---- Choice of a kind ----------------------------------------------------------------------

pub enum PickerEvent {
    Choose(Template),
    /// "Importer depuis un navigateur ou gestionnaire".
    Import,
    Close,
}

/// "Que souhaitez-vous ajouter ?": the kinds of entry, six at first.
pub struct ItemPicker {
    search: Entity<InputState>,
    more: bool,
    _subscription: Subscription,
}

impl EventEmitter<PickerEvent> for ItemPicker {}

impl ItemPicker {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = line("", "Rechercher une catégorie…", false, window, cx);
        let subscription = cx.subscribe(&search, |this, _, event: &InputEvent, cx| match event {
            InputEvent::PressEnter { .. } => {
                if let Some(kind) = this.shown(cx).first() {
                    cx.emit(PickerEvent::Choose(*kind));
                }
            }
            _ => cx.notify(),
        });
        search.update(cx, |state, cx| state.focus(window, cx));
        Self { search, more: false, _subscription: subscription }
    }

    fn query(&self, cx: &App) -> String {
        self.search.read(cx).value().trim().to_lowercase()
    }

    fn shown(&self, cx: &App) -> Vec<Template> {
        let query = self.query(cx);
        ALL
            .into_iter()
            .filter(|kind| {
                if query.is_empty() {
                    return self.more || kind.primary();
                }
                kind.label().to_lowercase().contains(&query)
                    || kind.plural().to_lowercase().contains(&query)
                    || kind.key().contains(&query)
                    || (*kind == Template::Native(ItemKind::Login) && "connexion".contains(&query))
            })
            .collect()
    }
}

impl Render for ItemPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let searching = !self.query(cx).is_empty();
        let kinds = self.shown(cx);
        let mut grid = div().p(px(1.)).pt(px(2.)).pb(px(2.)).flex().flex_col().gap(px(10.9));
        for (row_index, chunk) in kinds.chunks(3).enumerate() {
            let mut row = div().flex().gap(px(10.9));
            for (column, kind) in chunk.iter().copied().enumerate() {
                row = row.child(
                    div()
                        .id(("kind", row_index * 3 + column))
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap(px(12.))
                        .p(px(14.))
                        .rounded(px(12.))
                        .border_1()
                        .border_color(neutral_tint(BORDER_STRONG_ALPHA))
                        .bg(rgb(surface_color()))
                        .shadow(shadow(1., 3., 0.05))
                        .hover(|style| style.border_color(rgb(accent_color())).bg(rgb(crate::ui::hover_color())))
                        .child(kind_badge(kind))
                        .child(
                            div()
                                .text_size(px(13.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(ink_color()))
                                .child(kind.label()),
                        )
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(PickerEvent::Choose(kind)))),
                );
            }
            for _ in chunk.len()..3 {
                // An empty place as wide as a card, so the last row keeps the columns.
                row = row.child(div().flex_1().min_w_0().p(px(14.)).border_1().border_color(neutral_tint(0.)));
            }
            grid = grid.child(row);
        }
        if kinds.is_empty() {
            grid = grid.child(
                div()
                    .py(px(24.))
                    .text_center()
                    .text_size(px(13.))
                    .text_color(rgb(secondary_color()))
                    .child("Aucune catégorie trouvée."),
            );
        }
        let mut hidden = div().flex().gap(px(6.)).opacity(0.72);
        for kind in ALL.into_iter().filter(|kind| !kind.primary()) {
            hidden = hidden.child(kind.art(17.));
        }
        backdrop("picker-backdrop")
            .on_action(cx.listener(|_, _: &Escape, _, cx| cx.emit(PickerEvent::Close)))
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.emit(PickerEvent::Close);
                }
            }))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(PickerEvent::Close)))
            .child(
                div()
                    .occlude()
                    .w(px(620.))
                    .max_h(relative(0.86))
                    .flex()
                    .flex_col()
                    .gap(px(18.))
                    .pt(px(20.))
                    .px(px(26.))
                    .pb(px(24.))
                    .rounded(px(16.))
                    .bg(rgb(surface_color()))
                    .shadow(modal_shadow())
                    .child(
                        div().flex_none().flex().justify_end().mb(px(-10.)).child(
                            icon_button("picker-close", paths::CLOSE, 16., secondary_color())
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(PickerEvent::Close))),
                        ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_center()
                            .text_size(px(20.))
                            .line_height(px(29.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(ink_color()))
                            .child("Que souhaitez-vous ajouter ?"),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(420.))
                            .h(px(38.))
                            .mx_auto()
                            .relative()
                            .flex()
                            .items_center()
                            .pl(px(32.))
                            .pr(px(10.))
                            .rounded(px(11.))
                            .border_1()
                            .border_color(neutral_tint(BORDER_STRONG_ALPHA))
                            .bg(rgb(surface_color()))
                            .child(
                                div()
                                    .absolute()
                                    .left(px(10.))
                                    .top(px(11.))
                                    .child(icon(paths::SEARCH, 14., tertiary_color())),
                            )
                            .child(bare_input(&self.search, 14., 24.)),
                    )
                    .child(
                        div()
                            .id("picker-kinds")
                            .min_h_0()
                            .overflow_y_scroll()
                            .child(grid),
                    )
                    .when(!searching && !self.more, |modal| {
                        modal.child(
                            div()
                                .id("more-kinds")
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_between()
                                .py(px(13.))
                                .px(px(16.))
                                .rounded(px(12.))
                                .border_1()
                                .border_color(neutral_tint(BORDER_STRONG_ALPHA))
                                .bg(rgb(surface_color()))
                                .text_size(px(13.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(ink_color()))
                                .hover(|style| style.border_color(rgb(accent_color())).bg(rgb(crate::ui::hover_color())))
                                .child("Plus de catégories")
                                .child(hidden)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.more = true;
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        div()
                            .flex_none()
                            .pt(px(15.))
                            .border_t_1()
                            .border_color(neutral_tint(BORDER_ALPHA))
                            .flex()
                            .justify_center()
                            .child(
                                div()
                                    .id("picker-import")
                                    .flex()
                                    .items_center()
                                    .gap(px(7.))
                                    .py(px(6.))
                                    .px(px(12.))
                                    .rounded(px(8.))
                                    .hover(|style| style.bg(rgba_hex(accent_color(), 0.08)))
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.stop_propagation();
                                        cx.emit(PickerEvent::Import);
                                    }))
                                    .text_size(px(13.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(accent_color()))
                                    .child(icon(paths::IMPORT, 15., accent_color()))
                                    .child("Importer depuis un navigateur ou gestionnaire"),
                            ),
                    ),
            )
    }
}

// ---- Form ----------------------------------------------------------------------------------

/// A vault the entry can be saved in.
pub struct EditorVault {
    pub id: Uuid,
    pub name: SharedString,
    pub icon: Option<Arc<Image>>,
    pub personal: bool,
    pub shared: bool,
    pub vault_name: SharedString,
}

pub enum EditorEvent {
    /// The form is ready: read it with [`ItemEditor::request`].
    Save,
    /// Back to the choice of a kind.
    Back,
    Close,
}

/// What the form asks the vault to store.
pub struct SaveRequest {
    pub vault_id: Uuid,
    pub draft: ItemDraft,
    pub(crate) removals: Vec<(String, String)>,
    pub is_edit: bool,
    pub(crate) origin: Option<(Uuid, Revision)>,
    pub(crate) destination: Option<(SharedString, bool)>,
}

enum FieldValue {
    Line(Entity<InputState>),
    /// Recovery codes, one per line; the ones already used stay marked.
    Codes {
        area: Entity<TextareaState>,
        used: HashSet<String>,
        /// What the area showed when the form opened, and what was stored then: left as it
        /// was, the field keeps its stored value to the letter.
        opened_with: SharedString,
        stored: Zeroizing<String>,
    },
}

// Template labels must not own a caret or participate in keyboard traversal.
enum DraftName {
    Label(SharedString),
    Custom(Entity<InputState>),
}

impl DraftName {
    fn value(&self, cx: &App) -> SharedString {
        match self {
            Self::Label(name) => name.clone(),
            Self::Custom(input) => input.read(cx).value(),
        }
    }

    fn stored(&self, kept: &Kept, cx: &App) -> String {
        match self {
            Self::Label(name) => name.to_string(),
            Self::Custom(input) => kept.text(input, cx),
        }
    }
}

struct FieldDraft {
    key: usize,
    name: DraftName,
    value: FieldValue,
    kind: String,
    section: Option<usize>,
    shown: bool,
    existing: bool,
}

impl FieldDraft {
    fn slot(&self, cx: &App) -> FieldSlot {
        field_slot(&self.kind, &self.name.value(cx), self.section.is_some())
    }
}

/// What a field starts with.
struct FieldSeed<'a> {
    name: &'a str,
    fixed_name: bool,
    value: &'a str,
    kind: &'a str,
    placeholder: &'a str,
}

struct SectionDraft {
    key: usize,
    name: DraftName,
}

/// Which "add a field" menu is open: the one of the fields without section, or a section's.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MenuOwner {
    Root,
    Section(usize),
}

// Keep only display metadata and stable identifiers in the form.
struct PasskeyDraft {
    rp: String,
    credential: String,
    identity: String,
    date: String,
    removable: bool,
    removed: bool,
}

pub struct ItemEditor {
    passkeys: Vec<PasskeyDraft>,
    confirming_key: Option<usize>,
    logo: logos::LogoEditor,
    id: Option<Uuid>,
    template: Template,
    kind: ItemKind,
    vault_id: Uuid,
    origin: Option<(Uuid, Revision)>,
    linked: bool,
    vaults: Vec<EditorVault>,
    title: Entity<InputState>,
    username: Entity<InputState>,
    password: Entity<InputState>,
    show_username: bool,
    show_password: bool,
    password_shown: bool,
    urls: Vec<(usize, Entity<InputState>)>,
    strict: bool,
    totp: Entity<InputState>,
    show_totp: bool,
    fields: Vec<FieldDraft>,
    organized: bool,
    sections: Vec<SectionDraft>,
    created_sections: usize,
    notes: Entity<TextareaState>,
    tags: Vec<String>,
    tag_input: Option<(Entity<InputState>, Subscription)>,
    favorite: bool,
    menu: Option<MenuOwner>,
    vault_menu: bool,
    error: Option<SharedString>,
    unfillable_confirmed: bool,
    next_key: usize,
    kept: Kept,
    focus: FocusHandle,
    _subscription: Subscription,
}

impl EventEmitter<EditorEvent> for ItemEditor {}

/// `FIELD_TYPES`: kind, label in the menu, name given to the field, placeholder.
const FIELD_TYPES: [(&str, &str, &str, &str); 23] = [
    ("text", "Text", "Text field", ""),
    ("password", "API key or token", "API key or token", ""),
    ("url", "URL", "Website", "https://example.com"),
    ("email", "Email", "Email", "name@example.com"),
    ("date", "Date", "Date", ""),
    ("totp", "One-time password", "", ""),
    (CODES_KIND, "Recovery codes (2FA)", "Recovery codes (2FA)", ""),
    ("password", "Password", "Password", ""),
    ("phone", "Phone number", "Phone number", ""),
    ("security", "Security questions", "Security questions", ""),
    ("text", "First name", "First name", ""),
    ("text", "Last name", "Last name", ""),
    ("date", "Date of birth", "Date of birth", ""),
    ("text", "Street address", "Street address", ""),
    ("text", "Company name", "Company name", ""),
    ("text", "SIRET", "SIRET", ""),
    ("text", "SIREN", "SIREN", ""),
    ("text", "D-U-N-S", "D-U-N-S", ""),
    ("text", "VAT number", "VAT number", ""),
    ("text", "Apple Team ID", "Apple Team ID", ""),
    ("text", "Username", "Username", ""),
    ("text", "Customer number", "Customer number", ""),
    ("section", "Section", "", ""),
];

/// `defaultFieldsForKind()`: name, value, kind, section, placeholder.
const CARD_ADDRESS: [(&str, &[&str]); 6] = [
    ("Street address", &["address", "address line 1", "adresse de facturation", "billing address", "street", "rue"]),
    ("Address line 2", &["address2", "adresse 2", "complément"]),
    ("Postal code", &["zip", "postcode", "cp"]),
    ("City", &["town", "commune"]),
    ("State or province", &["state", "province", "region", "région"]),
    ("Country", &[]),
];

fn billing_label_matches(label: &str, key: &'static str, aliases: &[&str]) -> bool {
    let lower = label.trim().to_lowercase();
    let name = lower.strip_prefix("billing ").unwrap_or(&lower);
    aliases.contains(&name) || ["en", "fr", "es", "it", "de", "pt"].iter().any(|locale| {
        let translated = crate::language::translated(key, locale).to_lowercase();
        translated == lower || translated == name
    })
}

fn is_delivery_section(section: &str) -> bool {
    let section = section.to_lowercase();
    ["shipping", "delivery", "livraison", "versand", "liefer", "envío", "envio", "spedizione", "entrega"]
        .iter().any(|word| section.contains(word))
}

fn default_fields(kind: ItemKind) -> &'static [(&'static str, &'static str, &'static str, &'static str, &'static str)] {
    match kind {
        ItemKind::Card => &[
            ("Nom du titulaire de la carte", "", "text", "", ""),
            ("Type", "", "text", "", "Visa, Mastercard, Amex…"),
            ("Numéro", "", "text", "", "0000 0000 0000 0000"),
            ("N° de vérification", "", "password", "", "CVV"),
            ("Date d'expiration", "", "text", "", "MM / AAAA"),
            ("Valide à partir de", "", "text", "", "MM / AAAA"),
            ("Banque émettrice", "", "text", "Coordonnées", ""),
            ("Téléphone (local)", "", "phone", "Coordonnées", ""),
            ("Code PIN", "", "password", "Détails complémentaires", ""),
            ("Plafond de crédit", "", "text", "Détails complémentaires", ""),
        ],
        ItemKind::Identity => &[
            ("Identifiant / Pseudo", "", "text", "", ""),
            ("Prénom", "", "text", "", ""),
            ("Nom", "", "text", "", ""),
            ("E-mail", "", "email", "Coordonnées", ""),
            ("Téléphone", "", "phone", "Coordonnées", ""),
            ("Adresse", "", "text", "Adresse", ""),
            ("Complément d’adresse", "", "text", "Adresse", ""),
            ("Code postal", "", "text", "Adresse", ""),
            ("Ville", "", "text", "Adresse", ""),
            ("Pays", "", "text", "Adresse", ""),
            ("Date de naissance", "", "date", "Identification", ""),
            ("Organisation", "", "text", "Identification", ""),
        ],
        ItemKind::Api => &[
            ("Identifiant / Client ID", "", "text", "", ""),
            ("Clé secrète", "", "password", "", ""),
            ("Jeton / Token", "", "password", "", ""),
            ("Endpoint / URL", "", "url", "", ""),
            ("Type", "", "text", "", "Clé API, OAuth, Bearer…"),
        ],
        ItemKind::Ssh => &[
            ("Clé publique", "", "text", "", "ssh-ed25519 AAAA…"),
            ("Clé privée", "", "password", "", ""),
            ("Phrase secrète", "", "password", "", ""),
            ("Empreinte", "", "text", "", "SHA256:…"),
        ],
        ItemKind::Server => &[
            ("Hôte / IP", "", "url", "", ""),
            ("Port", "22", "text", "", ""),
            ("Utilisateur", "", "text", "", ""),
            ("Mot de passe", "", "password", "", ""),
            ("Console d'administration", "", "url", "Administration", ""),
        ],
        ItemKind::Database => &[
            ("Type", "", "text", "", "PostgreSQL, MySQL, SQLite…"),
            ("Serveur", "", "text", "", ""),
            ("Port", "5432", "text", "", ""),
            ("Base de données", "", "text", "", ""),
            ("Utilisateur", "", "text", "", ""),
            ("Mot de passe", "", "password", "", ""),
        ],
        ItemKind::Wifi => &[
            ("Nom du réseau (SSID)", "", "text", "", ""),
            ("Mot de passe Wi-Fi", "", "password", "", ""),
            ("Sécurité", "WPA3", "text", "", ""),
            ("Adresse IP du routeur", "192.168.1.1", "url", "Administration", ""),
            ("Mot de passe admin", "", "password", "Administration", ""),
        ],
        ItemKind::Bank => &[
            ("Nom de la banque", "", "text", "", ""),
            ("Titulaire du compte", "", "text", "", ""),
            ("IBAN", "", "text", "", ""),
            ("BIC / SWIFT", "", "text", "", ""),
            ("Code PIN", "", "password", "Sécurité", ""),
        ],
        ItemKind::License => &[
            ("Clé de licence", "", "password", "", ""),
            ("Version", "", "text", "", ""),
            ("Titulaire", "", "text", "", ""),
            ("E-mail enregistré", "", "email", "", ""),
            ("Site éditeur", "", "url", "", ""),
        ],
        ItemKind::Login | ItemKind::SecureNote => &[],
    }
}

fn is_secret(kind: &str) -> bool {
    matches!(kind, "password" | "security" | "concealed")
}

fn truthy(value: &str) -> bool {
    matches!(value.trim().to_lowercase().as_str(), "true" | "1" | "yes" | "oui")
}

impl ItemEditor {
    pub fn new(
        template: Template,
        existing: Option<&Item>,
        vaults: Vec<EditorVault>,
        home: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let template = existing.map_or(template, Template::of);
        let kind = template.base();
        let mut kept = Kept::default();
        let title = kept.line(
            existing.map_or("", |item| item.title.as_str()),
            &format!("Titre ({})", template.label()),
            false,
            window,
            cx,
        );
        let username = kept.line(
            existing.map_or("", |item| item.username.as_str()),
            "nom@exemple.fr ou identifiant",
            false,
            window,
            cx,
        );
        let password = kept.line(existing.map_or("", |item| item.password.as_str()), "Mot de passe", true, window, cx);
        let totp = kept.line(
            existing.and_then(|item| item.totp_uri.as_ref()).map_or("", |uri| uri.as_str()),
            "Collez la clé secrète ou importez une capture QR",
            false,
            window,
            cx,
        );
        let notes = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(if kind == ItemKind::SecureNote { 8 } else { 3 })
                .placeholder("Ajoutez toute remarque sur cet élément ici.")
                .default_value(existing.map_or(String::new(), |item| item.notes.to_string()))
        });
        let subscription = cx.observe(&title, |_, _, cx| cx.notify());
        let mut editor = Self {
            logo: logos::LogoEditor::default(),
            confirming_key: None,
            passkeys: existing.into_iter().flat_map(|item| item.passkeys.iter().map(|key| PasskeyDraft {
                rp: key.rp_id.clone(),
                credential: key.credential_id.clone(),
                identity: passkeys::passkey_identity(key),
                date: passkeys::passkey_date(key.created_at_unix, &item.tags),
                removable: !item.deleted && !item.archived && !key.credential_id.is_empty() && !key.rp_id.is_empty(),
                removed: false,
            })).collect(),
            id: existing.map(|item| item.id),
            template,
            kind,
            vault_id: existing.map_or(home, |item| item.vault_id),
            linked: existing.is_some_and(|item| item.link_id.is_some()),
            origin: existing.map(|item| (item.vault_id, (item.updated.ts, item.updated.counter, item.updated.actor))),
            vaults,
            show_username: (kind == ItemKind::Login && template != Template::Password) || existing.is_some_and(|item| !item.username.is_empty()),
            show_password: kind == ItemKind::Login || existing.is_some_and(|item| !item.password.is_empty()),
            show_totp: template == Template::Native(ItemKind::Login) || existing.is_some_and(|item| item.totp_uri.is_some()),
            title,
            username,
            password,
            password_shown: false,
            urls: Vec::new(),
            strict: existing.is_some_and(|item| {
                item.custom_fields.iter().any(|field| field.kind == STRICT_KIND && truthy(&field.value))
            }),
            totp,
            fields: Vec::new(),
            organized: false,
            sections: Vec::new(),
            created_sections: 0,
            notes,
            tags: existing.map_or(Vec::new(), |item| item.tags.clone()),
            tag_input: None,
            favorite: existing.is_some_and(|item| item.favorite),
            menu: None,
            vault_menu: false,
            error: None,
            unfillable_confirmed: false,
            next_key: 0,
            kept,
            focus: cx.focus_handle(),
            _subscription: subscription,
        };
        match existing {
            Some(item) => {
                for url in &item.urls {
                    editor.push_url(url, window, cx);
                }
                window.focus(&editor.focus, cx);
                for field in item.custom_fields.iter().filter(|field| field.kind != STRICT_KIND && field.kind != MARKER) {
                    let kind = if field.kind.is_empty() { "text" } else { field.kind.as_str() };
                    // Saved fields have no template flag. Only the first matching slot is built in.
                    let fixed_name = template == Template::Native(ItemKind::Identity)
                        && (vault_desktop_engine::is_usual_password_field(field)
                            || default_fields(ItemKind::Identity).iter().any(|&(name, _, ty, group, _)| {
                                name == field.name && ty == kind && group == field.section
                            }))
                        && !editor.fields.iter().any(|row| matches!(&row.name,
                            DraftName::Label(label) if label.as_ref() == field.name));
                    let seed = FieldSeed { name: &field.name, fixed_name, value: &field.value, kind, placeholder: "" };
                    let section = editor.section_key(&field.section, window, cx);
                    editor.push_field(seed, section, window, cx);
                    if let Some(row) = editor.fields.last_mut() {
                        row.existing = true;
                        row.kind.clone_from(&field.kind);
                    }
                }
            }
            None => {
                for (name, value, kind, section, placeholder) in default_fields(kind).iter().filter(|_| matches!(template, Template::Native(_))) {
                    let section = editor.section_key(section, window, cx);
                    let fixed_name = editor.kind == ItemKind::Identity;
                    editor.push_field(FieldSeed { name, fixed_name, value, kind, placeholder }, section, window, cx);
                }
                editor.title.update(cx, |state, cx| state.focus(window, cx));
            }
        }
        if template == Template::Native(ItemKind::Card) {
            let section_name = existing.and_then(|item| item.custom_fields.iter()
                .find(|field| billing_label_matches(&field.section, "Billing address", &[])))
                .map_or_else(|| crate::language::tr("Billing address"), |field| field.section.as_str());
            for (key, aliases) in CARD_ADDRESS {
                if existing.is_some_and(|item| item.custom_fields.iter().any(|field| {
                    field.kind == "text" && !is_delivery_section(&field.section)
                        && billing_label_matches(&field.name, key, aliases)
                })) {
                    continue;
                }
                let section = editor.section_key(section_name, window, cx);
                let seed = FieldSeed { name: crate::language::tr(key), fixed_name: false, value: "", kind: "text", placeholder: "" };
                editor.push_field(seed, section, window, cx);
            }
        }
        if template == Template::Native(ItemKind::Identity)
            && !existing.is_some_and(|item| item.custom_fields.iter().any(vault_desktop_engine::is_usual_password_field))
        {
            let seed = FieldSeed { name: "Mot de passe habituel", fixed_name: true, value: "", kind: "password", placeholder: "Facultatif" };
            editor.push_field(seed, None, window, cx);
        }
        // A sparse saved record still offers every empty slot when edited again.
        for (name, kind) in template.fields() {
            if existing.is_none_or(|item| !item.custom_fields.iter().any(|field| field.name == *name)) {
                editor.push_field(FieldSeed { name, fixed_name: false, kind, value: "", placeholder: "" }, None, window, cx);
            }
        }
        if editor.urls.is_empty() {
            editor.push_url("", window, cx);
        }
        editor
    }

    fn key(&mut self) -> usize {
        self.next_key += 1;
        self.next_key
    }

    pub(crate) fn prefill_otp(&mut self, link: &crate::otpauth_link::OtpauthLink, window: &mut Window, cx: &mut Context<Self>) {
        for (field, value) in [(&self.title, &link.issuer), (&self.username, &link.account), (&self.totp, &link.uri)] {
            field.update(cx, |state, cx| state.set_value(value.clone(), window, cx));
        }
        cx.notify();
    }

    fn push_url(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.key();
        let url = self.kept.line(url, "https://exemple.fr", false, window, cx);
        self.watch_url(key, &url, window, cx);
        self.urls.push((key, url));
    }

    /// The section of that name, created when it does not exist yet.
    fn section_key(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<usize> {
        if name.is_empty() {
            return None;
        }
        if let Some(found) = self.sections.iter().find(|section| section.name.value(cx).as_ref() == name) {
            return Some(found.key);
        }
        let key = self.key();
        let name = if self.template == Template::Native(ItemKind::Identity)
            && default_fields(self.kind).iter().any(|field| field.3 == name)
        {
            DraftName::Label(name.to_owned().into())
        } else {
            DraftName::Custom(self.kept.line(name, "Nom de la section", false, window, cx))
        };
        self.sections.push(SectionDraft { key, name });
        Some(key)
    }

    fn push_field(&mut self, seed: FieldSeed, section: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let FieldSeed { name, fixed_name, value, kind, placeholder } = seed;
        let key = self.key();
        let value = if kind == CODES_KIND {
            let codes = parse_recovery_codes(value);
            let text = codes.iter().map(|entry| entry.code.as_str()).collect::<Vec<_>>().join("\n");
            let placeholder = if placeholder.is_empty() { tr("Recovery codes (2FA)") } else { placeholder }.to_string();
            let area = cx.new(|cx| TextareaState::new(window, cx).rows(4).placeholder(placeholder).default_value(text));
            FieldValue::Codes {
                used: codes.into_iter().filter(|entry| entry.used).map(|entry| entry.code).collect(),
                opened_with: area.read(cx).value(),
                stored: Zeroizing::new(value.to_string()),
                area,
            }
        } else {
            let placeholder = if placeholder.is_empty() { tr("Enter a value") } else { placeholder };
            FieldValue::Line(self.kept.line(value, placeholder, is_secret(kind), window, cx))
        };
        let name = if fixed_name {
            DraftName::Label(name.to_owned().into())
        } else {
            DraftName::Custom(self.kept.line(name, tr("Field name"), false, window, cx))
        };
        self.fields.push(FieldDraft {
            key,
            name,
            value,
            kind: kind.to_string(),
            section,
            shown: false,
            existing: false,
        });
    }

    /// A choice in the "ajouter un autre champ" menu.
    fn add_from_menu(&mut self, choice: usize, owner: MenuOwner, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let (kind, _, name, placeholder) = FIELD_TYPES[choice];
        let section = match owner {
            MenuOwner::Root => None,
            MenuOwner::Section(key) => Some(key),
        };
        match kind {
            "totp" => self.show_totp = true,
            "section" => {
                self.created_sections += 1;
                let name = if self.created_sections == 1 {
                    "Nouvelle section".to_string()
                } else {
                    format!("Section {}", self.created_sections)
                };
                let key = self.key();
                self.sections.push(SectionDraft { key, name: DraftName::Custom(line(&name, "Nom de la section", false, window, cx)) });
                let seed = FieldSeed { name: "Champ", fixed_name: false, value: "", kind: "text", placeholder: "" };
                self.push_field(seed, Some(key), window, cx);
            }
            _ => {
                self.push_field(FieldSeed { name: tr(name), fixed_name: false, value: "", kind, placeholder }, section, window, cx);
                if let Some(field) = self.fields.last()
                    && let FieldValue::Line(input) = &field.value
                {
                    input.update(cx, |state, cx| state.focus(window, cx));
                }
            }
        }
        cx.notify();
    }

    fn generate_into(state: &Entity<InputState>, window: &mut Window, cx: &mut App) -> Result<(), String> {
        let options = PasswordOptions { length: 24, digits: true, symbols: true, ..PasswordOptions::default() };
        let password = Zeroizing::new(generate_password(options).map_err(|err| err.to_string())?);
        state.update(cx, |state, cx| {
            state.set_value(password.as_str().to_string(), window, cx);
            state.set_masked(false, window, cx);
        });
        Ok(())
    }

    fn start_tag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = line("", "Nouveau tag…", false, window, cx);
        let subscription = cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.commit_tag(cx);
            }
        });
        input.update(cx, |state, cx| state.focus(window, cx));
        self.tag_input = Some((input, subscription));
        cx.notify();
    }

    fn commit_tag(&mut self, cx: &mut Context<Self>) {
        let Some((input, _subscription)) = self.tag_input.take() else {
            return;
        };
        let tag = input.read(cx).value().trim().to_string();
        if !tag.is_empty() && !self.tags.contains(&tag) {
            self.tags.push(tag);
        }
        cx.notify();
    }

    /// "Enregistrer": a login without any site is asked for twice, as it cannot be filled in
    /// a browser.
    pub(crate) fn submit(&mut self, cx: &mut Context<Self>) {
        if self.logo.loading {
            return;
        }
        self.commit_tag(cx);
        let has_site = self.urls.iter().any(|(_, url)| looks_like_a_site(url.read(cx).value().trim()));
        if self.template == Template::Native(ItemKind::Login) && !has_site && !self.unfillable_confirmed {
            self.unfillable_confirmed = true;
            self.error = Some(
                "Aucun site web renseigné : cet identifiant ne pourra pas être rempli automatiquement. Ajoutez une URL ou cliquez à nouveau sur Enregistrer pour confirmer."
                    .into(),
            );
            cx.notify();
            return;
        }
        self.error = None;
        cx.emit(EditorEvent::Save);
        cx.notify();
    }

    /// Escape leaves what is open, innermost first: the tag being typed, a menu, then the form.
    fn escape(&mut self, cx: &mut Context<Self>) {
        if self.confirming_key.take().is_some() {
            cx.notify();
            return;
        }
        if self.tag_input.take().is_some() {
            // Nothing is kept of the tag.
        } else if self.logo.menu {
            self.logo.menu = false;
        } else if self.menu.is_some() || self.vault_menu {
            self.menu = None;
            self.vault_menu = false;
        } else {
            cx.emit(EditorEvent::Close);
        }
        cx.notify();
    }

    fn close_menus(&mut self, cx: &mut Context<Self>) {
        if self.menu.is_some() || self.vault_menu {
            self.menu = None;
            self.vault_menu = false;
            cx.notify();
        }
    }

    pub fn fail(&mut self, message: String, cx: &mut Context<Self>) {
        self.error = Some(message.into());
        cx.notify();
    }

    /// What was typed, cleaned as the web build does before `put_item`.
    pub fn request(&self, cx: &App) -> SaveRequest {
        let text = |state: &Entity<InputState>| self.kept.text(state, cx);
        let mut custom_fields: Vec<_> = self.template.marker().into_iter().collect();
        for field in &self.fields {
            let value = match &field.value {
                FieldValue::Line(state) if field.existing || is_secret(&field.kind) => text(state),
                FieldValue::Line(state) => text(state).trim().to_string(),
                FieldValue::Codes { area, used, opened_with, stored } => {
                    let now = area.read(cx).value();
                    if now == *opened_with { stored.to_string() } else { recovery_codes_json(&now, used) }
                }
            };
            if value.is_empty() && !field.existing {
                continue;
            }
            let name = field.name.stored(&self.kept, cx);
            let section = field
                .section
                .and_then(|key| self.sections.iter().find(|section| section.key == key))
                .map(|section| {
                    let name = section.name.stored(&self.kept, cx);
                    if name.is_empty() { "Section".to_string() } else { name }
                })
                .unwrap_or_default();
            custom_fields.push(CustomField {
                name: if field.existing { name } else if name.trim().is_empty() { tr("Text field").to_string() } else { name.trim().to_string() },
                value: Zeroizing::new(value),
                kind: field.kind.clone(),
                section,
            });
        }
        if self.kind == ItemKind::Login && self.strict {
            custom_fields.push(CustomField {
                name: "Correspondance stricte du sous-domaine".to_string(),
                value: Zeroizing::new("true".to_string()),
                kind: STRICT_KIND.to_string(),
                section: "Sécurité".to_string(),
            });
        }
        let title = text(&self.title).trim().to_string();
        let totp = text(&self.totp).trim().to_string();
        SaveRequest {
            vault_id: self.vault_id,
            is_edit: self.id.is_some(),
            removals: self.passkeys.iter().filter(|key| key.removed)
                .map(|key| (key.rp.clone(), key.credential.clone())).collect(),
            origin: self.origin,
            destination: self.chosen_vault().map(|vault| (vault.vault_name.clone(), vault.shared)),
            draft: ItemDraft {
                id: self.id,
                kind: self.kind,
                title: if title.is_empty() { self.template.label().to_string() } else { title },
                urls: self
                    .urls
                    .iter()
                    .map(|(_, url)| text(url).trim().to_string())
                    .filter(|url| !url.is_empty())
                    .collect(),
                username: text(&self.username).trim().to_string(),
                password: Zeroizing::new(text(&self.password)),
                totp_uri: if totp.is_empty() { None } else { Some(Zeroizing::new(totp)) },
                notes: Zeroizing::new(self.notes.read(cx).value().to_string()),
                custom_fields,
                tags: self.tags.clone(),
                favorite: self.favorite,
                attachments: Vec::new(),
                passkeys: Vec::new(),
            },
        }
    }

    // ---- Drawing ---------------------------------------------------------------------------

    fn field_name(label: impl Into<SharedString>) -> Div {
        div()
            .text_size(px(11.5))
            .line_height(px(16.7))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(accent_color()))
            .child(label.into())
    }

    /// `.editor-field-row`: a click anywhere in it puts the caret in its field.
    fn row(id: impl Into<ElementId>, state: &Entity<InputState>) -> Stateful<Div> {
        let state = state.clone();
        div()
            .id(id)
            .flex()
            .items_center()
            .gap(px(10.))
            .py(px(9.))
            .px(px(14.))
            .cursor_text()
            .on_click(move |_, window, cx| state.update(cx, |state, cx| state.focus(window, cx)))
    }

    fn main_cell() -> Div {
        div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
    }

    fn actions() -> Div {
        div().flex_none().flex().items_center().gap(px(4.)).cursor_default()
    }

    fn remove_button(id: impl Into<ElementId>) -> Stateful<Div> {
        div()
            .id(id)
            .size(px(26.))
            .flex_none()
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .cursor_default()
            .opacity(0.78)
            .hover(|style| style.opacity(1.).bg(rgba_hex(danger_color(), 0.1)))
            .child(icon(paths::MINUS_CIRCLE, 16., danger_color()))
    }

    /// `.switch`: the track and its knob.
    fn switch(on: bool) -> Div {
        div()
            .w(px(38.))
            .h(px(22.))
            .flex_none()
            .relative()
            .rounded_full()
            .bg(if on { rgb(SWITCH_ON).into() } else { rgba_hex(0x787880, 0.28) })
            .child(
                div()
                    .absolute()
                    .top(px(2.))
                    .left(px(if on { 18. } else { 2. }))
                    .size(px(18.))
                    .rounded_full()
                    .bg(rgb(0xffffff))
                    .shadow(shadow(1., 3., 0.24)),
            )
    }

    fn switch_text(title: &'static str, description: &'static str) -> Div {
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(rgb(ink_color())).child(title))
            .child(div().text_size(px(12.)).text_color(rgb(secondary_color())).child(description))
    }

    fn card() -> Div {
        div()
            .flex()
            .flex_col()
            .rounded(px(12.))
            .bg(rgb(surface_color()))
            .border_1()
            .border_color(neutral_tint(BORDER_ALPHA))
            .shadow(shadow(1., 3., 0.05))
    }

    /// The eye and "Générer" at the right of a secret.
    fn secret_actions(
        &self,
        id: usize,
        state: &Entity<InputState>,
        shown: bool,
        on_shown: impl Fn(&mut Self, bool) + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        let to_generate = state.clone();
        let to_toggle = state.clone();
        let after_generate = on_shown.clone();
        Self::actions()
            .child(small_button(("generate", id), "Générer", ButtonTone::Ghost).on_click(cx.listener(
                move |this, _, window, cx| {
                    cx.stop_propagation();
                    match Self::generate_into(&to_generate, window, cx) {
                        Ok(()) => after_generate(this, true),
                        Err(message) => this.error = Some(message.into()),
                    }
                    cx.notify();
                },
            )))
            .child(
                icon_button(("eye", id), if shown { paths::EYE_OFF } else { paths::EYE }, 15., secondary_color()).on_click(
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        to_toggle.update(cx, |state, cx| state.set_masked(shown, window, cx));
                        on_shown(this, !shown);
                        cx.notify();
                    }),
                ),
            )
    }

    fn passkey_row(&self, index: usize, key: &PasskeyDraft, cx: &mut Context<Self>) -> Div {
        let asking = self.confirming_key == Some(index);
        let mut row = div().flex().flex_col().gap(px(8.)).py(px(10.)).px(px(14.));
        let mut line = div().flex().items_center().gap(px(10.)).child(
            Self::main_cell()
                .child(Self::field_name(tr("Passkey")))
                .when(!key.identity.is_empty(), |cell| cell.child(div().truncate().text_size(px(14.)).child(key.identity.clone())))
                .child(div().text_size(px(12.)).text_color(rgb(secondary_color())).child(key.date.clone())),
        );
        if key.removable && !asking {
            line = line.child(Self::remove_button(("ask-passkey", index))
                .debug_selector(|| format!("ask-passkey-{index}"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.confirming_key = Some(index);
                    cx.notify();
                })));
        }
        row = row.child(line);
        if asking {
            row = row.child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(tr("Remove this passkey?")))
                .child(div().text_size(px(12.)).text_color(rgb(secondary_color()))
                    .child(tr("Saving removes this passkey from LocalVault only. It stays registered on the website.")))
                .child(Self::actions()
                    .child(small_button(("keep-passkey", index), tr("Cancel"), ButtonTone::Secondary)
                        .debug_selector(|| format!("keep-passkey-{index}"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirming_key = None;
                            cx.notify();
                        })))
                    .child(small_button(("remove-passkey", index), tr("Remove"), ButtonTone::Danger)
                        .debug_selector(|| format!("remove-passkey-{index}"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.confirming_key == Some(index) {
                                this.passkeys[index].removed = true;
                                this.confirming_key = None;
                                cx.notify();
                            }
                        }))));
        }
        row
    }

    fn main_card(&self, cx: &mut Context<Self>) -> Div {
        let login = self.template == Template::Native(ItemKind::Login) || self.urls.iter().any(|(_, u)| !u.read(cx).value().is_empty());
        let mut rows = Rows::default();
        for field in &self.fields {
            if field.slot(cx) == FieldSlot::Email {
                rows.push(self.custom_row(field, cx));
            }
        }
        if self.show_username {
            rows.push(
                Self::row("username", &self.username).child(
                    Self::main_cell()
                        .child(Self::field_name("Identifiant"))
                        .child(bare_input(&self.username, 14., 24.3)),
                ),
            );
        }
        if self.show_password {
            rows.push(
                Self::row("password", &self.password)
                    .child(
                        Self::main_cell()
                            .child(Self::field_name("Mot de passe"))
                            .child(bare_input(&self.password, 14., 24.3).font_family(FONT_MONO)),
                    )
                    .child(self.secret_actions(
                        0,
                        &self.password,
                        self.password_shown,
                        |this, shown| this.password_shown = shown,
                        cx,
                    )),
            );
        }
        if login {
            let several = self.urls.len() > 1;
            for (index, (key, url)) in self.urls.iter().enumerate() {
                let key = *key;
                let label = if index == 0 { "Site web".to_string() } else { format!("Site web {}", index + 1) };
                rows.push(
                    Self::row(("url", key), url)
                        .child(Self::main_cell().child(Self::field_name(label)).child(bare_input(url, 14., 24.3)))
                        .when(several, |row| {
                            row.child(Self::remove_button(("remove-url", key)).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.urls.retain(|(candidate, _)| *candidate != key);
                                    this.logo.watches.remove(&key);
                                    cx.notify();
                                },
                            )))
                        }),
                );
            }
        }
        for field in &self.fields {
            if field.slot(cx) == FieldSlot::Website {
                rows.push(self.custom_row(field, cx));
            }
        }
        if login {
            rows.push(
                div()
                    .id("add-url")
                    .py(px(10.5))
                    .px(px(14.))
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(accent_color()))
                    .hover(|style| style.bg(neutral_tint(HOVER_ALPHA)))
                    .child("+ Ajouter un site web")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.push_url("", window, cx);
                        cx.notify();
                    })),
            );
            rows.push(
                div()
                    .id("strict")
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(14.))
                    .py(px(10.))
                    .px(px(14.))
                    .child(Self::switch_text(
                        "Correspondance stricte sur ce sous-domaine uniquement",
                        "Ne suggérer cette fiche que sur le sous-domaine exact (utile pour plusieurs outils internes sur un même domaine).",
                    ))
                    .child(Self::switch(self.strict))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.strict = !this.strict;
                        cx.notify();
                    })),
            );
        }
        for (index, key) in self.passkeys.iter().enumerate() {
            if !key.removed {
                rows.push(self.passkey_row(index, key, cx));
            }
        }
        if self.show_totp {
            rows.push(
                Self::row("totp", &self.totp)
                    .child(
                        Self::main_cell()
                            .child(Self::field_name("Mot de passe à usage unique (2FA)"))
                            .child(bare_input(&self.totp, 14., 24.3).font_family(FONT_MONO)),
                    )
                    .child(
                        Self::actions()
                            .child(
                                div()
                                    .h(px(29.))
                                    .px(px(10.))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(secondary_color()))
                                    .child(icon(paths::QR, 14., secondary_color()))
                                    .child("Capture QR"),
                            )
                            .child(
                                div()
                                    .size(px(30.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon(paths::IMPORT, 14., secondary_color())),
                            ),
                    ),
            );
        }
        for field in &self.fields {
            if field.section.is_none() && field.slot(cx) == FieldSlot::Other {
                rows.push(self.custom_row(field, cx));
            }
        }
        let empty = rows.0.is_empty();
        rows.into_card(Self::card()).child(self.add_field(MenuOwner::Root, empty, cx))
    }

    fn custom_row(&self, field: &FieldDraft, cx: &mut Context<Self>) -> Stateful<Div> {
        let key = field.key;
        let name = match &field.name {
            DraftName::Label(label) => Self::field_name(label.clone())
                .debug_selector(|| format!("editor-label-{key}"))
                .into_any_element(),
            DraftName::Custom(input) => bare_input(input, 11.5, 16.7)
                .font_weight(FontWeight::SEMIBOLD).text_color(rgb(accent_color())).into_any_element(),
        };
        let move_buttons = self.move_buttons(field, cx);
        let remove = Self::remove_button(("remove-field", key)).on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.fields.retain(|field| field.key != key);
            cx.notify();
        }));
        match &field.value {
            FieldValue::Line(state) => {
                let secret = is_secret(&field.kind);
                let value = bare_input(state, 14., 24.3);
                Self::row(("field", key), state)
                    .child(Self::main_cell().child(name).child(if secret { value.font_family(FONT_MONO) } else { value }))
                    .when(secret, |row| {
                        row.child(self.secret_actions(
                            key,
                            state,
                            field.shown,
                            move |this, shown| {
                                if let Some(field) = this.fields.iter_mut().find(|field| field.key == key) {
                                    field.shown = shown;
                                }
                            },
                            cx,
                        ))
                    })
                    .child(move_buttons).child(remove)
            }
            FieldValue::Codes { area, .. } => div()
                .id(("field", key))
                .flex()
                .items_center()
                .gap(px(10.))
                .py(px(9.))
                .px(px(14.))
                .child(Self::main_cell().child(name).child(bare_area(area, 14.).font_family(FONT_MONO)))
                .child(move_buttons).child(remove),
        }
    }

    /// "+ ajouter un autre champ" and, when open, the kinds of field above it.
    fn add_field(&self, owner: MenuOwner, standalone: bool, cx: &mut Context<Self>) -> Div {
        let id = match owner {
            MenuOwner::Root => 0,
            MenuOwner::Section(key) => key,
        };
        let button = div()
            .id(("add-field", id))
            .flex()
            .items_center()
            .justify_between()
            .py(px(10.5))
            .px(px(14.))
            .text_size(px(13.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(accent_color()))
            .hover(|style| style.bg(neutral_tint(HOVER_ALPHA)))
            .when(standalone, |button| {
                button
                    .rounded(px(12.))
                    .bg(rgb(surface_color()))
                    .border_1()
                    .border_color(neutral_tint(BORDER_ALPHA))
                    .shadow(shadow(1., 3., 0.05))
            })
            .when(!standalone, |button| button.border_t_1().border_color(neutral_tint(BORDER_ALPHA)).rounded_b(px(11.)))
            .child(format!("+ {}", tr("Add another field")))
            .child(icon(paths::CHEVRON_DOWN, 14., accent_color()))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.vault_menu = false;
                this.menu = if this.menu == Some(owner) { None } else { Some(owner) };
                cx.notify();
            }));
        let wrap = div().relative().child(button);
        if self.menu != Some(owner) {
            return wrap;
        }
        let mut menu = div()
            .id(("field-menu", id))
            .occlude()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(46.))
            .max_h(px(290.))
            .overflow_y_scroll()
            .p(px(6.))
            .rounded(px(12.))
            .bg(rgb(surface_color()))
            .border_1()
            .border_color(neutral_tint(BORDER_ALPHA))
            .shadow(popover_shadow());
        for (choice, (kind, label, _, _)) in FIELD_TYPES.iter().enumerate() {
            let section = *kind == "section";
            if section {
                menu = menu.child(div().h(px(1.)).my(px(4.)).mx(px(6.)).bg(neutral_tint(BORDER_ALPHA)));
            }
            menu = menu.child(
                div()
                    .id(("field-type", choice))
                    .group("field-type")
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .py(px(7.))
                    .px(px(11.))
                    .rounded(px(8.))
                    .text_size(px(13.5))
                    .text_color(rgb(ink_color()))
                    .hover(|style| style.bg(rgb(accent_color())).text_color(rgb(0xffffff)))
                    .child(tr(label))
                    .when(section, |option| {
                        option.child(
                            div()
                                .text_size(px(11.5))
                                .text_color(rgb(secondary_color()))
                                .group_hover("field-type", |style| style.text_color(rgba_hex(0xffffff, 0.85)))
                                .child(tr("Group several fields")),
                        )
                    })
                    .on_click(cx.listener(move |this, _, window, cx| this.add_from_menu(choice, owner, window, cx))),
            );
        }
        wrap.child(deferred(menu).with_priority(1))
    }

    fn tags_row(&self, cx: &mut Context<Self>) -> Div {
        let mut row = div().flex().flex_wrap().items_center().gap(px(7.));
        for (index, tag) in self.tags.iter().enumerate() {
            let removed = tag.clone();
            row = row.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .py(px(4.))
                    .px(px(10.))
                    .rounded_full()
                    .bg(rgba_hex(accent_color(), 0.13))
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(accent_color()))
                    .child(tag.clone())
                    .child(
                        div()
                            .id(("remove-tag", index))
                            .size(px(12.))
                            .child(icon(paths::CLOSE, 12., accent_color()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.tags.retain(|tag| *tag != removed);
                                cx.notify();
                            })),
                    ),
            );
        }
        match &self.tag_input {
            Some((input, _)) => row.child(
                div()
                    .w(px(148.))
                    .h(px(28.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(accent_color()))
                    .bg(rgb(surface_color()))
                    .child(bare_input(input, 12.5, 20.)),
            ),
            None => row.child(
                div()
                    .id("add-tag")
                    .h(px(28.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .rounded_full()
                    .border_1()
                    .border_color(neutral_tint(BORDER_STRONG_ALPHA))
                    .bg(rgb(surface_color()))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(accent_color()))
                    .hover(|style| style.bg(rgb(crate::ui::hover_color())))
                    .child("+ Ajouter un tag")
                    .on_click(cx.listener(|this, _, window, cx| this.start_tag(window, cx))),
            ),
        }
    }

    fn chosen_vault(&self) -> Option<&EditorVault> {
        self.vaults.iter().find(|vault| vault.id == self.vault_id)
    }

    fn moving(&self) -> bool {
        self.origin.is_some_and(|(id, _)| id != self.vault_id)
    }

    fn footer(&self, cx: &mut Context<Self>) -> Div {
        let chosen = self.chosen_vault();
        let mut button = div()
            .id("vault-picker")
            .debug_selector(|| "editor-vault-picker".to_owned())
            .max_w(px(235.))
            .h(px(34.))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(7.))
            .rounded(px(9.))
            .border_1()
            .border_color(neutral_tint(BORDER_STRONG_ALPHA))
            .bg(rgb(subtle_color()))
            .text_size(px(13.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(ink_color()));
        if let Some(vault) = chosen {
            button = button
                .when_some(vault.icon.clone(), |button, picture| button.child(img(picture).size(px(16.)).flex_none()))
                .child(div().min_w_0().truncate().child(vault.name.clone()));
        }
        button = button
            .child(icon(paths::CHEVRON_DOWN, 13., ink_color()))
            .hover(|style| style.bg(rgb(crate::ui::hover_color())))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, _, cx| {
                this.menu = None;
                this.vault_menu = !this.vault_menu;
                cx.notify();
            }));
        let mut picker = div().relative().child(button);
        if self.vault_menu {
            let mut popover = div()
                .id("editor-vault-options")
                .max_h(px(240.))
                .overflow_y_scroll()
                .occlude()
                .absolute()
                .right_0()
                .bottom(px(42.))
                .w(px(256.))
                .p(px(8.))
                .flex()
                .flex_col()
                .rounded(px(13.))
                .bg(rgb(surface_color()))
                .border_1()
                .border_color(neutral_tint(BORDER_ALPHA))
                .shadow(popover_shadow())
                .child(
                    div()
                        .pt(px(4.))
                        .px(px(9.))
                        .pb(px(6.))
                        .text_size(px(11.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(tertiary_color()))
                        .child(tracked(tr("Vaults"), 0.55)),
                );
            for (index, vault) in self.vaults.iter().enumerate() {
                let id = vault.id;
                popover = popover.child(
                    div()
                        .id(("vault", index))
                        .debug_selector(move || format!("editor-vault-{index}"))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(9.))
                        .py(px(8.))
                        .px(px(9.))
                        .rounded(px(8.))
                        .text_size(px(13.5))
                        .text_color(rgb(ink_color()))
                        .hover(|style| style.bg(neutral_tint(HOVER_ALPHA)))
                        .child(icon(if vault.personal { paths::SHIELD } else { paths::VAULT }, 15., ink_color()))
                        .child(div().flex_1().min_w_0().truncate().child(vault.name.clone()))
                        .when(vault.shared, |option| option.child(icon(paths::USERS, 13., tertiary_color())))
                        .when(id == self.vault_id, |option| option.child(icon(paths::CHECK, 15., accent_color())))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.vault_id = id;
                            this.error = None;
                            this.vault_menu = false;
                            cx.notify();
                        })),
                );
            }
            picker = picker.child(deferred(popover).with_priority(1));
        }
        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(10.))
            .py(px(12.))
            .px(px(18.))
            .rounded_b(px(16.))
            .border_t_1()
            .border_color(neutral_tint(BORDER_ALPHA))
            .bg(rgb(surface_color()))
            .child(picker)
            .child(
                div()
                    .id("save")
                    .debug_selector(|| "editor-save".to_owned())
                    .flex_none()
                    .h(px(34.))
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .rounded(px(10.))
                    .bg(rgb(accent_color()))
                    .shadow(shadow(1., 2., 0.12))
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(0xffffff))
                    .hover(|style| style.bg(rgb(accent_hover_color())))
                    .child(tr(if self.moving() { "Save and move" } else { "Save" }))
                    .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
            )
    }
}

#[cfg(test)]
impl ItemEditor {
    /// Types in the title, the identifier, the first site, or the field of that name.
    pub(crate) fn type_in(&mut self, what: &str, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let state = match what {
            "title" => self.title.clone(),
            "username" => self.username.clone(),
            "url" => self.urls[0].1.clone(),
            name => self
                .fields
                .iter()
                .find_map(|field| match &field.value {
                    FieldValue::Line(state) if field.name.value(cx).as_ref() == name => Some(state.clone()),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("no field named {name}")),
        };
        state.update(cx, |state, cx| state.set_value(text.to_string(), window, cx));
    }

    pub(crate) fn shown_error(&self) -> Option<SharedString> {
        self.error.clone()
    }
}

/// The rows of a card: each one after the first is ruled off from the one above.
#[derive(Default)]
struct Rows(Vec<AnyElement>);

impl Rows {
    fn push<E: Styled + IntoElement>(&mut self, row: E) {
        let row = if self.0.is_empty() { row } else { row.border_t_1().border_color(neutral_tint(BORDER_ALPHA)) };
        self.0.push(row.into_any_element());
    }

    fn into_card(self, card: Div) -> Div {
        card.children(self.0)
    }
}

impl Render for ItemEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_edit = self.id.is_some();
        let title = self.title.read(cx).value().to_string();
        let first_url = self.urls.first().map(|(_, url)| url.read(cx).value().trim().to_string()).unwrap_or_default();

        let mut body = div().flex().flex_col().gap(px(14.)).child(
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(self.logo_button(&title, &first_url, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h(px(44.))
                        .px(px(14.))
                        .flex()
                        .items_center()
                        .rounded(px(11.))
                        .border_1()
                        .border_color(neutral_tint(BORDER_STRONG_ALPHA))
                        .bg(rgb(surface_color()))
                        .child(bare_input(&self.title, 17., 26.).font_weight(FontWeight::SEMIBOLD)),
                ),
        );
        if self.logo.loading {
            body = body.child(div().text_size(px(13.)).child("Chargement de l’image…"));
        } else if self.logo.menu {
            body = body.child(self.logo_actions(cx));
        }
        if matches!(self.logo.edit, crate::site_icons::Edit::Replace(_)) {
            body = body.child(div().text_size(px(13.)).text_color(rgb(secondary_color()))
                .child("Logo personnalisé prêt (enregistrez la fiche pour le conserver)."));
        }
        if self.organized {
            body = body.child(div().text_size(px(13.)).text_color(rgb(secondary_color()))
                .child(tr("Review the changes before saving. Close without saving to keep the original fields.")));
        } else if is_edit && self.organization_plan(cx).is_some() {
            body = body.child(small_button("organize-import", tr("Organize imported fields"), ButtonTone::Secondary)
                .debug_selector(|| "organize-import".to_string())
                .on_click(cx.listener(|this, _, window, cx| this.organize_import(window, cx))));
        }
        body = body.child(self.main_card(cx));
        for section in &self.sections {
            let key = section.key;
            let mut rows = Rows::default();
            for field in self.fields.iter().filter(|field| field.section == Some(key)) {
                rows.push(self.custom_row(field, cx));
            }
            body = body.child(
                rows.into_card(
                    Self::card().child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.))
                            .py(px(9.))
                            .px(px(14.))
                            .rounded_t(px(11.))
                            .bg(rgb(subtle_color()))
                            .border_b_1()
                            .border_color(neutral_tint(BORDER_ALPHA))
                            .child(div().flex_1().min_w_0().child(
                                match &section.name {
                                    DraftName::Label(label) => div().text_size(px(13.)).line_height(px(20.))
                                        .font_weight(FontWeight::BOLD).child(label.clone()).into_any_element(),
                                    DraftName::Custom(input) => bare_input(input, 13., 20.)
                                        .font_weight(FontWeight::BOLD).into_any_element(),
                                },
                            ))
                            .child(Self::remove_button(("remove-section", key)).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.fields.retain(|field| field.section != Some(key));
                                    this.sections.retain(|section| section.key != key);
                                    cx.notify();
                                },
                            ))),
                    ),
                )
                .child(self.add_field(MenuOwner::Section(key), false, cx)),
            );
        }

        body = body
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .py(px(11.))
                    .px(px(14.))
                    .rounded(px(12.))
                    .bg(rgb(surface_color()))
                    .border_1()
                    .border_color(neutral_tint(BORDER_ALPHA))
                    .child(Self::field_name("Remarques"))
                    .child(bare_area(&self.notes, 13.5)),
            )
            .child(self.tags_row(cx))
            .child(
                div()
                    .id("favorite")
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(14.))
                    .py(px(11.))
                    .px(px(13.))
                    .rounded(px(11.))
                    .bg(rgb(subtle_color()))
                    .child(Self::switch_text("Favori", "Épingler cet élément dans Favoris"))
                    .child(Self::switch(self.favorite))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.favorite = !this.favorite;
                        cx.notify();
                    })),
            )
            .when_some(self.error.clone(), |body, message| {
                body.child(
                    div()
                        .py(px(10.))
                        .px(px(12.))
                        .rounded(px(10.))
                        .bg(rgba_hex(danger_color(), 0.1))
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(danger_color()))
                        .child(message),
                )
            });

        let back = if is_edit {
            div().size(px(30.)).flex_none().into_any_element()
        } else {
            icon_button("editor-back", paths::ARROW_LEFT, 16., secondary_color())
                .on_click(cx.listener(|_, _, _, cx| cx.emit(EditorEvent::Back)))
                .into_any_element()
        };
        backdrop("editor-backdrop")
            .track_focus(&self.focus)
            // Escape reaches here as a key when no field has the caret, as a field's action otherwise.
            .on_action(cx.listener(|this, _: &Escape, _, cx| this.escape(cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.escape(cx);
                }
            }))
            .child(
            div()
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.close_menus(cx)))
                .w(px(600.))
                .max_h(relative(0.88))
                .flex()
                .flex_col()
                .rounded(px(16.))
                .bg(rgb(surface_color()))
                .shadow(modal_shadow())
                .child(
                    div()
                        .flex_none()
                        .h(px(55.))
                        .px(px(22.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .rounded_t(px(16.))
                        .border_b_1()
                        .border_color(neutral_tint(BORDER_ALPHA))
                        .child(back)
                        .child(
                            div()
                                .flex_1()
                                .text_center()
                                .text_size(px(15.5))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(ink_color()))
                                .child(if is_edit { "Modifier l'élément" } else { "Nouvel élément" }),
                        )
                        .child(
                            icon_button("editor-close", paths::CLOSE, 16., secondary_color())
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(EditorEvent::Close))),
                        ),
                )
                .child(
                    div()
                        .id("editor-body")
                        .min_h_0()
                        .overflow_y_scroll()
                        .bg(rgb(detail_color()))
                        .py(px(18.))
                        .pl(px(22.))
                        .pr(px(37.))
                        .child(body),
                )
                .when(self.moving(), |panel| {
                    panel.child(
                        div().flex_none().px(px(20.)).py(px(8.)).text_size(px(12.))
                            .text_color(rgb(secondary_color()))
                            .child(tr("Moving changes the item UUID and invalidates its old links."))
                            .when(self.linked, |notice| {
                                notice.child(div().child(tr("Linked copies stay connected and can receive your changes.")))
                            })
                            .when(self.chosen_vault().is_some_and(|vault| vault.shared), |notice| {
                                notice.child(div().child(tr("Members of this vault will be able to read the item.")))
                            }),
                    )
                })
                .child(self.footer(cx)),
        )
    }
}

// ---- Rules without drawing -----------------------------------------------------------------

/// `/^(https?:\/\/)?[a-z0-9-]+(\.[a-z0-9-]+)+/i`: a host with at least one dot.
fn looks_like_a_site(text: &str) -> bool {
    let lower = text.to_lowercase();
    let host = lower.strip_prefix("https://").or_else(|| lower.strip_prefix("http://")).unwrap_or(&lower);
    let label = |text: &str| text.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').count();
    let first = label(host);
    first > 0 && host[first..].strip_prefix('.').is_some_and(|rest| label(rest) > 0)
}

struct RecoveryCode {
    code: String,
    used: bool,
}

fn unique_codes(entries: impl IntoIterator<Item = RecoveryCode>) -> Vec<RecoveryCode> {
    let mut seen = HashSet::new();
    entries
        .into_iter()
        .map(|entry| RecoveryCode { code: entry.code.trim().to_string(), used: entry.used })
        .filter(|entry| !entry.code.is_empty() && seen.insert(entry.code.clone()))
        .collect()
}

/// `parseDesktopRecoveryCodes()`: the stored list, or what was pasted, one code per entry.
fn parse_recovery_codes(raw: &str) -> Vec<RecoveryCode> {
    let text = raw.trim();
    if text.is_empty() {
        return Vec::new();
    }
    if text.starts_with('[')
        && let Ok(serde_json::Value::Array(entries)) = serde_json::from_str(text)
    {
        return unique_codes(entries.into_iter().map(|entry| match entry {
            serde_json::Value::String(code) => RecoveryCode { code, used: false },
            other => RecoveryCode {
                code: match other.get("code") {
                    Some(serde_json::Value::String(code)) => code.clone(),
                    Some(serde_json::Value::Number(code)) => code.to_string(),
                    _ => String::new(),
                },
                used: match other.get("used") {
                    Some(serde_json::Value::Bool(used)) => *used,
                    Some(serde_json::Value::Number(used)) => used.as_f64().is_some_and(|used| used != 0.),
                    Some(serde_json::Value::String(used)) => !used.is_empty(),
                    _ => false,
                },
            },
        }));
    }
    let alphanumeric = |text: &str| !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric());
    let mut codes = Vec::new();
    for piece in text.split(['\r', '\n', ',', ';', '\t']) {
        let piece = piece.trim();
        // A list marker ("1.", "-", "•") goes, when at least four letters or digits follow.
        // A numeric code is not a list index. Require punctuation after the index.
        let suffix = piece.trim_start_matches(|c: char| c.is_ascii_digit());
        let cleaned = if let Some(rest) = piece.strip_prefix(['•', '-', '*']) {
            rest.trim_start()
        } else if suffix.len() < piece.len() {
            suffix.strip_prefix(['.', ')']).map_or(piece, str::trim_start)
        } else {
            piece
        };
        if cleaned.is_empty() {
            continue;
        }
        // Two to four groups of three to six, such as "abcd-efgh": one code written in groups.
        let groups: Vec<&str> = cleaned.split(|c: char| c.is_whitespace() || c == '-').collect();
        let grouped = (2..=4).contains(&groups.len())
            && groups.iter().all(|group| alphanumeric(group) && (3..=6).contains(&group.len()));
        if grouped {
            codes.push(cleaned.to_string());
        } else {
            codes.extend(
                cleaned
                    .split_whitespace()
                    .filter(|part| (4..=64).contains(&part.encode_utf16().count()))
                    .map(str::to_string),
            );
        }
    }
    unique_codes(codes.into_iter().map(|code| RecoveryCode { code, used: false }))
}

/// What is stored for recovery codes: `[{"code":…,"used":…}]`, or nothing when there is none.
fn recovery_codes_json(text: &str, used: &HashSet<String>) -> String {
    let codes = parse_recovery_codes(text);
    if codes.is_empty() {
        return String::new();
    }
    let entries: Vec<serde_json::Value> = codes
        .into_iter()
        .map(|entry| serde_json::json!({ "code": entry.code.clone(), "used": used.contains(&entry.code) }))
        .collect();
    serde_json::Value::Array(entries).to_string()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::{looks_like_a_site, parse_recovery_codes, recovery_codes_json};

    #[gpui_kit::test]
    fn passkey_removal_is_confirmed_and_stays_in_the_draft(cx: &mut gpui_kit::TestAppContext) {
        use super::{ItemEditor, ItemKind};
        use gpui_kit::{AppContext as _, Modifiers, component::Root};

        let dir = tempfile::tempdir().unwrap();
        let store = crate::demo::open_demo_vault(&dir.path().join("vault.db"), "snapshot").unwrap();
        let mut item = store.list_all_items().unwrap().into_iter()
            .find(|item| item.kind == ItemKind::Login).unwrap();
        item.passkeys = vec![vault_core::Passkey {
            credential_id: "one".into(), rp_id: "example.org".into(), rp_name: String::new(),
            user_name: "member".into(), user_display_name: String::new(), user_handle_b64: "test".into(),
            private_key_pkcs8_b64: "synthetic".to_owned().into(), created_at_unix: None, sign_count: 0,
        }];
        cx.update(gpui_kit::init);
        let mut editor = None;
        let (_root, cx) = cx.add_window_view(|window, cx| {
            let form = cx.new(|cx| ItemEditor::new(
                ItemKind::Login.into(), Some(&item), Vec::new(), item.vault_id, window, cx,
            ));
            editor = Some(form.clone());
            Root::new(form, window, cx)
        });
        let editor = editor.unwrap();
        cx.run_until_parked();
        for action in ["ask-passkey-0", "keep-passkey-0", "ask-passkey-0", "remove-passkey-0"] {
            assert!(editor.read_with(cx, |form, cx| form.request(cx).removals.is_empty()));
            let button = cx.debug_bounds(action).expect("passkey action");
            cx.simulate_click(button.center(), Modifiers::none());
            cx.run_until_parked();
        }
        let request = editor.read_with(cx, |form, cx| form.request(cx));
        assert_eq!(request.removals, vec![("example.org".to_owned(), "one".to_owned())]);
        assert!(request.draft.passkeys.is_empty());
        assert_eq!(item.passkeys.len(), 1);
    }

    #[gpui_kit::test]
    fn identity_labels_route_clicks_and_tab_to_values(cx: &mut gpui_kit::TestAppContext) {
        use super::{DraftName, ItemEditor, ItemKind, MenuOwner};
        use gpui_kit::{AppContext as _, Modifiers, component::Root};

        cx.update(gpui_kit::init);
        let mut editor = None;
        let (_root, cx) = cx.add_window_view(|window, cx| {
            let form = cx.new(|cx| ItemEditor::new(
                ItemKind::Identity.into(), None, Vec::new(), uuid::Uuid::new_v4(), window, cx,
            ));
            editor = Some(form.clone());
            Root::new(form, window, cx)
        });
        let editor = editor.unwrap();
        cx.run_until_parked();
        let label = cx.debug_bounds("editor-label-2").expect("first name label");
        cx.simulate_click(label.center(), Modifiers::none());
        cx.simulate_input("Camille");
        cx.simulate_keystrokes("tab");
        cx.simulate_input("Martin");
        cx.run_until_parked();
        editor.update_in(cx, |form, window, cx| {
            let fields = form.request(cx).draft.custom_fields;
            assert_eq!(fields.len(), 2);
            assert_eq!((fields[0].name.as_str(), fields[0].value.as_str()), ("Prénom", "Camille"));
            assert_eq!((fields[1].name.as_str(), fields[1].value.as_str()), ("Nom", "Martin"));
            assert!(form.sections.iter().all(|section| matches!(section.name, DraftName::Label(_))));
            let contact = form.sections[0].key;
            form.add_from_menu(3, MenuOwner::Section(contact), window, cx);
            assert!(matches!(form.fields.last().unwrap().name, DraftName::Custom(_)));
        });
    }

    #[test]
    fn card_address_fields_survive_language_changes_without_duplicates() {
        for locale in ["en", "fr", "es", "it", "de", "pt"] {
            for (key, _) in super::CARD_ADDRESS {
                let name = crate::language::translated(key, locale);
                assert_eq!(super::CARD_ADDRESS.iter().filter(|(candidate, aliases)|
                    super::billing_label_matches(name, candidate, aliases)).count(), 1);
            }
        }
        assert!(super::is_delivery_section("Lieferadresse"));
        assert!(!super::is_delivery_section("Rechnungsadresse"));
        assert!(super::billing_label_matches("Billing address", "Billing address", &[]));
        assert!(super::billing_label_matches("Billing ZIP", "Postal code", &["zip"]));
    }

    #[test]
    fn a_site_needs_a_host_with_a_dot() {
        assert!(looks_like_a_site("https://boulangerie.exemple.fr/compte"));
        assert!(looks_like_a_site("Exemple.FR"));
        assert!(!looks_like_a_site("localhost"));
        assert!(!looks_like_a_site("https://intranet"));
        assert!(!looks_like_a_site(""));
    }

    #[test]
    fn numeric_recovery_codes_keep_every_digit_including_leading_zeroes() {
        let raw = "001234567\n2. 000123456\n• 1234-5678\n987654321";
        let entries = parse_recovery_codes(raw);
        assert_eq!(entries.iter().map(|e| e.code.as_str()).collect::<Vec<_>>(),
            ["001234567", "000123456", "1234-5678", "987654321"]);
    }

    #[test]
    fn recovery_codes_are_read_from_a_paste_and_from_what_was_stored() {
        let pasted: Vec<String> =
            parse_recovery_codes("1. abcd-efgh\n2) ijkl mnop\n• qrstuvwx, qrstuvwx; yz").into_iter().map(|entry| entry.code).collect();
        assert_eq!(pasted, ["abcd-efgh", "ijkl mnop", "qrstuvwx"]);

        let used = HashSet::from(["ijkl mnop".to_string()]);
        let stored = recovery_codes_json("abcd-efgh\nijkl mnop", &used);
        assert_eq!(stored, r#"[{"code":"abcd-efgh","used":false},{"code":"ijkl mnop","used":true}]"#);
        let read = parse_recovery_codes(&stored);
        assert_eq!(read.len(), 2);
        assert!(!read[0].used && read[1].used);
        assert_eq!(recovery_codes_json("  \n", &used), "");
    }
}
