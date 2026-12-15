//! Optional introduction to this window. Pairing always goes through Devices and its proof.
use super::*;
use crate::share_data::{CHROME_WEB_STORE_URL, IPHONE_URL};
use crate::share_ui::{backdrop, button, compact_modal, description, modal_title, qr_box, svg_picture};
use vault_desktop_engine::Command;

const STEPS: [(&str, &str); 5] = [
    ("Votre compte", "Ouvrez ce menu pour changer de compte ou associer un autre appareil."),
    ("Recherche instantanée", "Retrouvez un identifiant, une note ou un code en saisissant quelques lettres."),
    ("Nouvel élément", "Choisissez une catégorie pour ajouter un mot de passe, un document ou une carte."),
    ("Vos coffres", "Personnel reste privé. Créez un autre coffre avec le bouton + pour partager des éléments."),
    ("Réglages", "Invitez une personne dans Organisation. Dans Sécurité, choisissez comment déverrouiller LocalVault."),
];

#[derive(Default)]
pub(super) struct Welcome {
    step: usize,
    qr: Option<Arc<Image>>,
    error: bool,
}

impl MainScreen {
    pub fn start_welcome(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.welcome = Some(Welcome::default());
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

    fn advance_welcome(&mut self, cx: &mut Context<Self>) {
        if let Some(welcome) = &mut self.welcome {
            welcome.step += 1;
            if welcome.step > STEPS.len() { self.welcome = None }
        }
        cx.notify();
    }

    pub(super) fn welcome_layer(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let state = self.welcome.as_ref()?;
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
            .child(modal_title(title)).child(description(body)).child(actions);
        let bubble = match step {
            1 => bubble.left(px(226.)).top(px(46.)),
            2 => bubble.left(relative(0.35)).top(px(58.)),
            3 => bubble.right(px(16.)).top(px(58.)),
            4 => bubble.left(px(226.)).top(relative(0.39)),
            _ => bubble.left(px(226.)).bottom(px(18.)),
        };
        Some(backdrop("tour").bg(rgba_hex(0, 0.1)).child(bubble))
    }
}
