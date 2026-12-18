//! What reaches the main screen from outside its own buttons: the application menu and its
//! shortcuts, and a two-factor link handed over by the system.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use uuid::Uuid;
use vault_core::{ItemDraft, ItemKind, totp_now};
use zeroize::Zeroizing;

use super::{BadgeSize, ItemRow, MainScreen, item_badge};
use crate::accounts_page::Start;
use crate::app_menu::MenuCommand;
use crate::otpauth_link::{OtpauthLink, match_key};
use crate::settings_page::Pane;
use crate::share_ui::{actions_row, backdrop, button, compact_modal, description, input_box, modal_title, note, problem};
use crate::ui::{subtle_color, ButtonTone, HOVER_ALPHA, secondary_color, neutral_tint, icon_button, paths};

/// The window "Ajouter un code 2FA", open over the screen for a link the system handed over.
pub(super) struct OtpLinkModal {
    link: OtpauthLink,
    search: Entity<InputState>,
    /// The entry that already has a code and was clicked once: a second click replaces it.
    confirm_replace: Option<Uuid>,
    problem: Option<SharedString>,
    _search: Subscription,
}

/// `otpauthLinkCandidates()`: the logins that can take the code, those whose name or site looks
/// like the issuer first, then by name. `query` narrows them by title, identifier or site.
pub(super) fn otp_candidates<'a>(items: &'a [ItemRow], issuer: &str, query: &str) -> Vec<&'a ItemRow> {
    let issuer_key = match_key(issuer);
    let query = query.trim().to_lowercase();
    let matches_issuer = |row: &ItemRow| {
        !issuer_key.is_empty() && (match_key(&row.title).contains(&issuer_key) || match_key(&row.first_url).contains(&issuer_key))
    };
    let mut found: Vec<&ItemRow> = items
        .iter()
        .filter(|row| row.kind == ItemKind::Login && !row.archived && !row.deleted)
        .filter(|row| query.is_empty() || row.filter_text.contains(&query))
        .collect();
    found.sort_by(|a, b| {
        matches_issuer(b).cmp(&matches_issuer(a)).then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
    });
    found
}

impl MainScreen {
    /// Says something in the toast of the screen.
    pub fn say(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.show_toast(text.into(), cx);
    }

    /// Reads again the density and the zoom after the settings changed outside this screen.
    pub fn refresh_look(&mut self, cx: &mut Context<Self>) {
        self.look = crate::look::Look::saved();
        cx.notify();
    }

    pub fn apply_zoom(&mut self, percent: u16, cx: &mut Context<Self>) {
        self.look.zoom = f32::from(percent) / 100.;
        if let Some((page, _)) = &self.settings {
            page.update(cx, |page, cx| page.update_zoom(percent, cx));
        }
        cx.notify();
    }

    /// Does what an entry of the application menu asks, as `handleMenuAction` of the web build.
    /// Returns false for what the window itself has to do.
    pub fn menu(&mut self, command: &MenuCommand, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.busy_with_form(cx) {
            return true;
        }
        match command {
            MenuCommand::Settings | MenuCommand::About | MenuCommand::Shortcuts => {
                self.open_settings(window, cx);
                let pane = match command {
                    MenuCommand::About => Pane::About,
                    MenuCommand::Shortcuts => Pane::Shortcuts,
                    _ => Pane::General,
                };
                if let Some((page, _)) = &self.settings {
                    page.update(cx, |page, cx| page.show(pane, cx));
                }
            }
            MenuCommand::NewItem => {
                if self.leave_pages(window, cx) {
                    self.open_picker(window, cx);
                }
            }
            MenuCommand::NewKind(kind) => {
                if self.leave_pages(window, cx) {
                    self.open_editor(*kind, None, window, cx);
                }
            }
            MenuCommand::NewVault => {
                if self.leave_pages(window, cx) && self.center.read(cx).new_vault_form().is_none() {
                    self.center.update(cx, |center, cx| center.toggle_new_vault(window, cx));
                }
            }
            MenuCommand::Import => {
                if self.leave_pages(window, cx) {
                    self.show_import(None, window, cx);
                }
            }
            MenuCommand::FocusSearch => {
                if self.leave_pages(window, cx) {
                    self.search.update(cx, |state, cx| state.focus(window, cx));
                }
            }
            MenuCommand::AddAccount => self.open_accounts(Start::Add, window, cx),
            MenuCommand::ManageAccounts => self.open_accounts(Start::List, window, cx),
            MenuCommand::CopyPassword
            | MenuCommand::CopyTotp
            | MenuCommand::CopyUsername
            | MenuCommand::EditItem
            | MenuCommand::ToggleFavorite
            | MenuCommand::ToggleArchive
            | MenuCommand::DeleteItem => self.item_menu(command, window, cx),
            _ => return false,
        }
        true
    }

    pub fn busy_with_form(&self, cx: &App) -> bool {
        self.welcome.is_some() || self.modal.is_some() || self.collections.is_open() || self.otp_link.is_some() || self.center.read(cx).is_open()
            || self.center.read(cx).new_vault_form().is_some()
            || self.settings.is_some() || self.accounts.is_some() || self.devices.is_some()
            || self.large_type.is_some() || self.attachment_preview.is_some() || self.passkey_to_remove.is_some()
    }

    /// Closes the pages shown over the screen so what the menu opens is seen. False while an
    /// entry is being written: its window keeps the screen.
    fn leave_pages(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.busy_with_form(cx) {
            return false;
        }
        if self.tutorials.is_some() { self.navigate(false, window, cx); }
        self.popover = None;
        self.settings = None;
        self.devices = None;
        self.accounts = None;
        window.focus(&self.focus, cx);
        cx.notify();
        true
    }

    /// The entries of the menu that act on the entry shown.
    fn item_menu(&mut self, command: &MenuCommand, window: &mut Window, cx: &mut Context<Self>) {
        // Never act on the entry hidden behind another page.
        if self.tutorials.is_some() || self.settings.is_some() || self.accounts.is_some() || self.devices.is_some() || self.large_type.is_some()
            || self.attachment_preview.is_some() || self.passkey_to_remove.is_some()
        {
            return;
        }
        let Some(item) = self.detail.clone() else {
            return self.show_toast("Sélectionnez d'abord un élément.".into(), cx);
        };
        if item.deleted {
            return;
        }
        match command {
            MenuCommand::CopyPassword if item.password.is_empty() => {
                self.show_toast("Aucun mot de passe sur cette fiche.".into(), cx);
            }
            MenuCommand::CopyPassword => self.copy("Mot de passe", item.password.clone(), cx),
            MenuCommand::CopyUsername if item.username.is_empty() => {
                self.show_toast("Aucun identifiant sur cette fiche.".into(), cx);
            }
            MenuCommand::CopyUsername => self.copy("Identifiant", Zeroizing::new(item.username.clone()), cx),
            MenuCommand::CopyTotp => match item.totp_uri.as_ref().and_then(|uri| totp_now(uri).ok()) {
                Some(now) => self.copy("Code 2FA", Zeroizing::new(now.code), cx),
                None => self.show_toast("Aucun code 2FA configuré sur cette fiche.".into(), cx),
            },
            MenuCommand::EditItem => {
                if self.leave_pages(window, cx) {
                    self.open_editor(item.kind, Some(item), window, cx);
                }
            }
            MenuCommand::ToggleFavorite => self.toggle_favorite(item.id, !item.favorite, cx),
            MenuCommand::ToggleArchive => self.set_archived(item.id, !item.archived, cx),
            MenuCommand::DeleteItem if !item.deleted => self.move_to_trash(item.id, cx),
            _ => {}
        }
    }

    /// Opens "Ajouter un code 2FA" for a link the system handed over.
    pub fn receive_otp_link(&mut self, link: OtpauthLink, window: &mut Window, cx: &mut Context<Self>) {
        if !self.leave_pages(window, cx) {
            return self.show_toast("Terminez l'élément en cours, puis rouvrez le lien 2FA.".into(), cx);
        }
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Rechercher une connexion…"));
        let watch = cx.subscribe(&search, |this, _, _: &InputEvent, cx| {
            if let Some(modal) = &mut this.otp_link {
                modal.confirm_replace = None;
                modal.problem = None;
            }
            cx.notify();
        });
        search.update(cx, |state, cx| state.focus(window, cx));
        self.otp_link = Some(OtpLinkModal { link, search, confirm_replace: None, problem: None, _search: watch });
        cx.notify();
    }

    fn close_otp_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.otp_link = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// "Nouvelle fiche": a login named after the link, holding its code, opened to be completed.
    fn otp_link_to_new_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(modal) = self.otp_link.take() else {
            return;
        };
        // A new login is a draft. Cancelling must not leave the secret in the vault.
        self.open_editor(ItemKind::Login, None, window, cx);
        if let Some(super::Modal::Editor(editor)) = &self.modal {
            editor.update(cx, |editor, cx| editor.prefill_otp(&modal.link, window, cx));
        }
    }

    /// Writes the code of the link into a login; one that already has a code asks a second click.
    fn otp_link_to_entry(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if self.otp_link.is_none() { return; }
        let read = self.with_item(id, |store| store.get_item(id));
        let Some(modal) = &mut self.otp_link else { return };
        if !self.items.iter().any(|row| row.id == id && row.kind == ItemKind::Login && !row.archived && !row.deleted) {
            modal.problem = Some("Connexion introuvable.".into());
            return cx.notify();
        }
        let item = match read {
            Ok(item) => item,
            Err(err) => {
                modal.problem = Some(err.to_string().into());
                return cx.notify();
            }
        };
        if item.kind != ItemKind::Login || item.archived || item.deleted {
            modal.problem = Some("Connexion introuvable.".into());
            return cx.notify();
        }
        let title = if item.title.is_empty() { "Sans titre".to_string() } else { item.title.clone() };
        if item.totp_uri.is_some() && modal.confirm_replace != Some(id) {
            modal.confirm_replace = Some(id);
            modal.problem = Some(format!("« {title} » a déjà un code 2FA. Cliquez à nouveau pour le remplacer.").into());
            return cx.notify();
        }
        let draft = ItemDraft {
            id: Some(item.id),
            kind: item.kind,
            title: item.title,
            urls: item.urls,
            username: item.username,
            password: item.password,
            totp_uri: Some(Zeroizing::new(modal.link.uri.clone())),
            notes: item.notes,
            custom_fields: item.custom_fields,
            tags: item.tags,
            favorite: item.favorite,
            attachments: item.attachments,
            passkeys: item.passkeys,
        };
        let outcome = self.with_item(id, |store| store.put_item(item.vault_id, draft));
        match outcome {
            Ok(saved) => {
                self.close_otp_link(window, cx);
                self.selected = Some(saved.id);
                self.revealed.clear();
                self.saved_item(id, cx);
                self.show_toast(format!("Code 2FA ajouté à « {title} ».").into(), cx);
                self.record_change(saved.id, "item_updated", "Élément mis à jour.", cx);
            }
            Err(err) => {
                if let Some(modal) = &mut self.otp_link {
                    modal.problem = Some(err.to_string().into());
                }
                cx.notify();
            }
        }
    }

    /// `drawOtpauthLinkModal()`.
    pub(super) fn otp_link_layer(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let modal = self.otp_link.as_ref()?;
        let query = modal.search.read(cx).value().to_string();
        let candidates = otp_candidates(&self.items, &modal.link.issuer, &query);
        let option = |id: ElementId| {
            div()
                .id(id)
                .flex_none()
                .flex()
                .items_center()
                .gap(px(10.))
                .py(px(8.))
                .px(px(10.))
                .rounded(px(10.))
                .hover(|style| style.bg(neutral_tint(HOVER_ALPHA)))
        };
        let meta = |title: SharedString, sub: SharedString| {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(div().truncate().font_weight(FontWeight::SEMIBOLD).text_size(px(13.5)).child(title))
                .child(div().truncate().text_size(px(12.5)).text_color(rgb(secondary_color())).child(sub))
        };
        let mut list = div().id("otp-link-list").flex().flex_col().gap(px(2.)).max_h(px(240.)).overflow_y_scroll();
        if candidates.is_empty() {
            list = list.child(note("Aucune connexion trouvée."));
        }
        for row in candidates.into_iter().take(100) {
            let id = row.id;
            let title = if row.title.is_empty() { "Sans titre".to_string() } else { row.title.clone() };
            let sub: Vec<&str> = [row.subtitle.as_str(), if row.has_totp { "2FA déjà configurée" } else { "" }]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect();
            let sub = if sub.is_empty() { "Sans identifiant".to_string() } else { sub.join(" · ") };
            list = list.child(
                option(("otp-link-entry", row.id.as_u128() as usize).into())
                    .child(self.badge(row.id, row.kind, &row.title, &row.hosts, BadgeSize::Compact)
                        .unwrap_or_else(|| item_badge(row.template, &row.title, &row.first_url, BadgeSize::Compact)))
                    .child(meta(title.into(), sub.into()))
                    .on_click(cx.listener(move |this, _, window, cx| this.otp_link_to_entry(id, window, cx))),
            );
        }
        let issuer = if modal.link.issuer.is_empty() { "Service inconnu".to_string() } else { modal.link.issuer.clone() };
        let account = if modal.link.account.is_empty() { "Compte non précisé".to_string() } else { modal.link.account.clone() };
        Some(
            backdrop("otp-link-backdrop")
                .on_click(cx.listener(|this, _, window, cx| this.close_otp_link(window, cx)))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        this.close_otp_link(window, cx);
                    }
                }))
                .child(
                    compact_modal(460.)
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div().flex().items_center().justify_between().child(modal_title("Ajouter un code 2FA")).child(
                                icon_button("otp-link-close", paths::CLOSE, 16., secondary_color())
                                    .on_click(cx.listener(|this, _, window, cx| this.close_otp_link(window, cx))),
                            ),
                        )
                        .child(
                            div()
                                .py(px(10.))
                                .px(px(12.))
                                .rounded(px(10.))
                                .bg(rgb(subtle_color()))
                                .child(meta(issuer.into(), account.into())),
                        )
                        .child(
                            option("otp-link-new".into())
                                .border_1()
                                .border_color(neutral_tint(crate::ui::BORDER_ALPHA))
                                .child(meta("Nouvelle fiche".into(), "Créer une connexion avec ce code.".into()))
                                .on_click(cx.listener(|this, _, window, cx| this.otp_link_to_new_entry(window, cx))),
                        )
                        .child(description("Ou ajoutez-le à une connexion existante :"))
                        .child(input_box("otp-link-search", &modal.search, false))
                        .child(list)
                        .when_some(modal.problem.clone(), |body, text| body.child(problem(text)))
                        .child(actions_row().justify_end().child(
                            button("otp-link-cancel", "Annuler", ButtonTone::Secondary, false)
                                .on_click(cx.listener(|this, _, window, cx| this.close_otp_link(window, cx))),
                        )),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{ItemKind, ItemRow, Uuid, otp_candidates};

    #[gpui_kit::test]
    fn cancelling_a_new_login_from_a_link_leaves_no_entry(cx: &mut gpui_kit::TestAppContext) {
        use super::{MainScreen, OtpauthLink};
        use crate::main_screen::{Modal, Snapshot};
        use gpui_kit::AppContext as _;
        cx.update(gpui_kit::component::init);
        let dir = std::env::temp_dir().join(format!("localvault-link-{}", Uuid::new_v4()));
        let store = crate::demo::open_demo_vault(&dir.join("vault.db"), "correct horse").unwrap();
        let initial = store.list_all_items().unwrap().len();
        let snapshot = Snapshot::read(store).unwrap();
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let copy = slot.clone();
        let (_root, cx) = cx.add_window_view(move |window, cx| {
            let screen = cx.new(|cx| MainScreen::new(snapshot, window, cx));
            *copy.borrow_mut() = Some(screen.clone());
            gpui_kit::component::Root::new(screen, window, cx)
        });
        let screen = slot.borrow().clone().unwrap();
        screen.update_in(cx, |screen, window, cx| {
            let link = OtpauthLink {
                issuer: "Exemple".into(), account: "camille@exemple.fr".into(),
                uri: "otpauth://totp/Exemple?secret=AAAAAAAAAAAAAAAA".into(),
            };
            screen.receive_otp_link(link.clone(), window, cx);
            screen.otp_link_to_new_entry(window, cx);
            let Some(Modal::Editor(editor)) = &screen.modal else { panic!("no editor") };
            let draft = editor.read(cx).request(cx).draft;
            assert!(draft.id.is_none());
            assert_eq!(draft.title, link.issuer);
            assert_eq!(draft.username, link.account);
            assert_eq!(draft.totp_uri.as_ref().unwrap().as_str(), link.uri);
            screen.close_modal(window, cx);
            assert_eq!(screen.vault.store().list_all_items().unwrap().len(), initial);
        });
        // Windows keeps the database file locked until the window releases its store.
        drop((screen, slot, _root));
        cx.update(|window, _| window.remove_window());
        cx.run_until_parked();
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn row(title: &str, url: &str, kind: ItemKind) -> ItemRow {
        ItemRow {
            hosts: crate::site_icons::hosts(&[url.to_owned()]),
            revision: (0, 0, [0; 32]),
            password_revision: None,
            id: Uuid::new_v4(),
            vault_id: Uuid::nil(),
            template: kind.into(),
            kind,
            title: title.into(),
            subtitle: String::new(),
            card_network: None,
            first_url: url.into(),
            search: super::super::search::Search::new(title, "", url),
            filter_text: format!("{} {url}", title.to_lowercase()),
            tags: Vec::new(),
            favorite: false,
            archived: false,
            deleted: false,
            deleted_at: None,
            updated_at: 0,
            created_at: 0,
            has_passkey: false,
            has_totp: false,
        }
    }

    #[test]
    fn a_two_factor_link_offers_the_logins_and_those_of_its_issuer_first() {
        let mut archived = row("Exemple ancien", "", ItemKind::Login);
        archived.archived = true;
        let items = vec![
            row("Banque", "banque.exemple.fr", ItemKind::Login),
            row("Atelier", "exemple.fr", ItemKind::Login),
            row("Exemple", "", ItemKind::Login),
            row("Exemple note", "", ItemKind::SecureNote),
            archived,
        ];
        let titles = |issuer: &str, query: &str| -> Vec<String> {
            otp_candidates(&items, issuer, query).into_iter().map(|row| row.title.clone()).collect()
        };
        // The three logins whose name or site carries the issuer come first, by name.
        assert_eq!(titles("Exemple", ""), ["Atelier", "Banque", "Exemple"]);
        assert_eq!(titles("Atelier", ""), ["Atelier", "Banque", "Exemple"]);
        assert_eq!(titles("Banque", ""), ["Banque", "Atelier", "Exemple"]);
        assert_eq!(titles("", "banq"), ["Banque"]);
        assert!(titles("Exemple", "rien de tel").is_empty());
    }
}
