//! Optional introduction to this window. Pairing always goes through Devices and its proof.
use super::*;
use crate::import_page::Source;
use crate::share_data::{CHROME_WEB_STORE_URL, IPHONE_URL};
use crate::share_ui::{backdrop, button, compact_modal, description, modal_title, qr_box, svg_picture};
use vault_desktop_engine::Command;

const STEPS: [(&str, &str); 6] = [
    ("Votre compte", "Ouvrez ce menu pour changer de compte ou associer un autre appareil."),
    ("Recherche instantanée", "Retrouvez un identifiant, une note ou un code en saisissant quelques lettres."),
    ("Nouvel élément", "Choisissez une catégorie pour ajouter un mot de passe, un document ou une carte."),
    ("Vos coffres", "Personnel reste privé. Créez un autre coffre avec le bouton + pour partager des éléments."),
    ("Réglages", "Invitez une personne dans Organisation. Dans Sécurité, choisissez comment déverrouiller LocalVault."),
    ("Aide et tutoriels", "Dans Aide, cliquez sur Tutoriels pour retrouver tous les guides et revoir cette visite à votre rythme."),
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
        let mut choices = div().id("import-choices").min_h_0().overflow_y_scroll().flex().flex_col().gap(px(4.));
        for (index, (name, detail, path, color, source)) in [
            ("Google Chrome", "Ouvrir les réglages des mots de passe", paths::GRID, 0x3478e5, Some(Source::Chrome)),
            ("Safari et Mots de passe", "Retrouver les identifiants enregistrés par Apple", paths::LOCK, 0x7564d9, Some(Source::Apple)),
            ("Google Authenticator", "Importer les codes de vérification par code QR", paths::SHIELD, 0x18966e, Some(Source::Authenticator)),
            ("1Password", "Récupérer les fiches et les pièces jointes", paths::ARCHIVE, 0x1785b6, Some(Source::OnePassword)),
            ("Autre source", "Firefox, autres gestionnaires et fichiers CSV", paths::PLUS, 0xb57425, None),
        ].into_iter().enumerate() {
            choices = choices.child(div().id(("welcome-source", index)).flex_none().flex().items_center().gap(px(12.))
                .p(px(9.)).rounded(px(11.)).cursor_pointer().hover(|d| d.bg(rgba_hex(accent_color(), 0.08)))
                .child(div().flex().items_center().justify_center().size(px(38.)).rounded(px(10.)).bg(rgba_hex(color, 0.11))
                    .child(icon(path, 20., color)))
                .child(div().flex_1().min_w_0().child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                    .child(div().text_size(px(13.)).text_color(rgb(secondary_color())).child(detail)))
                .child(icon(paths::CHEVRON_RIGHT, 15., tertiary_color()))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(state) = &mut this.welcome { state.offer_import = false }
                    this.show_import(source, window, cx);
                })));
        }
        backdrop("welcome-import").child(compact_modal(510.)
            .child(div().text_size(px(24.)).font_weight(FontWeight::BOLD).child("Importer mes mots de passe"))
            .child(description("Choisissez une source. Vous pourrez vérifier le contenu et le coffre de destination avant de confirmer l’import."))
            .child(choices)
            .child(div().flex().justify_end().child(button("import-later", "Plus tard", ButtonTone::Secondary, false)
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(state) = &mut this.welcome { state.offer_import = false }
                    cx.notify();
                })))))
    }

    fn advance_welcome(&mut self, cx: &mut Context<Self>) {
        if let Some(welcome) = &mut self.welcome {
            welcome.step += 1;
            if welcome.step > STEPS.len() { self.welcome = None }
        }
        cx.notify();
    }

    pub(super) fn welcome_layer(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let state = self.welcome.as_ref()?;
        if self.center.read(cx).is_open() { return None }
        if state.offer_import { return Some(self.import_prompt(cx)) }
        let step = state.step;
        let next = if step == 0 { "Faire la visite" } else if step == STEPS.len() { "Terminer" } else { "Suivant" };
        let actions = div().flex().items_center().justify_between()
            .child(button("skip-tour", "Passer", ButtonTone::Ghost, false).on_click(cx.listener(|this, _, _, cx| {
                this.welcome = None;
                cx.notify();
            })))
            .child(button("next-tour", next, ButtonTone::Primary, false).on_click(cx.listener(|this, _, _, cx| this.advance_welcome(cx))));
        if step == 0 {
            let qr = match &state.qr {
                Some(image) => qr_box(image, 136.),
                None => div().child(if state.error { "Code QR indisponible" } else { "Préparation du code QR…" }),
            };
            let panel = compact_modal(540.)
                .child(div().text_size(px(23.)).font_weight(FontWeight::BOLD).child("Bienvenue dans LocalVault"))
                .child(description("Votre compte est prêt. Retrouvez vos identifiants dans le navigateur et sur vos autres appareils."))
                .child(div().flex().items_center().gap(px(18.)).child(qr).child(
                    div().flex_1().min_w_0().flex().flex_col().gap(px(10.))
                        .child(modal_title("Sur votre iPhone"))
                        .child(description("Scannez ce code pour installer LocalVault. Si vous avez déjà l’application, cliquez sur « Associer un appareil »."))
                        .child(button("welcome-download", "Ouvrir l’App Store", ButtonTone::Ghost, true)
                            .on_click(|_, _, cx| cx.open_url(IPHONE_URL)))
                        .child(button("welcome-pair", "Associer un appareil", ButtonTone::Secondary, false)
                            .on_click(cx.listener(|this, _, window, cx| this.open_devices(window, cx))))))
                .child(button("welcome-chrome", "Installer l’extension Chrome", ButtonTone::Secondary, false)
                    .on_click(|_, _, cx| cx.open_url(CHROME_WEB_STORE_URL)))
                .child(actions);
            return Some(backdrop("welcome").child(panel));
        }
        let (title, body) = STEPS[step - 1];
        let bubble = compact_modal(322.).absolute()
            .child(div().text_size(px(12.)).text_color(rgb(accent_color())).child(format!("{step} sur {}", STEPS.len())))
            .child(modal_title(title)).child(description(body))
            .when(step == STEPS.len(), |bubble| bubble.child(
                button("tour-guides", "Ouvrir les tutoriels", ButtonTone::Secondary, false)
                    .on_click(cx.listener(|this, _, window, cx| this.open_tutorials(window, cx)))))
            .child(actions);
        let bubble = match step {
            1 => bubble.left(px(226.)).top(px(46.)),
            2 => bubble.left(relative(0.35)).top(px(58.)),
            3 => bubble.right(px(16.)).top(px(58.)),
            4 => bubble.left(px(226.)).top(relative(0.39)),
            5 => bubble.left(px(226.)).bottom(px(18.)),
            _ => bubble.right(px(65.)).top(px(51.)).child(div().absolute().right(px(134.)).top(px(-16.))
                .text_size(px(19.)).text_color(rgb(surface_color())).child("▲")),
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
        for _ in 0..STEPS.len() { self.advance_welcome(cx); }
        assert_eq!(self.welcome.as_ref().unwrap().step, STEPS.len());
        self.open_tutorials(w, cx);
        assert!(self.welcome.is_none());
        assert!(self.tutorials.is_some());
        self.navigate(false, w, cx);
        assert!(self.tutorials.is_none());
        self.navigate(true, w, cx);
        assert!(self.tutorials.is_some());
        self.navigate(false, w, cx);
    }
}
