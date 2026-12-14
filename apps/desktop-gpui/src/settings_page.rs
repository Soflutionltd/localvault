//! The settings of the app, in the panes of the shipped app's `drawSettings()`. Each change is
//! saved at once through the backend, on the settings as they are on disk at that moment.

use std::sync::{Arc, Mutex};

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};
use vault_desktop_engine::Command;

use crate::engine::Engine;
use crate::settings::Settings;
use crate::ui::{
    ACCENT, BG_SURFACE, BG_WINDOW, BORDER_ALPHA, DANGER, FONT_SANS, HOVER_ALPHA, ACTIVE_ALPHA, INK,
    INK_SECONDARY, INK_TERTIARY, black, icon, paths, shadow,
};

pub enum SettingsEvent {
    /// The person leaves the settings.
    Close,
    /// A change was saved: what the window reads from the settings may have moved.
    Saved,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pane {
    General,
    Security,
    Privacy,
    Autofill,
    Labs,
}

/// The panes this window has, in the order and under the names of the shipped app.
const PANES: [(Pane, &str, &str, u32); 5] = [
    (Pane::General, "Général", paths::SETTINGS, 0x0a84ff),
    (Pane::Security, "Sécurité", paths::LOCK, 0xf59e0b),
    (Pane::Privacy, "Confidentialité", paths::SHIELD, 0x34c759),
    (Pane::Autofill, "Remplissage automatique", paths::FILTER_LIST, 0xff9500),
    (Pane::Labs, "Ateliers", paths::CODE, 0xaf52de),
];

/// One value a list of choices can save.
#[derive(Clone, Copy)]
enum Pick {
    Text(&'static str),
    Number(u64),
}

impl Pick {
    fn value(self) -> Value {
        match self {
            Pick::Text(text) => json!(text),
            Pick::Number(number) => json!(number),
        }
    }
}

enum Choices {
    Fixed(&'static [(Pick, &'static str)]),
    /// "Suggest a vault", then the vaults of the open account.
    Vaults,
}

enum Row {
    Toggle { key: &'static str, title: &'static str, detail: &'static str },
    Choice { key: &'static str, label: &'static str, choices: Choices },
}

struct Section {
    title: Option<&'static str>,
    note: Option<&'static str>,
    rows: Vec<Row>,
}

fn toggle(key: &'static str, title: &'static str, detail: &'static str) -> Row {
    Row::Toggle { key, title, detail }
}

fn choice(key: &'static str, label: &'static str, choices: &'static [(Pick, &'static str)]) -> Row {
    Row::Choice { key, label, choices: Choices::Fixed(choices) }
}

fn sections(pane: Pane) -> Vec<Section> {
    use Pick::{Number, Text};
    match pane {
        Pane::General => vec![
            Section {
                title: None,
                note: None,
                rows: vec![
                    toggle(
                        "markdown_notes",
                        "Mettre en forme les notes sécurisées avec Markdown",
                        "Affiche les titres, listes, liens et blocs de code dans les remarques et notes sécurisées.",
                    ),
                    toggle(
                        "prefill_username_opt_in",
                        "Préremplir le nom d'utilisateur lors de la création d'un nouvel élément",
                        "Cela préremplira le champ du nom d'utilisateur avec l'un des noms d'utilisateur les plus couramment utilisés (désactivé par défaut).",
                    ),
                    toggle(
                        "warn_unfillable_login",
                        "Avertir lors de l'enregistrement d'un identifiant qui ne peut pas être rempli automatiquement",
                        "",
                    ),
                ],
            },
            Section {
                title: Some("Par défaut"),
                note: None,
                rows: vec![
                    Row::Choice {
                        key: "default_save_vault",
                        label: "Enregistrer les nouveaux éléments dans :",
                        choices: Choices::Vaults,
                    },
                    choice(
                        "default_view",
                        "Ouvrir LocalVault aux :",
                        &[(Text("all"), "Tous les éléments"), (Text("favorites"), "Favoris"), (Text("personal"), "Personnel")],
                    ),
                ],
            },
        ],
        Pane::Security => vec![
            Section {
                title: Some("Déverrouiller"),
                note: Some("Ces paramètres s'appliquent uniquement à cet appareil et à toutes les extensions de navigateur connectées."),
                rows: vec![
                    toggle("unlock_with_mac_password", "Déverrouiller l'application avec le mot de passe Mac", ""),
                    choice(
                        "unlock_with_device",
                        "Déverrouiller avec l'appareil :",
                        &[(Text("always"), "Toujours"), (Text("after_master"), "Après le mot de passe"), (Text("never"), "Jamais")],
                    ),
                    choice(
                        "require_master_password_days",
                        "Exiger le mot de passe :",
                        &[
                            (Number(0), "Jamais"),
                            (Number(1), "Chaque jour"),
                            (Number(7), "Toutes les semaines"),
                            (Number(14), "Toutes les 2 semaines"),
                            (Number(30), "Tous les mois"),
                        ],
                    ),
                ],
            },
            Section {
                title: Some("Verrouillage auto"),
                note: None,
                rows: vec![
                    toggle("lock_on_sleep_or_screen_lock", "Verrouiller lorsque l'appareil se verrouille ou se met en veille", ""),
                    choice(
                        "auto_lock_minutes",
                        "Verrouiller après que l'appareil soit resté inactif pendant :",
                        &[
                            (Number(0), "Jamais"),
                            (Number(1), "1 minute"),
                            (Number(2), "2 minutes"),
                            (Number(5), "5 minutes"),
                            (Number(10), "10 minutes"),
                            (Number(15), "15 minutes"),
                            (Number(30), "30 minutes"),
                            (Number(60), "1 heure"),
                            (Number(240), "4 heures"),
                        ],
                    ),
                ],
            },
            Section {
                title: Some("Presse-papiers"),
                note: None,
                rows: vec![
                    toggle(
                        "clipboard_clear_enabled",
                        "Supprimer les informations copiées et les mots de passe à usage unique",
                        "",
                    ),
                    choice(
                        "clipboard_clear_seconds",
                        "Supprimer après :",
                        &[
                            (Number(30), "30 secondes"),
                            (Number(60), "60 secondes"),
                            (Number(90), "90 secondes"),
                            (Number(180), "3 minutes"),
                        ],
                    ),
                    toggle("use_universal_clipboard", "Utiliser le presse-papiers universel pour copier vers d'autres appareils", ""),
                ],
            },
            Section {
                title: Some("Champs masqués"),
                note: None,
                rows: vec![
                    toggle("keep_awake_large_type", "Maintenir l'appareil actif pour les gros caractères", ""),
                    toggle(
                        "always_reveal_passwords",
                        "Toujours afficher les mots de passe et tous les numéros complets de cartes de crédit",
                        "",
                    ),
                    toggle("hold_option_to_reveal", "Maintenez la touche Option pour activer/désactiver les champs révélés", ""),
                    toggle("always_show_wifi_qr", "Toujours afficher les codes QR Wi-Fi", ""),
                ],
            },
            Section {
                title: Some("Agents IA (MCP)"),
                note: None,
                rows: vec![toggle("mcp_confirm_sensitive", "Confirmer les actions sensibles des agents avec Touch ID", "")],
            },
        ],
        Pane::Privacy => vec![
            Section {
                title: Some("Confidentialité locale"),
                note: None,
                rows: vec![
                    toggle(
                        "show_website_icons",
                        "Afficher les logos de marques et initiales des sites web",
                        "Affiche localement les logos des services reconnus (Microsoft, Google, Instagram, Cloudflare…) et des initiales colorées pour les autres, sans aucune requête réseau externe.",
                    ),
                    toggle(
                        "check_password_health",
                        "Analyser localement la robustesse des mots de passe",
                        "Évalue l'entropie et la longueur des mots de passe directement sur cet appareil.",
                    ),
                    toggle(
                        "privacy_mask_subtitles",
                        "Masquer les noms d'utilisateur dans la liste d'éléments",
                        "Remplace les adresses e-mail et identifiants par des puces dans la colonne de gauche.",
                    ),
                ],
            },
            Section {
                title: Some("Alertes sécurité & annuaire 2FA (opt-in)"),
                note: Some("Par défaut, LocalVault fonctionne 100 % hors ligne grâce à l'annuaire 2FA Directory embarqué. Les options ci-dessous sont désactivées par défaut et respectent la vie privée."),
                rows: vec![
                    toggle(
                        "hibp_breach_check_enabled",
                        "Autoriser la vérification des fuites de mots de passe (Have I Been Pwned)",
                        "Utilise le protocole anonyme k-anonymity : seuls les 5 premiers caractères d'une empreinte SHA-1 locale sont envoyés. Aucun mot de passe, site ni e-mail ne quitte cet appareil.",
                    ),
                    toggle(
                        "tfa_directory_auto_refresh",
                        "Actualiser automatiquement l'annuaire 2FA Directory chaque semaine",
                        "Télécharge uniquement la liste publique des sites compatibles 2FA (sans jamais envoyer vos sites) pour détecter dès qu'un service ajoute la double authentification.",
                    ),
                ],
            },
        ],
        Pane::Autofill => vec![Section {
            title: Some("Remplissage automatique dans le navigateur"),
            note: None,
            rows: vec![
                toggle(
                    "autofill_suggest_inline",
                    "Afficher les suggestions de remplissage dans les formulaires",
                    "Affiche le menu LocalVault dans les champs d'identifiant et de mot de passe des pages web.",
                ),
                toggle(
                    "autofill_prompt_save",
                    "Proposer d'enregistrer les nouveaux identifiants",
                    "Affiche une bannière pour sauvegarder un nouvel identifiant ou un mot de passe modifié.",
                ),
                toggle(
                    "autofill_copy_totp",
                    "Copier automatiquement le code 2FA (TOTP) après le remplissage",
                    "Place le code à 6 chiffres dans le presse-papiers ou le remplit automatiquement dès qu'un champ 2FA apparaît.",
                ),
                toggle(
                    "autofill_auto_submit",
                    "Soumettre automatiquement les formulaires de connexion",
                    "Valide le formulaire immédiatement après le remplissage quand un seul compte correspond.",
                ),
            ],
        }],
        Pane::Labs => vec![Section {
            title: Some("Fonctionnalités expérimentales"),
            note: Some("Activez ou désactivez les nouveautés locales en cours de déploiement dans l'application et l'extension navigateur."),
            rows: vec![
                toggle(
                    "labs_qr_2fa_detect",
                    "Détection automatique des codes QR 2FA dans le navigateur",
                    "Repère les codes QR d'authentification à deux facteurs sur les pages web et propose de les lier en un clic.",
                ),
                toggle(
                    "labs_recovery_codes_detect",
                    "Capture automatique des codes de secours 2FA",
                    "Détecte les pages de codes de récupération et propose de les enregistrer dans l'élément associé.",
                ),
                toggle(
                    "labs_lan_auto_sync",
                    "Synchronisation P2P Wi-Fi automatique entre appareils jumelés",
                    "Synchronise les modifications chiffrées sur le réseau local dès que deux appareils jumelés se voient.",
                ),
            ],
        }],
    }
}

/// The settings with one of them changed. A name the settings do not have, or a value of
/// another kind than the one it replaces, is refused: nothing unknown is ever written.
pub fn changed(mut current: Value, key: &str, value: Value) -> Result<Settings, String> {
    let fields = current.as_object_mut().ok_or("réglages illisibles")?;
    let old = fields.get(key).ok_or_else(|| format!("réglage inconnu : {key}"))?;
    if std::mem::discriminant(old) != std::mem::discriminant(&value) {
        return Err(format!("valeur refusée pour le réglage {key}"));
    }
    fields.insert(key.to_string(), value);
    serde_json::from_value(current).map_err(|err| format!("réglages illisibles : {err}"))
}

pub struct SettingsPage {
    engine: Option<Engine>,
    /// The settings as last read or saved.
    values: Value,
    /// The vaults a new entry can be saved in by default: their identifier and their name.
    vaults: Vec<(String, SharedString)>,
    pane: Pane,
    /// The list of choices that is unfolded, by the name of its setting.
    open: Option<&'static str>,
    problem: Option<SharedString>,
    focus: FocusHandle,
    /// Held from the reading of the settings to their writing, so two changes made one after
    /// the other never save over each other.
    saving: Arc<Mutex<()>>,
}

impl EventEmitter<SettingsEvent> for SettingsPage {}

impl SettingsPage {
    pub fn new(engine: Option<Engine>, vaults: Vec<(String, SharedString)>, cx: &mut Context<Self>) -> Self {
        Self {
            engine,
            values: json!(Settings::load().normalized()),
            vaults,
            pane: Pane::General,
            open: None,
            problem: None,
            focus: cx.focus_handle(),
            saving: Arc::default(),
        }
    }

    /// Gives the keyboard to the settings.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }

    pub fn show(&mut self, pane: Pane, cx: &mut Context<Self>) {
        self.pane = pane;
        self.open = None;
        cx.notify();
    }

    /// Saves one setting through the backend, off the window's thread, on the settings as the
    /// disk holds them now. The page shows the new value once it is saved.
    fn set(&mut self, key: &'static str, value: Value, cx: &mut Context<Self>) {
        self.open = None;
        let Some(engine) = self.engine.clone() else {
            self.problem = Some("Les réglages ne peuvent pas être enregistrés : le moteur n'est pas démarré.".into());
            cx.notify();
            return;
        };
        let turn = self.saving.clone();
        let saving = cx.background_spawn(async move {
            let _turn = turn.lock().unwrap_or_else(|err| err.into_inner());
            let current = engine.run(Command::GetSettings)?;
            let settings = changed(current, key, value)?;
            engine.run(Command::SaveSettings { settings })
        });
        cx.spawn(async move |this, cx| {
            let saved = saving.await;
            this.update(cx, |this, cx| {
                match saved {
                    Ok(values) => {
                        this.values = values;
                        this.problem = None;
                        cx.emit(SettingsEvent::Saved);
                    }
                    Err(message) => this.problem = Some(format!("Réglage non enregistré : {message}").into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn choices(&self, choices: &Choices) -> Vec<(Value, SharedString)> {
        match choices {
            Choices::Fixed(fixed) => fixed.iter().map(|(pick, label)| (pick.value(), SharedString::from(*label))).collect(),
            Choices::Vaults => std::iter::once((json!("suggest"), SharedString::from("Suggérer un coffre")))
                .chain(self.vaults.iter().map(|(id, name)| (json!(id), name.clone())))
                .collect(),
        }
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(232.))
            .flex_none()
            .h_full()
            .pt(px(46.))
            .px(px(10.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                div()
                    .id("settings-back")
                    .h(px(34.))
                    .px(px(9.))
                    .mb(px(8.))
                    .gap(px(8.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .hover(|style| style.bg(black(HOVER_ALPHA)))
                    .child(icon(paths::ARROW_LEFT, 16., INK_SECONDARY))
                    .child("Réglages")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::Close))),
            )
            .children(PANES.iter().enumerate().map(|(index, (pane, label, path, tint))| {
                let (pane, active) = (*pane, self.pane == *pane);
                div()
                    .id(("settings-pane", index))
                    .h(px(34.))
                    .px(px(9.))
                    .gap(px(9.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .text_size(px(13.5))
                    .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                    .map(|row| if active { row.bg(black(ACTIVE_ALPHA)) } else { row.hover(|style| style.bg(black(HOVER_ALPHA))) })
                    .child(
                        div()
                            .size(px(22.))
                            .flex_none()
                            .rounded(px(6.))
                            .bg(rgb(*tint))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(path, 13., 0xffffff)),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(*label))
                    .on_click(cx.listener(move |this, _, _, cx| this.show(pane, cx)))
            }))
    }

    fn toggle_row(&self, key: &'static str, title: &'static str, detail: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let on = self.values[key].as_bool().unwrap_or(false);
        div()
            .id(key)
            .px(px(16.))
            .py(px(11.))
            .gap(px(14.))
            .flex()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().font_weight(FontWeight::MEDIUM).child(title))
                    .when(!detail.is_empty(), |text| {
                        text.child(div().text_size(px(12.5)).text_color(rgb(INK_SECONDARY)).child(detail))
                    }),
            )
            .child(
                div()
                    .w(px(38.))
                    .h(px(22.))
                    .flex_none()
                    .rounded(px(11.))
                    .p(px(2.))
                    .flex()
                    .bg(if on { rgb(0x34c759).into() } else { black(0.16) })
                    .when(on, |track| track.justify_end())
                    .child(div().size(px(18.)).rounded(px(9.)).bg(rgb(0xffffff)).shadow(shadow(1., 2., 0.18))),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.set(key, json!(!on), cx)))
            .into_any_element()
    }

    fn choice_row(&self, key: &'static str, label: &'static str, choices: &Choices, cx: &mut Context<Self>) -> AnyElement {
        let options = self.choices(choices);
        let current = &self.values[key];
        let shown = options.iter().find(|(value, _)| value == current).map(|(_, label)| label.clone());
        let unfolded = self.open == Some(key);
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .id(key)
                    .px(px(16.))
                    .py(px(9.))
                    .gap(px(14.))
                    .flex()
                    .items_center()
                    .child(div().flex_1().min_w_0().font_weight(FontWeight::MEDIUM).child(label))
                    .child(
                        div()
                            .h(px(29.))
                            .pl(px(11.))
                            .pr(px(8.))
                            .gap(px(6.))
                            .flex_none()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(black(BORDER_ALPHA))
                            .bg(rgb(BG_SURFACE))
                            .flex()
                            .items_center()
                            .text_size(px(13.))
                            // A value no choice stands for (a vault that is gone) is said, not hidden.
                            .child(shown.unwrap_or_else(|| "Autre valeur".into()))
                            .child(icon(paths::CHEVRON_DOWN, 13., INK_TERTIARY)),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open = if this.open == Some(key) { None } else { Some(key) };
                        cx.notify();
                    })),
            )
            .when(unfolded, |row| {
                row.child(div().px(px(10.)).pb(px(8.)).flex().flex_col().children(options.into_iter().enumerate().map(
                    |(index, (value, label))| {
                        let chosen = &value == current;
                        div()
                            .id((key, index))
                            .h(px(30.))
                            .px(px(8.))
                            .gap(px(8.))
                            .rounded(px(7.))
                            .flex()
                            .items_center()
                            .text_size(px(13.))
                            .hover(|style| style.bg(black(HOVER_ALPHA)))
                            .child(div().size(px(15.)).flex_none().when(chosen, |slot| slot.child(icon(paths::CHECK, 15., ACCENT))))
                            .child(label)
                            .on_click(cx.listener(move |this, _, _, cx| this.set(key, value.clone(), cx)))
                    },
                )))
            })
            .into_any_element()
    }
}

impl Render for SettingsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = PANES.iter().find(|(pane, ..)| *pane == self.pane).map_or("", |(_, label, ..)| *label);
        let mut content = div()
            .w_full()
            .max_w(px(680.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(div().text_size(px(22.)).font_weight(FontWeight::BOLD).mb(px(6.)).child(title))
            .when_some(self.problem.clone(), |column, problem| {
                column.child(div().text_size(px(13.)).text_color(rgb(DANGER)).child(problem))
            });
        for section in sections(self.pane) {
            if let Some(title) = section.title {
                content = content.child(div().mt(px(10.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(INK_SECONDARY)).child(title));
            }
            if let Some(note) = section.note {
                content = content.child(div().text_size(px(12.5)).text_color(rgb(INK_SECONDARY)).child(note));
            }
            let mut card = div()
                .flex_none()
                .flex()
                .flex_col()
                .rounded(px(12.))
                .bg(rgb(BG_SURFACE))
                .border_1()
                .border_color(black(BORDER_ALPHA));
            for (index, row) in section.rows.iter().enumerate() {
                if index > 0 {
                    card = card.child(div().mx(px(16.)).h(px(1.)).bg(black(BORDER_ALPHA)));
                }
                card = card.child(match row {
                    Row::Toggle { key, title, detail } => self.toggle_row(key, title, detail, cx),
                    Row::Choice { key, label, choices } => self.choice_row(key, label, choices, cx),
                });
            }
            content = content.child(card);
        }
        div()
            .size_full()
            .flex()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.emit(SettingsEvent::Close);
                }
            }))
            .font_family(FONT_SANS)
            .bg(rgb(BG_WINDOW))
            .text_color(rgb(INK))
            // A click here is not a click outside a menu of the screen underneath.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(self.sidebar(cx))
            .child(
                div()
                    .id("settings-content")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_y_scroll()
                    .pt(px(46.))
                    .pb(px(40.))
                    .px(px(28.))
                    .child(content),
            )
    }
}

#[cfg(test)]
mod tests {
    // Named one by one: the interface kit exports a `test` attribute of its own.
    use super::{Choices, PANES, Row, Settings, changed, sections};
    use serde_json::json;

    #[test]
    fn every_row_names_a_setting_of_the_kind_it_saves() {
        let defaults = json!(Settings::default());
        for (pane, ..) in PANES {
            for row in sections(pane).iter().flat_map(|section| &section.rows) {
                match row {
                    Row::Toggle { key, .. } => assert!(defaults[*key].is_boolean(), "{key} is not a switch"),
                    Row::Choice { key, choices: Choices::Fixed(fixed), .. } => {
                        assert!(!defaults[*key].is_null(), "{key} is not a setting");
                        // The value a new install starts with is one of the choices offered.
                        assert!(fixed.iter().any(|(pick, _)| pick.value() == defaults[*key]), "{key} starts outside its choices");
                        for (pick, _) in *fixed {
                            changed(defaults.clone(), key, pick.value()).unwrap();
                        }
                    }
                    Row::Choice { key, choices: Choices::Vaults, .. } => assert_eq!(defaults[*key], "suggest"),
                }
            }
        }
    }

    #[test]
    fn a_change_touches_one_setting_and_refuses_what_the_settings_do_not_have() {
        let defaults = json!(Settings::default());
        let next = json!(changed(defaults.clone(), "auto_lock_minutes", json!(5)).unwrap());
        assert_eq!(next["auto_lock_minutes"], 5);
        let mut back = next.clone();
        back["auto_lock_minutes"] = defaults["auto_lock_minutes"].clone();
        assert_eq!(back, defaults);
        assert!(changed(defaults.clone(), "no_such_setting", json!(true)).is_err());
        assert!(changed(defaults, "auto_lock_minutes", json!("5")).is_err());
    }
}
