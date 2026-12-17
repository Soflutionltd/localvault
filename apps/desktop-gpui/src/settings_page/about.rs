//! "Apparence", "Raccourcis clavier" and "À propos": the density and the size of the interface,
//! the keys this window answers to, and who made what LocalVault is built from.

use std::sync::{Arc, LazyLock};

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::json;
use vault_desktop_engine::Command;

use super::{SettingsPage, button, card, divider, heading, logic, note};
use crate::ui::{accent_color, surface_color, subtle_color, BORDER_ALPHA, BORDER_STRONG_ALPHA, ButtonTone, secondary_color, neutral_tint, icon, paths, rgba_hex, small_button};

/// The keys this window answers to, under the names of the shipped app's list.
const SHORTCUTS: [(&str, &str); 3] =
    [("Ouvrir les réglages", "⌘ ,"), ("Verrouiller LocalVault", "⇧ ⌘ L"), ("Fermer une fenêtre modale", "Échap")];

/// Where Soflution is found, as the shipped app's card lists it.
const LINKS: [(&str, &str); 3] = [
    ("soflution.com", "https://soflution.com"),
    ("X · @Soflutionltd", "https://x.com/Soflutionltd"),
    ("GitHub", "https://github.com/Soflutionltd"),
];

const APP_LICENSE: &str = "PolyForm Shield 1.0.0";

/// Third-party resources and the licence specific to each one.
const CREDITS: [(&str, &str); 3] = [
    ("Icônes 3D et images des catégories · Fluent Emoji de Microsoft", "MIT"),
    ("Clés d’accès · Passkeys Directory de 2factorauth", "CC BY 4.0"),
    ("Double authentification · 2FA Directory de 2factorauth", "MIT"),
];

pub(super) fn shortcuts() -> Vec<AnyElement> {
    let mut list = card();
    for (index, (label, keys)) in SHORTCUTS.into_iter().enumerate() {
        list = list.when(index > 0, |list| list.child(divider())).child(
            div()
                .px(px(16.))
                .py(px(10.))
                .gap(px(14.))
                .flex()
                .items_center()
                .child(div().flex_1().min_w_0().font_weight(FontWeight::MEDIUM).child(label))
                .child(
                    div()
                        .flex_none()
                        .px(px(8.))
                        .py(px(2.))
                        .rounded(px(6.))
                        .bg(rgb(subtle_color()))
                        .border_1()
                        .border_color(neutral_tint(BORDER_ALPHA))
                        .text_size(px(12.))
                        .text_color(rgb(secondary_color()))
                        .child(keys),
                ),
        );
    }
    vec![list.into_any_element()]
}

fn soflution_logo() -> Img {
    static LOGO: LazyLock<Arc<Image>> = LazyLock::new(|| {
        Arc::new(Image::from_bytes(ImageFormat::Png, include_bytes!("../../../desktop/ui/soflution-logo.png").to_vec()))
    });
    img(LOGO.clone()).size(px(40.)).flex_none().rounded(px(9.))
}

impl SettingsPage {
    /// `.density-cards`: the two densities, each with a small picture of a list.
    pub(super) fn density_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let current = self.values["density"].as_str().unwrap_or("comfortable").to_string();
        div()
            .p(px(16.))
            .gap(px(12.))
            .flex()
            .children([("comfortable", "Confortable", 7.), ("compact", "Compact", 3.)].into_iter().map(|(value, label, gap)| {
                let active = current == value;
                div()
                    .id(value)
                    .w(px(150.))
                    .p(px(12.))
                    .gap(px(10.))
                    .rounded(px(10.))
                    .border_1()
                    .flex()
                    .flex_col()
                    .map(|choice| {
                        if active {
                            choice.border_color(rgb(accent_color())).bg(rgba_hex(accent_color(), 0.06))
                        } else {
                            choice.border_color(neutral_tint(BORDER_STRONG_ALPHA)).bg(rgb(surface_color()))
                        }
                    })
                    .child(div().flex().flex_col().gap(px(gap)).children((0..3).map(|_| {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .text_size(px(11.))
                            .text_color(rgb(secondary_color()))
                            .child(div().size(px(8.)).rounded_full().bg(neutral_tint(0.22)))
                            .child("Aa")
                    })))
                    .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(label))
                    .on_click(cx.listener(move |this, _, window, cx| this.set("density", json!(value), window, cx)))
            }))
            .into_any_element()
    }

    /// `.zoom-control`: smaller, the size, larger, and back to 100 %.
    pub(super) fn zoom_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let current = self.values["ui_zoom"].as_u64().unwrap_or(100);
        let step = |id: &'static str, sign: &'static str, up: bool| {
            div()
                .id(id)
                .size(px(29.))
                .flex_none()
                .rounded(px(8.))
                .border_1()
                .border_color(neutral_tint(BORDER_STRONG_ALPHA))
                .bg(rgb(surface_color()))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(16.))
                .child(sign)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let now = this.values["ui_zoom"].as_u64().unwrap_or(100);
                    this.set("ui_zoom", json!(logic::zoom_step(now, up)), window, cx);
                }))
        };
        let (smaller, larger) = (step("zoom-out", "−", false), step("zoom-in", "+", true));
        div()
            .px(px(16.))
            .py(px(12.))
            .gap(px(10.))
            .flex()
            .items_center()
            .child(smaller)
            .child(div().w(px(56.)).flex().justify_center().font_weight(FontWeight::MEDIUM).child(format!("{current} %")))
            .child(larger)
            .child(self.armed(small_button("zoom-reset", "Rétablir", ButtonTone::Secondary), current != 100, cx, |this, window, cx| {
                this.set("ui_zoom", json!(100), window, cx);
            }))
            .into_any_element()
    }

    fn check_updates(&mut self, cx: &mut Context<Self>) {
        self.busy = Some("check-update");
        self.problem = None;
        cx.notify();
        let task = cx.background_spawn(async { crate::updater::check() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.busy = None;
                match result {
                    Ok(offer) => {
                        this.update = offer;
                        if this.update.is_none() {
                            this.say("LocalVault est à jour.", cx);
                        }
                    }
                    Err(message) => this.problem = Some(message.into()),
                }
                cx.notify();
            })
        }).detach();
    }

    fn download_update(&mut self, cx: &mut Context<Self>) {
        let Some(offer) = self.update.clone() else { return };
        self.busy = Some("download-update");
        self.problem = None;
        cx.notify();
        let task = cx.background_spawn(async move { crate::updater::download(offer) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.busy = None;
                match result.and_then(crate::updater::Installer::open) {
                    Ok(()) => this.say("Mise à jour prête.", cx),
                    Err(message) => this.problem = Some(message.into()),
                }
                cx.notify();
            })
        }).detach();
    }

    pub(super) fn about_pane(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let hero = div()
            .flex_none()
            .py(px(8.))
            .gap(px(8.))
            .flex()
            .flex_col()
            .items_center()
            .child(
                div()
                    .size(px(56.))
                    .rounded(px(15.))
                    .bg(rgb(accent_color()))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(paths::LOCK, 26., 0xffffff)),
            )
            .child(div().text_size(px(22.)).font_weight(FontWeight::BOLD).child("LocalVault"))
            .child(note(format!("Version {}", crate::display_version())).debug_selector(|| "settings-version".into()))
            .child(note("Gestionnaire de mots de passe avec chiffrement de bout en bout."))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(px(6.))
                    .text_size(px(13.))
                    .child(div().text_color(rgb(secondary_color())).child("Licence de LocalVault"))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(APP_LICENSE)),
            );
        let mut updates = card().p(px(16.)).gap(px(10.));
        if let Some(offer) = &self.update {
            let label = if self.busy == Some("download-update") { "Téléchargement…" } else { "Mettre à jour" };
            updates = updates.child(note(format!("Mise à jour LocalVault {} disponible", offer.version)))
                .child(self.armed(button("download-update", label, ButtonTone::Primary), true, cx, |this, _, cx| {
                    this.download_update(cx);
                }));
        }
        let label = if self.busy == Some("check-update") { "Vérification…" } else { "Rechercher des mises à jour" };
        updates = updates.child(self.armed(button("check-update", label, ButtonTone::Secondary), true, cx, |this, _, cx| {
            this.check_updates(cx);
        }));
        let brand = card()
            .p(px(16.))
            .gap(px(12.))
            .child(
                div().flex().items_center().gap(px(12.)).child(soflution_logo()).child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .flex()
                                .gap(px(4.))
                                .child(div().text_color(rgb(secondary_color())).child("Conçu par"))
                                .child(div().font_weight(FontWeight::SEMIBOLD).child("Soflution")),
                        )
                        .child(note("Structure. Products. Execution.")),
                ),
            )
            .child(div().flex().flex_wrap().gap(px(8.)).children(LINKS.into_iter().enumerate().map(|(index, (label, url))| {
                self.armed(button(("about-link", index), label, ButtonTone::Secondary), true, cx, move |this, window, cx| {
                    this.run(
                        "link",
                        move |engine| engine.run(Command::OpenExternalUrl { url: url.to_string() }),
                        |this, answer, _, _| {
                            if let Err(message) = answer {
                                this.problem = Some(message.into());
                            }
                        },
                        window,
                        cx,
                    );
                })
            })));
        let mut credits = card();
        for (index, (resource, license)) in CREDITS.into_iter().enumerate() {
            credits = credits
                .when(index > 0, |credits| credits.child(divider()))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .px(px(16.))
                        .py(px(10.))
                        .text_size(px(13.))
                        .child(div().min_w_0().child(resource))
                        .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).child(license)),
                );
        }
        vec![
            hero.into_any_element(),
            updates.into_any_element(),
            brand.into_any_element(),
            heading("Licences des ressources tierces").into_any_element(),
            credits.into_any_element(),
        ]
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn about_license_matches_repository() {
        let license = include_str!("../../../../LICENSE");
        let title = license.lines().find_map(|line| line.strip_prefix("# ")).unwrap();
        assert_eq!(super::APP_LICENSE, title.replace(" License ", " "));
    }
}
