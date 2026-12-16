//! Optional introduction to this window. Pairing always goes through Devices and its proof.
use super::*;
use crate::import_page::Source;
use crate::share_data::{CHROME_WEB_STORE_URL, IPHONE_URL};
use crate::share_ui::{backdrop, button, compact_modal, description, modal_title, qr_box, svg_picture};
use vault_desktop_engine::Command;

#[derive(Clone, Copy)]
enum Target {
    Account, Search, Categories, NewItem, Help, Personal, AddVault, Audit, Settings, Organisation, Roles, Kit,
}

const STEPS: &[(Target, &str, &str)] = &[
    (Target::Account, "Vos comptes", "Cliquez sur votre avatar pour changer de compte ou retrouver vos appareils. Chaque compte se déverrouille séparément."),
    (Target::Search, "Retrouver une fiche", "Tapez le début d’un site ou d’un identifiant. Les flèches permettent de revenir à la vue précédente et de repartir en avant."),
    (Target::Categories, "Filtrer par catégorie", "Ouvrez ce menu pour isoler les cartes, les documents ou les notes sécurisées. Choisissez « Toutes les catégories » pour tout retrouver."),
    (Target::NewItem, "Enregistrer un identifiant", "Cliquez sur « Nouvel élément ». Choisissez la catégorie, le coffre et le titre. Ajoutez le site, votre identifiant et votre mot de passe, puis enregistrez."),
    (Target::Help, "Aide et tutoriels", "Vous retrouverez tous les guides dans Aide, puis Tutoriels. Vous pourrez aussi y revoir cette visite."),
    (Target::Personal, "Votre coffre Personnel", "Gardez ici vos fiches privées. Pour partager avec votre famille ou votre équipe, créez un coffre séparé."),
    (Target::AddVault, "Créer un coffre", "Cliquez sur le + à côté de Coffres. Donnez un nom au nouveau coffre, par exemple « Équipe », puis cliquez sur « Créer ». Vous pourrez ensuite y ajouter des fiches."),
    (Target::Audit, "Vérifier vos mots de passe", "Watchtower réunit les alertes du coffre. Sur chaque fiche concernée, cliquez sur la cloche pour voir les conseils et les actions à effectuer."),
    (Target::Settings, "Vos réglages", "La roue dentée ouvre les réglages. Vous y trouverez votre compte, les invitations, les sauvegardes et les options de sécurité."),
    (Target::Organisation, "Inviter une personne", "Dans Réglages, choisissez « Organisation » sous « Mon compte ». Saisissez l’adresse e-mail de la personne et sélectionnez le coffre à partager."),
    (Target::Roles, "Choisir les droits", "Choisissez les droits, puis « Préparer l’invitation ». Après confirmation, vérifiez le brouillon et envoyez-le. Vérifiez l’identité de la personne avant d’accepter sa demande."),
    (Target::Kit, "Préparer votre kit d’urgence", "Dans Réglages, ouvrez « Mon compte » et générez le kit d’urgence PDF. Conservez-le hors du coffre pour retrouver l’accès si vous oubliez votre mot de passe."),
];

#[derive(Default)]
pub(super) struct Welcome {
    offer_import: bool,
    step: usize,
    qr: Option<Arc<Image>>,
    error: bool,
}

impl MainScreen {
    pub fn start_welcome(&mut self, offer_import: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.welcome = Some(Welcome { offer_import, ..Welcome::default() });
        window.focus(&self.focus, cx);
        cx.notify();
        let Some(engine) = self.engine.clone() else { return };
        let job = cx.background_spawn(async move {
            let answer = engine.run(Command::QrSvg { payload: IPHONE_URL.to_owned() })?;
            answer["svg"].as_str().map(str::to_owned).ok_or_else(|| "Code QR indisponible.".to_owned())
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |this, cx| {
                if let Some(welcome) = &mut this.welcome {
                    match result {
                        Ok(svg) => welcome.qr = Some(svg_picture(&svg)),
                        Err(_) => welcome.error = true,
                    }
                    cx.notify();
                }
            })
        }).detach();
    }

    pub(super) fn show_import(&mut self, source: Option<Source>, window: &mut Window, cx: &mut Context<Self>) {
        self.center.update(cx, |center, cx| {
            center.open_import(None, window, cx);
            if let (Some(source), Some(page)) = (source, center.import_page()) {
                page.update(cx, |page, cx| page.begin(source, window, cx));
            }
        });
        cx.notify();
    }

    fn import_prompt(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let sources = [
            (Source::Chrome, "Google Chrome", "Mots de passe"),
            (Source::Apple, "Safari", "Mots de passe Apple"),
            (Source::OnePassword, "1Password", "Coffres et documents"),
            (Source::Firefox, "Firefox", "Mots de passe"),
            (Source::Authenticator, "Google Authenticator", "Codes de vérification"),
            (Source::Managers, "Autres sources", "Fichier CSV ou ZIP"),
        ];
        let mut choices = div().id("import-choices").min_h_0().overflow_y_scroll().flex().flex_col().gap(px(10.));
        for (row_index, pair) in sources.chunks(2).enumerate() {
            let mut row = div().flex_none().flex().gap(px(10.));
            for (col, &(source, name, detail)) in pair.iter().enumerate() {
                row = row.child(div().id(("welcome-source", row_index * 2 + col)).flex_1().min_w_0()
                    .flex().items_center().gap(px(12.)).h(px(82.)).px(px(14.)).rounded(px(14.))
                    .bg(rgb(surface_color())).border_1().border_color(neutral_tint(BORDER_ALPHA))
                    .cursor_pointer().hover(|d| d.bg(rgba_hex(accent_color(), 0.06)).border_color(rgba_hex(accent_color(), 0.56)))
                    .child(source.logo(44.))
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(3.))
                        .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child(name))
                        .child(div().text_size(px(12.5)).text_color(rgb(secondary_color())).child(detail)))
                    .child(icon(paths::CHEVRON_RIGHT, 14., tertiary_color()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(state) = &mut this.welcome { state.offer_import = false }
                        this.show_import(Some(source), window, cx);
                    })));
            }
            choices = choices.child(row);
        }
        let footer = div().flex_none().flex().items_center().gap(px(8.))
            .child(icon(paths::SHIELD, 16., 0x219964))
            .child(div().flex_1().min_w_0().text_size(px(12.5)).text_color(rgb(secondary_color()))
                .child("Vous vérifierez l’aperçu avant de confirmer l’import."))
            .child(button("import-later", "Plus tard", ButtonTone::Secondary, false)
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(state) = &mut this.welcome { state.offer_import = false }
                    cx.notify();
                })));
        backdrop("welcome-import").child(compact_modal(624.).bg(rgb(detail_color())).p(px(26.))
            .child(div().text_size(px(25.)).font_weight(FontWeight::BOLD).child("Importer mes mots de passe"))
            .child(description("Où enregistrez-vous vos mots de passe et vos codes de vérification ?"))
            .child(choices).child(footer))
    }

    pub(super) fn advance_welcome(&mut self, cx: &mut Context<Self>) {
        if let Some(welcome) = &mut self.welcome {
            welcome.step += 1;
            if welcome.step > STEPS.len() { self.welcome = None }
        }
        cx.notify();
    }

    pub(super) fn welcome_layer(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let state = self.welcome.as_ref()?;
        if self.settings.is_some() || self.center.read(cx).is_open() || self.devices.is_some() { return None }
        if state.offer_import { return Some(self.import_prompt(cx)) }
        let step = state.step;
        let next = if step == STEPS.len() { "Terminer" } else { "Suivant" };
        let actions = div().flex().items_center().justify_between()
            .child(button("skip-tour", "Passer", ButtonTone::Ghost, false).on_click(cx.listener(|this, _, _, cx| {
                this.welcome = None;
                cx.notify();
            })))
            .when(step > 1, |row| row.child(button("previous-tour", "Précédent", ButtonTone::Secondary, true)
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(state) = &mut this.welcome { state.step = state.step.saturating_sub(1) }
                    cx.notify();
                }))))
            .child(button("next-tour", next, ButtonTone::Primary, false).on_click(cx.listener(|this, _, _, cx| this.advance_welcome(cx))));
        if step == 0 {
            let qr = match &state.qr {
                Some(image) => qr_box(image, 136.),
                None => div().child(if state.error { "Code QR indisponible" } else { "Préparation du code QR…" }),
            };
            let heading = |n: &'static str, title: &'static str| {
                div().flex().items_center().gap(px(10.))
                    .child(div().size(px(24.)).flex_none().rounded_full().bg(rgba_hex(accent_color(), 0.1))
                        .text_color(rgb(accent_color())).font_weight(FontWeight::BOLD)
                        .flex().items_center().justify_center().child(n))
                    .child(modal_title(title))
            };
            let panel = compact_modal(540.)
                .child(div().text_size(px(23.)).font_weight(FontWeight::BOLD).child("Bienvenue dans LocalVault"))
                .child(description("Ces étapes sont facultatives. Cliquez sur « Suivant » pour commencer la visite."))
                .child(heading("1", "Utiliser LocalVault dans Chrome"))
                .child(button("welcome-chrome", "Installer l’extension Chrome", ButtonTone::Secondary, false)
                    .on_click(|_, _, cx| cx.open_url(CHROME_WEB_STORE_URL)))
                .child(div().flex_none().h(px(1.)).bg(neutral_tint(BORDER_ALPHA)))
                .child(heading("2", "Retrouver vos fiches sur votre iPhone"))
                .child(div().flex().items_center().gap(px(18.)).child(qr).child(
                    div().flex_1().min_w_0().flex().flex_col().gap(px(12.))
                        .child(description(if state.qr.is_some() {
                            "Scannez ce code pour télécharger LocalVault. Une fois l’application installée, cliquez ci-dessous pour afficher le code QR d’association."
                        } else {
                            "Téléchargez LocalVault depuis l’App Store sur votre iPhone, puis cliquez ci-dessous pour l’associer."
                        }))
                        .child(button("welcome-pair", "Associer mon iPhone", ButtonTone::Secondary, false)
                            .on_click(cx.listener(|this, _, window, cx| this.present_devices(true, window, cx))))))
                .child(heading("3", "Protéger mes données en cas de perte"))
                .child(description("Choisissez un Drive ou un support externe pour vos sauvegardes chiffrées. Conservez votre kit d’urgence séparément."))
                .child(button("welcome-backup", "Configurer ma sauvegarde", ButtonTone::Secondary, false)
                    .on_click(cx.listener(|this, _, window, cx| {
                        let intro = this.welcome.take();
                        this.open_settings(window, cx);
                        if let Some((page, _)) = &this.settings {
                            page.update(cx, |page, cx| page.show(crate::settings_page::Pane::Backup, cx));
                        }
                        this.welcome = intro;
                        cx.notify();
                    })))
                .child(actions);
            return Some(backdrop("welcome").child(panel));
        }
        let (target, title, body) = STEPS[step - 1];
        let body = match target {
            Target::Settings if !self.organization_account => "La roue dentée ouvre les réglages de votre compte, les sauvegardes et les options de sécurité.",
            Target::Organisation if !self.organization_account => "Ouvrez le menu du coffre, puis choisissez « Partager » ou « Gérer le partage ». Saisissez l’adresse e-mail de la personne.",
            _ => body,
        };
        // Non-interactive illustrations keep every control in the tour itself.
        let example: &[(&str, &str)] = match target {
            Target::AddVault => &[("Nom du coffre", "Équipe")],
            Target::Settings if !self.organization_account => &[("Mon compte", "Kit d’urgence"), ("Sécurité", "Verrouillage")],
            Target::Settings => &[("Mon compte", "Kit d’urgence"), ("Organisation", "Invitations"), ("Sécurité", "Verrouillage")],
            Target::Organisation => &[("Adresse e-mail", "camille@exemple.fr"), ("Coffre", "Équipe")],
            Target::Roles => &[("Lecture seule", "Consulter"), ("Édition", "Ajouter et modifier")],
            _ => &[],
        };
        let bubble = compact_modal(356.).absolute()
            .child(div().text_size(px(12.)).text_color(rgb(accent_color())).child(format!("{step} sur {}", STEPS.len())))
            .child(modal_title(title)).child(description(body))
            .when(!example.is_empty(), |bubble| bubble.child(
                div().flex().flex_col().gap(px(7.)).p(px(12.)).rounded(px(10.)).bg(rgb(subtle_color()))
                    .children(example.iter().map(|&(label, value)| {
                        div().flex().justify_between().text_size(px(13.))
                            .child(div().text_color(rgb(secondary_color())).child(label))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(value))
                    }))))
            .child(actions);
        let arrow = |glyph: &'static str| div().absolute().text_size(px(19.)).text_color(rgb(surface_color())).child(glyph);
        let top = |bubble: Div| bubble.top(px(51.)).child(arrow("▲").top(px(-16.)).left(px(168.)));
        let side = |bubble: Div, y: f32| bubble.left(px(238.)).top(px(y - 28.)).child(arrow("◀").left(px(-11.)).top(px(14.)));
        let bubble = match target {
            Target::Account => side(bubble, 69.),
            Target::Search => top(bubble).left(relative(0.33)),
            Target::Categories => bubble.top(px(103.)).left(px(245.)).child(arrow("▲").top(px(-16.)).left(px(68.))),
            Target::NewItem => bubble.right(px(16.)).top(px(51.)).child(arrow("▲").right(px(63.)).top(px(-16.))),
            Target::Help => bubble.right(px(65.)).top(px(51.)).child(arrow("▲").right(px(117.)).top(px(-16.))),
            Target::Personal => side(bubble, 278.),
            Target::AddVault => side(bubble, 241.),
            Target::Audit => side(bubble, 195.),
            _ => bubble.left(px(238.)).bottom(px(12.)).child(arrow("◀").left(px(-11.)).bottom(px(1.))),
        };
        Some(backdrop("tour").bg(rgba_hex(0, 0.1)).child(bubble))
    }
}

#[cfg(test)]
impl MainScreen {
    pub(super) fn check_welcome_routes(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.start_welcome(false, w, cx);
        assert!(!self.welcome.as_ref().unwrap().offer_import);
        self.start_welcome(true, w, cx);
        assert!(self.welcome.as_ref().unwrap().offer_import);
        self.welcome.as_mut().unwrap().offer_import = false;
        self.present_devices(true, w, cx);
        assert!(self.devices.is_some());
        self.devices = None;
        for &(target, _, _) in STEPS {
            self.advance_welcome(cx);
            if matches!(target, Target::Help) {
                self.open_tutorials(w, cx);
                assert!(self.tutorials.is_none());
                assert!(self.welcome.as_ref().unwrap().step < STEPS.len());
            }
        }
        assert_eq!(self.welcome.as_ref().unwrap().step, STEPS.len());
        self.advance_welcome(cx);
        assert!(self.welcome.is_none());
        self.open_tutorials(w, cx);
        assert!(self.tutorials.is_some());
        self.navigate(false, w, cx);
        assert!(self.tutorials.is_none());
        self.navigate(true, w, cx);
        assert!(self.tutorials.is_some());
        self.navigate(false, w, cx);
    }
}
