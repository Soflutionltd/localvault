//! The small windows about a vault, copied from the shipped app: the line that creates one in
//! the sidebar, `openEditVaultModal()`, and `askMemberChange()`, the proof asked before anyone
//! is invited, let in, changed or removed.

use std::sync::Arc;

use gpui_kit::component::input::{Escape, InputEvent, InputState, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use uuid::Uuid;
use vault_desktop_engine::Command;

use crate::main_screen::vault_icon;
use crate::share_data::{Backend, VaultInfo, photo_bytes};
use crate::share_ui::{actions_row, area_box, backdrop, button, compact_modal, field_label, in_background, input_box, modal_title, note, problem};
use crate::ui::{accent_color, subtle_color, BORDER_ALPHA, ButtonTone, HOVER_ALPHA, secondary_color, tertiary_color, neutral_tint, icon_button, paths, rgba_hex};

/// `FLUENT_VAULT_ICONS`: the pictures a vault can take, with the name read aloud.
pub const FLUENT_VAULT_ICONS: [(&str, &str); 72] = [
    ("locked", "Cadenas"),
    ("key", "Clé"),
    ("shield", "Bouclier"),
    ("house", "Maison"),
    ("office-building", "Entreprise"),
    ("hotel", "Hôtel"),
    ("classical-building", "Administration"),
    ("bank", "Banque"),
    ("briefcase", "Mallette"),
    ("credit-card", "Carte bancaire"),
    ("money-bag", "Argent"),
    ("receipt", "Reçu"),
    ("balance-scale", "Balance"),
    ("chart-increasing", "Graphique"),
    ("clipboard", "Porte-bloc"),
    ("calendar", "Calendrier"),
    ("laptop", "Ordinateur portable"),
    ("desktop-computer", "Ordinateur"),
    ("mobile-phone", "Téléphone portable"),
    ("telephone-receiver", "Téléphone"),
    ("television", "Télévision"),
    ("globe-with-meridians", "Internet"),
    ("envelope", "Enveloppe"),
    ("package", "Colis"),
    ("wrapped-gift", "Cadeau"),
    ("shopping-cart", "Courses"),
    ("shopping-bags", "Achats"),
    ("fork-and-knife-with-plate", "Restaurant"),
    ("hot-beverage", "Café"),
    ("wine-glass", "Vin"),
    ("cocktail-glass", "Bar"),
    ("pizza", "Pizza"),
    ("bellhop-bell", "Réception"),
    ("bed", "Chambre"),
    ("lotus", "Spa"),
    ("herb", "Plante"),
    ("seedling", "Jeune pousse"),
    ("airplane", "Avion"),
    ("automobile", "Voiture"),
    ("bicycle", "Vélo"),
    ("camping", "Camping"),
    ("beach-with-umbrella", "Plage"),
    ("dog-face", "Chien"),
    ("cat-face", "Chat"),
    ("teddy-bear", "Ours en peluche"),
    ("red-heart", "Cœur"),
    ("star", "Étoile"),
    ("fire", "Feu"),
    ("rocket", "Fusée"),
    ("gear", "Engrenage"),
    ("hammer-and-wrench", "Outils"),
    ("toolbox", "Boîte à outils"),
    ("graduation-cap", "École"),
    ("books", "Livres"),
    ("camera", "Appareil photo"),
    ("musical-note", "Musique"),
    ("video-game", "Jeux vidéo"),
    ("soccer-ball", "Sport"),
    ("hospital", "Hôpital"),
    ("pill", "Santé"),
    ("tooth", "Dentiste"),
    ("sun", "Soleil"),
    ("crescent-moon", "Lune"),
    ("rainbow", "Arc-en-ciel"),
    ("high-voltage", "Électricité"),
    ("gem-stone", "Diamant"),
    ("crown", "Couronne"),
    ("party-popper", "Fête"),
    ("puzzle-piece", "Puzzle"),
    ("robot", "Robot"),
    ("locked-with-key", "Cadenas et clé"),
    ("old-key", "Clé ancienne"),
];

/// The picture a vault shows: the photo its members imported, the icon chosen for it, or the
/// one drawn from its identifier. Decoded once: keep the answer, do not ask at every frame.
pub fn vault_picture(icon: &str, id: &str, personal: bool) -> Option<Arc<Image>> {
    if let Some((format, bytes)) = photo_bytes(icon) {
        let format = match format {
            "jpeg" => ImageFormat::Jpeg,
            "png" => ImageFormat::Png,
            _ => ImageFormat::Webp,
        };
        return Some(Arc::new(Image::from_bytes(format, bytes)));
    }
    vault_icon(icon, Uuid::parse_str(id).unwrap_or_default(), personal)
}

// ---- A new vault, in the sidebar -----------------------------------------------------------

pub enum NewVaultEvent {
    /// The vault exists: its identifier.
    Created(String),
    Failed(String),
}

/// `.vault-create`: a name and "Créer", under the vaults of the sidebar.
pub struct NewVaultForm {
    backend: Option<Backend>,
    name: Entity<InputState>,
    busy: bool,
    _subscription: Subscription,
}

impl EventEmitter<NewVaultEvent> for NewVaultForm {}

impl NewVaultForm {
    pub fn new(backend: Option<Backend>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Nom du coffre…"));
        let subscription = cx.subscribe_in(&name, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.submit(window, cx);
            }
        });
        name.update(cx, |state, cx| state.focus(window, cx));
        Self { backend, name, busy: false, _subscription: subscription }
    }

    #[cfg(test)]
    pub(crate) fn type_name(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.name.update(cx, |state, cx| state.set_value(text.to_string(), window, cx));
    }

    /// "Créer": a vault to share, in the account that is open. An empty name does nothing.
    pub(crate) fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_string();
        if name.is_empty() || self.busy {
            return;
        }
        self.busy = true;
        in_background(
            self.backend.clone(),
            window,
            cx,
            move |backend| backend(Command::CreateVault { account_id: None, name, kind: "shared".into() }),
            |this, created, _, cx| {
                this.busy = false;
                match created {
                    Ok(created) => cx.emit(NewVaultEvent::Created(created["id"].as_str().unwrap_or_default().to_string())),
                    Err(message) => cx.emit(NewVaultEvent::Failed(message)),
                }
            },
        );
    }
}

impl Render for NewVaultForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .pt(px(4.))
            .px(px(2.))
            .flex()
            .items_center()
            .gap(px(6.))
            .child(input_box("new-vault-name", &self.name, false).h(px(30.)).px(px(8.)).flex_1().min_w_0())
            .child(button("new-vault-create", "Créer", ButtonTone::Primary, true).on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))))
    }
}

// ---- The proof before a member change ------------------------------------------------------

/// What the backend checks before a member change: the account's 2FA code and, on a computer
/// without Touch ID, its password. With Touch ID the backend asks for it itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proof {
    pub totp_code: Option<String>,
    pub current_password: Option<String>,
}

/// What the form of `askMemberChange()` accepts: six digits when a code is asked, and a
/// password when the computer has no Touch ID.
pub fn proof_from(needs_totp: bool, biometric: bool, code: &str, password: &str) -> Result<Proof, &'static str> {
    let digits: String = code.chars().filter(char::is_ascii_digit).collect();
    if needs_totp && digits.len() != 6 {
        return Err("Saisissez le code 2FA à 6 chiffres.");
    }
    if !biometric && password.is_empty() {
        return Err("Saisissez votre mot de passe.");
    }
    Ok(Proof {
        totp_code: needs_totp.then_some(digits),
        current_password: (!biometric).then(|| password.to_string()),
    })
}

pub enum ProofEvent {
    Confirmed(Proof),
    Cancelled,
}

pub struct ProofRequest {
    pub title: String,
    pub detail: String,
    pub needs_totp: bool,
    /// Whether the account has its double authentication turned on.
    pub has_totp: bool,
    pub biometric: bool,
    pub biometric_label: String,
}

/// `askMemberChange()`.
pub struct ProofDialog {
    request: ProofRequest,
    totp: Entity<InputState>,
    password: Entity<InputState>,
    error: Option<SharedString>,
    focus: FocusHandle,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<ProofEvent> for ProofDialog {}

impl ProofDialog {
    pub fn new(request: ProofRequest, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let totp = cx.new(|cx| InputState::new(window, cx).placeholder("Code 2FA à 6 chiffres"));
        let password = cx.new(|cx| InputState::new(window, cx).placeholder("Mot de passe").masked(true));
        let on_enter = |this: &mut Self, _: &Entity<InputState>, event: &InputEvent, _: &mut Window, cx: &mut Context<Self>| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.confirm(cx);
            }
        };
        let subscriptions = [cx.subscribe_in(&totp, window, on_enter), cx.subscribe_in(&password, window, on_enter)];
        let focus = cx.focus_handle();
        if request.needs_totp && !request.has_totp {
            window.focus(&focus, cx);
        } else if request.needs_totp {
            totp.update(cx, |state, cx| state.focus(window, cx));
        } else if !request.biometric {
            password.update(cx, |state, cx| state.focus(window, cx));
        } else {
            window.focus(&focus, cx);
        }
        Self { request, totp, password, error: None, focus, _subscriptions: subscriptions }
    }

    /// Whether the account lacks the double authentication this change asks for.
    fn blocked(&self) -> bool {
        self.request.needs_totp && !self.request.has_totp
    }

    #[cfg(test)]
    pub(crate) fn type_in(&mut self, code: &str, password: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.totp.update(cx, |state, cx| state.set_value(code.to_string(), window, cx));
        self.password.update(cx, |state, cx| state.set_value(password.to_string(), window, cx));
    }

    pub(crate) fn confirm(&mut self, cx: &mut Context<Self>) {
        if self.blocked() {
            return;
        }
        let (code, password) = (self.totp.read(cx).value(), self.password.read(cx).value());
        match proof_from(self.request.needs_totp, self.request.biometric, &code, &password) {
            Ok(proof) => cx.emit(ProofEvent::Confirmed(proof)),
            Err(message) => self.error = Some(message.into()),
        }
        cx.notify();
    }
}

impl Render for ProofDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let cancel = || {
            button("proof-cancel", "Annuler", ButtonTone::Ghost, true).on_click(cx.listener(|_, _, _, cx| cx.emit(ProofEvent::Cancelled)))
        };
        let mut modal = compact_modal(460.).child(modal_title(self.request.title.clone())).child(note(self.request.detail.clone()));
        if self.blocked() {
            modal = modal
                .child(note("Cette action demande la double authentification du compte, qui n'est pas encore activée. Activez-la, puis recommencez."))
                .child(actions_row().child(cancel()));
        } else {
            let mut form = div().flex().flex_col().gap(px(12.));
            if self.request.needs_totp {
                form = form.child(
                    div().flex().flex_col().gap(px(6.)).child(field_label("Code 2FA du compte")).child(input_box("proof-totp", &self.totp, true)),
                );
            }
            if self.request.biometric {
                form = form.child(note(format!("{} vous sera ensuite demandé.", self.request.biometric_label)));
            } else {
                form = form.child(
                    div().flex().flex_col().gap(px(6.)).child(field_label("Mot de passe")).child(input_box("proof-password", &self.password, false)),
                );
            }
            modal = modal.child(form.when_some(self.error.clone(), |form, message| form.child(problem(message)))).child(
                actions_row()
                    .child(cancel())
                    .child(button("proof-confirm", "Confirmer", ButtonTone::Primary, true).on_click(cx.listener(|this, _, _, cx| this.confirm(cx)))),
            );
        }
        backdrop("proof-backdrop")
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &Escape, _, cx| cx.emit(ProofEvent::Cancelled)))
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.emit(ProofEvent::Cancelled);
                }
            }))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(ProofEvent::Cancelled)))
            .child(modal.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).id("proof-modal").on_click(|_, _, cx| cx.stop_propagation()))
    }
}

// ---- Name, picture and description of a vault ----------------------------------------------

pub enum EditVaultEvent {
    Saved,
    Close,
}

struct Tile {
    /// What is stored for this picture: empty for the default one, `fluent:…`, or a photo.
    value: String,
    picture: Option<Arc<Image>>,
}

/// `openEditVaultModal()`: renames a vault and sets its picture and description, for every
/// member.
pub struct EditVault {
    backend: Option<Backend>,
    vault: VaultInfo,
    name: Entity<InputState>,
    description: Entity<TextareaState>,
    chosen: String,
    tiles: Vec<Tile>,
    error: Option<SharedString>,
    saving: bool,
    focus: FocusHandle,
    _subscription: Subscription,
}

impl EventEmitter<EditVaultEvent> for EditVault {}

/// What `set_vault_details` is sent: the name without the spaces around it, never empty, and
/// both texts within the lengths the form allows.
pub fn vault_details(name: &str, description: &str) -> Result<(String, String), &'static str> {
    let name: String = name.trim().chars().take(80).collect();
    if name.is_empty() {
        return Err("Donnez un nom au coffre.");
    }
    Ok((name, description.trim().chars().take(500).collect()))
}

impl EditVault {
    pub fn new(backend: Option<Backend>, vault: VaultInfo, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).default_value(vault.name.clone()));
        let description = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(3)
                .placeholder("À quoi sert ce coffre ? (facultatif)")
                .default_value(vault.description.clone())
        });
        let subscription = cx.subscribe_in(&name, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.save(window, cx);
            }
        });
        // A photo the members imported keeps its tile; the default picture, then the 3D icons.
        let mut tiles = Vec::new();
        if vault.icon.starts_with("data:") {
            tiles.push(Tile { value: vault.icon.clone(), picture: vault_picture(&vault.icon, &vault.id, vault.personal) });
        }
        tiles.push(Tile { value: String::new(), picture: vault_picture("", &vault.id, vault.personal) });
        tiles.extend(FLUENT_VAULT_ICONS.iter().map(|(slug, _)| {
            let value = format!("fluent:{slug}");
            Tile { picture: vault_picture(&value, &vault.id, vault.personal), value }
        }));
        name.update(cx, |state, cx| state.focus(window, cx));
        Self {
            backend,
            chosen: if tiles.iter().any(|tile| tile.value == vault.icon) { vault.icon.clone() } else { String::new() },
            vault,
            name,
            description,
            tiles,
            error: None,
            saving: false,
            focus: cx.focus_handle(),
            _subscription: subscription,
        }
    }

    #[cfg(test)]
    pub(crate) fn fill(&mut self, name: &str, icon: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.name.update(cx, |state, cx| state.set_value(name.to_string(), window, cx));
        self.chosen = icon.to_string();
    }

    #[cfg(test)]
    pub(crate) fn shown_error(&self) -> Option<SharedString> {
        self.error.clone()
    }

    pub(crate) fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let (name, description) = match vault_details(&self.name.read(cx).value(), &self.description.read(cx).value()) {
            Ok(details) => details,
            Err(message) => {
                self.error = Some(message.into());
                self.name.update(cx, |state, cx| state.focus(window, cx));
                cx.notify();
                return;
            }
        };
        self.saving = true;
        self.error = None;
        let (vault_id, icon) = (self.vault.id.clone(), self.chosen.clone());
        in_background(
            self.backend.clone(),
            window,
            cx,
            move |backend| backend(Command::SetVaultDetails { vault_id, name, icon, description }),
            |this, saved, _, cx| {
                this.saving = false;
                match saved {
                    Ok(_) => cx.emit(EditVaultEvent::Saved),
                    Err(message) => this.error = Some(message.into()),
                }
            },
        );
        cx.notify();
    }
}

impl Render for EditVault {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let preview = self.tiles.iter().find(|tile| tile.value == self.chosen).and_then(|tile| tile.picture.clone());
        let mut grid = div()
            .id("vault-icons")
            .max_h(px(196.))
            .overflow_y_scroll()
            .p(px(6.))
            .rounded(px(12.))
            .border_1()
            .border_color(neutral_tint(BORDER_ALPHA))
            .flex()
            .flex_wrap()
            .gap(px(6.));
        for (index, tile) in self.tiles.iter().enumerate() {
            let (value, selected) = (tile.value.clone(), tile.value == self.chosen);
            grid = grid.child(
                div()
                    .id(("vault-icon", index))
                    .size(px(40.))
                    .flex_none()
                    .rounded(px(10.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_2()
                    .map(|tile| {
                        if selected {
                            tile.border_color(rgb(accent_color())).bg(rgba_hex(accent_color(), 0.1))
                        } else {
                            tile.border_color(neutral_tint(0.)).hover(|style| style.bg(neutral_tint(HOVER_ALPHA)))
                        }
                    })
                    .when_some(tile.picture.clone(), |tile, picture| tile.child(img(picture).size(px(30.)).flex_none()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.chosen = value.clone();
                        cx.notify();
                    })),
            );
        }
        let close = || cx.listener(|_: &mut Self, _: &ClickEvent, _, cx| cx.emit(EditVaultEvent::Close));
        let modal = compact_modal(460.)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(modal_title("Modifier le coffre"))
                    .child(icon_button("edit-vault-close", paths::CLOSE, 16., secondary_color()).on_click(close())),
            )
            .child(
                div()
                    .id("edit-vault-body")
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(14.))
                            .child(
                                div()
                                    .size(px(64.))
                                    .flex_none()
                                    .rounded(px(16.))
                                    .bg(rgb(subtle_color()))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when_some(preview, |frame, picture| frame.child(img(picture).size(px(56.)).flex_none())),
                            )
                            .child(
                                div().flex_1().min_w_0().flex().flex_col().gap(px(6.)).child(field_label("Nom")).child(input_box("edit-vault-name", &self.name, false)),
                            ),
                    )
                    .child(div().flex().flex_col().gap(px(6.)).child(field_label("Description")).child(area_box(&self.description, false)))
                    .child(div().flex().flex_col().gap(px(6.)).child(field_label("Icône")).child(grid))
                    .when_some(self.error.clone(), |body, message| body.child(problem(message)))
                    .when(self.vault.shared, |body| {
                        body.child(note("Les membres du coffre verront ces changements à leur prochaine synchronisation."))
                    })
                    .child(div().text_size(px(11.5)).text_color(rgb(tertiary_color())).child("Icônes 3D : Fluent Emoji de Microsoft, sous licence MIT.")),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .pt(px(6.))
                    .child(button("edit-vault-cancel", "Annuler", ButtonTone::Secondary, false).on_click(close()))
                    .child(
                        button("edit-vault-save", "Enregistrer", ButtonTone::Primary, false)
                            .when(self.saving, |save| save.opacity(0.5))
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
            );
        backdrop("edit-vault-backdrop")
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &Escape, _, cx| cx.emit(EditVaultEvent::Close)))
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.emit(EditVaultEvent::Close);
                }
            }))
            .on_click(close())
            .child(modal.id("edit-vault-modal").on_click(|_, _, cx| cx.stop_propagation()))
    }
}

#[cfg(test)]
mod tests {
    use super::{FLUENT_VAULT_ICONS, Proof, proof_from, vault_details, vault_picture};

    #[test]
    fn every_icon_offered_exists_and_a_vault_always_has_a_picture() {
        for (slug, label) in FLUENT_VAULT_ICONS {
            assert!(!label.is_empty());
            assert!(vault_picture(&format!("fluent:{slug}"), "", false).is_some(), "{slug} has no picture");
        }
        assert!(vault_picture("", "0b1e7c4e-2f0a-4c57-9d53-6d2c3f1a9e10", false).is_some());
        assert!(vault_picture("", "", true).is_some());
        // An icon this version does not know falls back to the vault's own default.
        assert!(vault_picture("fluent:not-an-icon", "", false).is_some());
    }

    #[test]
    fn a_proof_needs_six_digits_and_a_password_without_touch_id() {
        assert_eq!(proof_from(true, true, "12 34 56", ""), Ok(Proof { totp_code: Some("123456".into()), current_password: None }));
        assert_eq!(proof_from(true, true, "12345", ""), Err("Saisissez le code 2FA à 6 chiffres."));
        assert_eq!(proof_from(true, false, "123456", ""), Err("Saisissez votre mot de passe."));
        assert_eq!(
            proof_from(false, false, "", "correct horse"),
            Ok(Proof { totp_code: None, current_password: Some("correct horse".into()) })
        );
        assert_eq!(proof_from(false, true, "", ""), Ok(Proof { totp_code: None, current_password: None }));
    }

    #[test]
    fn a_vault_keeps_a_name_and_texts_within_their_lengths() {
        assert_eq!(vault_details("  Famille ", " Les comptes de la maison "), Ok(("Famille".into(), "Les comptes de la maison".into())));
        assert_eq!(vault_details("   ", "x"), Err("Donnez un nom au coffre."));
        let (name, description) = vault_details(&"n".repeat(200), &"d".repeat(900)).unwrap();
        assert_eq!((name.len(), description.len()), (80, 500));
    }
}
