//! Two views of an entry's detail, as the shipped app draws them: a secret in large type, one
//! character per cell, and the QR code that lets a phone join a Wi-Fi network.

use vault_desktop_engine::Command;

use super::*;

/// A secret shown in large type over the screen.
pub(super) struct LargeType {
    label: SharedString,
    text: Zeroizing<String>,
}

/// The QR code of the selected Wi-Fi entry.
pub(super) enum WifiQr {
    /// Waiting for the person to ask for it (the setting "always show" is off).
    Hidden,
    Loading,
    Ready(Arc<Image>),
    Failed,
}

/// What a phone needs to join the network of a Wi-Fi entry.
pub(super) struct WifiNetwork {
    pub ssid: String,
    pub password: Zeroizing<String>,
    pub security: String,
}

/// Reads the network out of a Wi-Fi entry the way the shipped app does: the field named after
/// the SSID (else the title), the first password field that is not the router's own, and the
/// security field (else WPA). `None` for another kind, or a network without a name.
pub(super) fn wifi_network(item: &Item) -> Option<WifiNetwork> {
    if item.kind != ItemKind::Wifi {
        return None;
    }
    network_of(&item.title, &item.password, &item.custom_fields)
}

fn network_of(title: &str, password: &Zeroizing<String>, fields: &[vault_core::CustomField]) -> Option<WifiNetwork> {
    let named = |field: &&vault_core::CustomField, words: &[&str]| {
        let name = field.name.to_lowercase();
        words.iter().any(|word| name.contains(word))
    };
    let ssid_field = fields.iter().find(|field| named(field, &["ssid", "réseau", "reseau"]));
    let password_field = fields.iter().find(|field| {
        field.kind == "password" && !named(field, &["admin", "clé api", "cle api", "api key", "jeton", "token"])
    });
    let security_field = fields.iter().find(|field| named(field, &["sécurit", "securit"]));
    let ssid = ssid_field.map_or(title, |field| field.value.as_str()).trim().to_string();
    if ssid.is_empty() {
        return None;
    }
    Some(WifiNetwork {
        ssid,
        password: password_field.map_or_else(|| password.clone(), |field| field.value.clone()),
        security: security_field.map_or_else(|| "WPA".to_string(), |field| field.value.to_string()),
    })
}

/// `.lt-letter`, `.lt-digit`, `.lt-symbol`: white letters, blue digits, amber symbols.
fn cell_colour(character: char) -> u32 {
    if character.is_ascii_digit() {
        0x60a5fa
    } else if character.is_ascii_alphabetic() {
        0xffffff
    } else {
        0xfbbf24
    }
}

impl MainScreen {
    /// Tells the backend the large type is on screen, so that it keeps the computer awake when
    /// the setting asks for it. A failure changes nothing for the person, as in the shipped app.
    fn tell_large_type(&self, active: bool, cx: &mut Context<Self>) {
        let Some(engine) = self.engine.clone() else {
            return;
        };
        cx.background_spawn(async move { engine.run(Command::SetLargeTypeActive { active }).is_ok() }).detach();
    }

    pub(super) fn open_large_type(&mut self, label: SharedString, text: Zeroizing<String>, cx: &mut Context<Self>) {
        if text.is_empty() {
            return;
        }
        self.large_type = Some(LargeType { label, text });
        self.tell_large_type(true, cx);
        cx.notify();
    }

    /// Closes the large type; `false` when it was not open.
    pub(super) fn close_large_type(&mut self, cx: &mut Context<Self>) -> bool {
        if self.large_type.take().is_none() {
            return false;
        }
        self.tell_large_type(false, cx);
        cx.notify();
        true
    }

    /// `drawLargeTypeOverlay()`: a dark card, one cell per character with its position under it.
    pub(super) fn large_type_layer(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let shown = self.large_type.as_ref()?;
        let mut cells = div().flex().flex_wrap().justify_center().gap(px(8.)).py(px(10.)).px(px(4.));
        for (index, character) in shown.text.chars().enumerate() {
            let glyph = if character == ' ' { '␣' } else { character };
            cells = cells.child(
                div()
                    .min_w(px(44.))
                    .pt(px(10.))
                    .px(px(8.))
                    .pb(px(6.))
                    .rounded(px(10.))
                    .bg(rgba_hex(0xffffff, 0.07))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(28.))
                            .font_weight(FontWeight::BOLD)
                            .line_height(relative(1.1))
                            .text_color(rgb(cell_colour(character)))
                            .child(glyph.to_string()),
                    )
                    .child(div().text_size(px(10.5)).text_color(rgba_hex(0xf8fafc, 0.45)).child((index + 1).to_string())),
            );
        }
        let legend = if Settings::load().keep_awake_large_type {
            "Lettres en blanc · chiffres en bleu · symboles en ambre · Mac maintenu actif."
        } else {
            "Lettres en blanc · chiffres en bleu · symboles en ambre · Échap pour fermer."
        };
        Some(
            div()
                .id("large-type")
                .absolute()
                .inset_0()
                .occlude()
                .p(px(28.))
                .bg(rgba_hex(0x0f172a, 0.86))
                .flex()
                .items_center()
                .justify_center()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.close_large_type(cx);
                }))
                .child(
                    div()
                        .id("large-type-card")
                        .w_full()
                        .max_w(px(820.))
                        .pt(px(24.))
                        .px(px(28.))
                        .pb(px(26.))
                        .flex()
                        .flex_col()
                        .gap(px(18.))
                        .rounded(px(20.))
                        .bg(rgb(0x14171f))
                        .border_1()
                        .border_color(rgba_hex(0xffffff, 0.14))
                        .shadow(shadow(28., 80., 0.55))
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(12.))
                                .child(
                                    div()
                                        .text_size(px(15.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgba_hex(0xf8fafc, 0.82))
                                        .child(shown.label.clone()),
                                )
                                .child(icon_button("large-type-close", paths::CLOSE, 16., 0xf8fafc).on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.close_large_type(cx);
                                    },
                                ))),
                        )
                        .child(cells)
                        .child(div().text_center().text_size(px(12.5)).text_color(rgba_hex(0xf8fafc, 0.6)).child(legend)),
                ),
        )
    }

    /// Called when another entry is shown: forgets the code of the previous one, and draws the
    /// new one at once when the settings say so.
    pub(super) fn refresh_wifi_qr(&mut self, cx: &mut Context<Self>) {
        self.wifi_qr = WifiQr::Hidden;
        let is_network = self.detail.as_ref().is_some_and(|item| !item.deleted && wifi_network(item).is_some());
        if is_network && Settings::load().always_show_wifi_qr {
            self.load_wifi_qr(cx);
        }
    }

    fn load_wifi_qr(&mut self, cx: &mut Context<Self>) {
        let Some((item_id, network)) = self.detail.as_ref().and_then(|item| Some((item.id, wifi_network(item)?))) else {
            return;
        };
        let Some(engine) = self.item_engine(item_id) else {
            self.wifi_qr = WifiQr::Failed;
            return cx.notify();
        };
        self.wifi_qr = WifiQr::Loading;
        cx.notify();
        let drawing = cx.background_spawn(async move {
            let answer = engine.run(Command::WifiQr {
                ssid: network.ssid.clone(),
                password: network.password.to_string(),
                security: network.security.clone(),
            })?;
            answer["svg"].as_str().map(str::to_string).ok_or_else(|| "code QR absent de la réponse".to_string())
        });
        cx.spawn(async move |this, cx| {
            let drawn = drawing.await;
            this.update(cx, |this, cx| {
                // The person may have moved to another entry meanwhile.
                if this.selected != Some(item_id) {
                    return;
                }
                this.wifi_qr = match drawn {
                    Ok(svg) => WifiQr::Ready(Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()))),
                    Err(_) => WifiQr::Failed,
                };
                cx.notify();
            })
        })
        .detach();
    }

    /// `.wifi-qr-card`: the code a phone scans to join the network, or the button that asks for it.
    pub(super) fn wifi_qr_card(&self, item: &Item, cx: &mut Context<Self>) -> Option<Div> {
        let network = wifi_network(item)?;
        let card = card_shell()
            .py(px(14.))
            .px(px(16.))
            .gap(px(12.))
            .items_center()
            .child(div().w_full().child(row_label(format!("Code QR Wi-Fi · {}", network.ssid))));
        Some(match &self.wifi_qr {
            WifiQr::Hidden => card.child(
                small_button("wifi-qr-show", "Afficher le code QR Wi-Fi", ButtonTone::Secondary)
                    .on_click(cx.listener(|this, _, _, cx| this.load_wifi_qr(cx))),
            ),
            WifiQr::Loading => card.child(div().size(px(220.))),
            WifiQr::Ready(image) => {
                card.child(div().p(px(10.)).rounded(px(12.)).bg(rgb(0xffffff)).child(img(image.clone()).size(px(220.))))
            }
            WifiQr::Failed => card.child(
                div().text_size(px(12.5)).text_color(rgb(secondary_color())).child("Impossible de générer le code QR Wi-Fi."),
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::network_of;
    use vault_core::CustomField;
    use zeroize::Zeroizing;

    fn field(name: &str, value: &str, kind: &str) -> CustomField {
        CustomField { name: name.into(), value: Zeroizing::new(value.into()), kind: kind.into(), section: String::new() }
    }

    #[test]
    fn a_wifi_entry_gives_its_network_and_not_the_password_of_the_router() {
        let own = Zeroizing::new("de-la-fiche".to_string());
        let mut fields = vec![
            field("Mot de passe admin", "routeur", "password"),
            field("Mot de passe Wi-Fi", "maison-1234", "password"),
            field("Sécurité", "WPA2", "text"),
        ];
        let network = network_of("Box du salon", &own, &fields).expect("a named network");
        assert_eq!(network.ssid, "Box du salon", "without an SSID field the title names the network");
        assert_eq!(network.password.as_str(), "maison-1234");
        assert_eq!(network.security, "WPA2");

        fields.push(field("Nom du réseau (SSID)", " Maison ", "text"));
        assert_eq!(network_of("Box du salon", &own, &fields).expect("a named network").ssid, "Maison");

        let bare = network_of("Invités", &own, &[]).expect("a named network");
        assert_eq!((bare.password.as_str(), bare.security.as_str()), ("de-la-fiche", "WPA"));
        assert!(network_of("  ", &own, &[]).is_none(), "a network without a name has no code");
    }
}
