//! The settings of the app, in the panes of the shipped app's `drawSettingsModal()`. Each change
//! is saved at once through the backend, on the settings as they are on disk at that moment.
//! The panes that only list switches and choices are described as data below; the others are
//! drawn by the modules of this folder.

mod about;
mod agents;
pub(crate) mod activity;
mod account;
mod backup;
mod browser;
mod mcp;
mod projects;
pub mod logic;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};
use vault_desktop_engine::Command;

use crate::center::{Center, CenterEvent};
use crate::editor::bare_input;
use crate::engine::Engine;
use crate::settings::Settings;
use crate::ui::{
    accent_color, ACTIVE_ALPHA, surface_color, subtle_color, window_color, BORDER_ALPHA, BORDER_STRONG_ALPHA, ButtonTone,
    danger_color, FONT_MONO, FONT_SANS, HOVER_ALPHA, ink_color, secondary_color, tertiary_color, neutral_tint, icon, icon_button, paths,
    rgba_hex, settings_card as card, shadow, small_button,
};
use logic::{AccountState, ExportFormat, Exported};

pub enum SettingsEvent {
    /// The person leaves the settings.
    Close,
    /// A change was saved: what the window reads from the settings may have moved.
    Saved,
    RefreshWatchtower,
    WatchOff(&'static str),
    VaultsChanged,
    ShowVault(uuid::Uuid),
}

/// The account the window has open: the settings of an account (its password, its backup…)
/// are those of this one.
#[derive(Clone)]
pub struct OpenAccount {
    pub id: String,
    pub name: SharedString,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pane {
    Account,
    Organisation,
    General,
    Backup,
    Appearance,
    Security,
    Privacy,
    Browser,
    Autofill,
    Shortcuts,
    Developer,
    Labs,
    Advanced,
    About,
}

/// The icons of the sidebar this window's shared set does not have, from the web build's `ICONS`.
mod glyphs {
    pub const USER: &str = "M12 12a4 4 0 1 0 0-8 4 4 0 0 0 0 8Zm-7 8a7 7 0 0 1 14 0";
    pub const PALETTE: &str = "M12 3a9 9 0 0 0 0 18h1.5a2.5 2.5 0 0 0 0-5H12a2 2 0 0 1 0-4h4a5 5 0 0 0 5-5 4 4 0 0 0-4-4h-5Z";
    pub const GLOBE: &str = "M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20ZM2 12h20M12 2a15 15 0 0 1 4 10 15 15 0 0 1-4 10 15 15 0 0 1-4-10 15 15 0 0 1 4-10Z";
    pub const KEYBOARD: &str = "M3 7a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7Zm4 3h.01M11 10h.01M15 10h.01M7 14h10";
    pub const SLIDERS: &str = "M4 7h16M4 17h16M9 4v6M15 14v6";
    pub const INFO: &str = "M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20Zm0-10v5m0-8h.01";
    pub const PRIVACY: &str = "M12 3 5 6v6c0 4.6 3 8.1 7 9.5 4-1.4 7-4.9 7-9.5V6l-7-3Zm0 5v4m0 3h.01";
    pub const AUTOFILL: &str = "M4 6h16a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2Zm4 6h.01M12 12h.01M16 12h.01";
    pub const FLASK: &str = "M9 3h6m-5 0v5.5L5.2 17.7A2 2 0 0 0 7 20.5h10a2 2 0 0 0 1.8-2.8L14 8.5V3M8.5 14h7";
}

struct PaneEntry {
    pane: Pane,
    label: &'static str,
    path: &'static str,
    tint: u32,
    /// Only shown while an account is open: it changes that account.
    needs_account: bool,
    /// A line is drawn above it in the sidebar.
    separated: bool,
}

const fn entry(pane: Pane, label: &'static str, path: &'static str, tint: u32) -> PaneEntry {
    PaneEntry { pane, label, path, tint, needs_account: false, separated: false }
}

/// The panes this window has, in the order, under the names and in the tints of the shipped app.
const PANES: [PaneEntry; 14] = [
    PaneEntry { needs_account: true, ..entry(Pane::Account, "Mon compte", glyphs::USER, 0x0ea5e9) },
    PaneEntry { needs_account: true, ..entry(Pane::Organisation, "Organisation", paths::USERS, 0x9254de) },
    entry(Pane::General, "Général", paths::SETTINGS, 0x3b82f6),
    PaneEntry { needs_account: true, ..entry(Pane::Backup, "Sauvegarde", paths::SHIELD, 0x22c55e) },
    entry(Pane::Appearance, "Apparence", glyphs::PALETTE, 0xec4899),
    entry(Pane::Security, "Sécurité", paths::LOCK, 0xf59e0b),
    entry(Pane::Privacy, "Confidentialité", glyphs::PRIVACY, 0x22c55e),
    entry(Pane::Browser, "Navigateur", glyphs::GLOBE, 0x6b7280),
    entry(Pane::Autofill, "Remplissage automatique", glyphs::AUTOFILL, 0xf97316),
    entry(Pane::Shortcuts, "Raccourcis clavier", glyphs::KEYBOARD, 0x475569),
    entry(Pane::Developer, "Développeur", paths::CODE, 0x10b981),
    PaneEntry { separated: true, ..entry(Pane::Labs, "Ateliers", glyphs::FLASK, 0x8b5cf6) },
    entry(Pane::Advanced, "Avancé", glyphs::SLIDERS, 0x06b6d4),
    entry(Pane::About, "À propos", glyphs::INFO, 0x0ea5e9),
];

// Group the read and write for all sidebar, collection and zoom changes. An older
// snapshot must not overwrite a new vault order (or vice versa).
static SAVING: Mutex<()> = Mutex::new(());

pub fn edit_settings(engine: &Engine, change: impl FnOnce(&mut Settings)) -> Result<Settings, String> {
    let _turn = SAVING.lock().unwrap_or_else(|err| err.into_inner());
    let unreadable = |err: serde_json::Error| format!("Réglages illisibles : {err}");
    let mut settings: Settings = serde_json::from_value(engine.run(Command::GetSettings)?).map_err(unreadable)?;
    change(&mut settings);
    serde_json::from_value(engine.run(Command::SaveSettings { settings: Box::new(settings) })?).map_err(unreadable)
}

pub(crate) fn save_patch(engine: &Engine, patch: &Value) -> Result<Value, String> {
    let _turn = SAVING.lock().unwrap_or_else(|err| err.into_inner());
    let current = engine.run(Command::GetSettings)?;
    let settings = logic::merged(current, patch)?;
    engine.run(Command::SaveSettings { settings: Box::new(settings) })
}

const NO_ENGINE: &str = "Les réglages ne peuvent pas être enregistrés : le moteur n'est pas démarré.";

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
    Shortcut(crate::templates::Template),
    Toggle { key: &'static str, title: &'static str, detail: &'static str },
    /// `needs`: a switch that must be on for this choice to mean something.
    Choice { key: &'static str, label: &'static str, choices: Choices, needs: Option<&'static str> },
    /// The switch of Touch ID, with the password it asks for the first time.
    Touch,
    /// The two densities, each with a small picture of a list.
    Density,
    /// The size of the interface: smaller, larger, back to 100 %.
    Zoom,
}

/// What follows the card of a section.
#[derive(Clone, Copy)]
enum After {
    /// The reminder that a password cannot be reset, and the way to the recovery key.
    RecoveryLink,
    /// What the confirmation of the agents' actions protects, in its current state.
    /// Dates, partial failures and manual refresh for consented sources.
    Watchtower,
}

struct Section {
    title: Option<&'static str>,
    note: Option<&'static str>,
    rows: Vec<Row>,
    after: Option<After>,
}

fn section(title: Option<&'static str>, note: Option<&'static str>, rows: Vec<Row>) -> Section {
    Section { title, note, rows, after: None }
}

fn toggle(key: &'static str, title: &'static str, detail: &'static str) -> Row {
    Row::Toggle { key, title, detail }
}

fn choice(key: &'static str, label: &'static str, choices: &'static [(Pick, &'static str)]) -> Row {
    Row::Choice { key, label, choices: Choices::Fixed(choices), needs: None }
}

fn choice_needing(
    key: &'static str,
    label: &'static str,
    choices: &'static [(Pick, &'static str)],
    needs: &'static str,
) -> Row {
    Row::Choice { key, label, choices: Choices::Fixed(choices), needs: Some(needs) }
}

/// The switches and choices of a pane. The panes drawn by hand have none, or only their first ones.
fn sections(pane: Pane) -> Vec<Section> {
    use Pick::{Number, Text};
    match pane {
        Pane::General => vec![
            section(None, None, vec![choice("language", "Language", &[
                (Text("system"), "Automatic"), (Text("en"), "English"), (Text("fr"), "Français"),
                (Text("es"), "Español"), (Text("it"), "Italiano"), (Text("de"), "Deutsch"),
                (Text("pt"), "Português"),
            ])]),
            section(
                None,
                None,
                vec![
                    toggle(
                        "keep_in_menu_bar",
                        "Conserver LocalVault dans la barre de menus",
                        if cfg!(target_os = "macos") {
                            "Cette option est nécessaire pour déverrouiller l'appareil à l'aide de Touch ID et pour accéder rapidement au coffre et à l'intégration MCP."
                        } else {
                            "Accédez rapidement au coffre et à l’intégration MCP depuis la zone de notification, si votre bureau la prend en charge."
                        },
                    ),
                    choice_needing(
                        "menu_bar_click_action",
                        "Cliquez sur l'icône pour :",
                        &[(Text("menu"), "Afficher un menu"), (Text("open"), "Ouvrir LocalVault")],
                        "keep_in_menu_bar",
                    ),
                    toggle(
                        "launch_at_login",
                        "Ouvrir avec la session",
                        if cfg!(target_os = "linux") {
                            "LocalVault démarre avec votre ordinateur. Si la zone de notification est indisponible, la fenêtre reste visible."
                        } else {
                            "LocalVault démarre avec votre ordinateur, discrètement dans la barre des menus, sans ouvrir de fenêtre."
                        },
                    ),
                    toggle(
                        "auto_update",
                        "Rechercher automatiquement les mises à jour",
                        "LocalVault vous prévient lorsqu’une nouvelle version est disponible. Vous choisissez quand l’installer dans À propos.",
                    ),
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
            ),
            section(
                Some("Par défaut"),
                None,
                vec![
                    Row::Choice {
                        key: "default_save_vault",
                        label: "Enregistrer les nouveaux éléments dans :",
                        choices: Choices::Vaults,
                        needs: None,
                    },
                    choice(
                        "default_view",
                        "Ouvrir LocalVault aux :",
                        &[(Text("all"), "Tous les éléments"), (Text("favorites"), "Favoris"), (Text("personal"), "Personnel")],
                    ),
                ],
            ),
        ],
        Pane::Appearance => vec![
            section(
                None,
                None,
                vec![choice("theme", "Thème", &[(Text("system"), "Système"), (Text("light"), "Clair"), (Text("dark"), "Sombre")])],
            ),
            section(Some("Densité"), None, vec![Row::Density]),
            section(Some("Réduire / agrandir l'interface"), None, vec![Row::Zoom]),
            section(Some("Sidebar shortcuts"), None, crate::templates::ALL.into_iter().map(Row::Shortcut).collect()),
        ],
        Pane::Security => vec![
            section(None, None, vec![choice("activity_retention_days", "Delete local activity after", &[
                (Number(7), "7 days"), (Number(14), "14 days"), (Number(0), "6 months")
            ])]),
            section(
                Some("AI agent alerts"),
                None,
                vec![
                    choice(
                        "agent_read_threshold",
                        "Distinct items read in five minutes per account",
                        &[(Number(1), "1"), (Number(3), "3"), (Number(5), "5"),
                          (Number(10), "10"), (Number(15), "15"), (Number(25), "25"),
                          (Number(50), "50"), (Number(100), "100")],
                    ),
                    toggle("agent_auto_lock", "Lock automatically at the threshold",
                        "Lock all accounts on this device and suspend agents until you unlock. When off, only alert me."),
                ],
            ),
            Section {
                after: Some(After::RecoveryLink),
                ..section(
                    Some("Déverrouiller"),
                    None,
                    vec![
                        Row::Touch,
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
                )
            },
            section(
                Some("Verrouillage auto"),
                None,
                vec![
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
            ),
            section(
                Some("Presse-papiers"),
                None,
                vec![
                    toggle(
                        "clipboard_clear_enabled",
                        "Supprimer les informations copiées et les mots de passe à usage unique",
                        "",
                    ),
                    choice_needing(
                        "clipboard_clear_seconds",
                        "Supprimer après :",
                        &[
                            (Number(30), "30 secondes"),
                            (Number(60), "60 secondes"),
                            (Number(90), "90 secondes"),
                            (Number(180), "3 minutes"),
                        ],
                        "clipboard_clear_enabled",
                    ),
                    toggle("use_universal_clipboard", "Utiliser le presse-papiers universel pour copier vers d'autres appareils", ""),
                ],
            ),
            section(
                Some("Champs masqués"),
                None,
                vec![
                    toggle("keep_awake_large_type", "Maintenir l'appareil actif pour les gros caractères", ""),
                    toggle(
                        "always_reveal_passwords",
                        "Toujours afficher les mots de passe et tous les numéros complets de cartes de crédit",
                        "",
                    ),
                    toggle("hold_option_to_reveal", "Maintenez la touche Option pour activer/désactiver les champs révélés", ""),
                    toggle("always_show_wifi_qr", "Toujours afficher les codes QR Wi-Fi", ""),
                ],
            ),
        ],
        Pane::Privacy => vec![
            section(
                Some("Confidentialité locale"),
                None,
                vec![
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
            ),
            Section {
                after: Some(After::Watchtower),
                ..section(
                    Some("Watchtower"),
                    Some("Hors ligne par défaut. Choisissez les sources autorisées, puis actualisez les données manuellement ou automatiquement. Les services contactés voient votre adresse IP."),
                    vec![
                        toggle("watchtower_auto_refresh", "Actualiser automatiquement",
                            "Uniquement pour les sources activées, pendant que LocalVault est déverrouillé."),
                        toggle("hibp_breach_check_enabled", "Rechercher les mots de passe divulgués",
                            "Chaque jour en mode automatique. Have I Been Pwned reçoit les cinq premiers caractères d’une empreinte calculée sur cet appareil. Le mot de passe et son empreinte complète restent ici."),
                        toggle("watchtower_site_breaches", "Surveiller les fuites de données des sites",
                            "Chaque jour en mode automatique. La liste publique de Have I Been Pwned est comparée à vos sites sur cet appareil."),
                        toggle("tfa_directory_auto_refresh", "Actualiser l’annuaire 2FA",
                            "Chaque semaine en mode automatique. 2FA Directory recense les sites qui acceptent les codes temporaires."),
                        toggle("watchtower_passkeys", "Actualiser l’annuaire des clés d’accès",
                            "Chaque semaine en mode automatique. Passkeys Directory recense les sites compatibles."),
                        toggle("watchtower_notify", "Me prévenir des nouvelles menaces",
                            "Dans LocalVault, uniquement pour une nouvelle alerte de fuite, sans afficher vos identifiants."),
                    ],
                )
            },
        ],
        Pane::Browser => vec![section(
            Some("Icône et affichage dans le navigateur"),
            None,
            vec![toggle(
                "browser_show_badge",
                "Afficher le compteur d'éléments sur l'icône du navigateur",
                "Affiche le badge bleu avec le nombre d'identifiants disponibles sur l'icône LocalVault dans Chrome / Brave. Désactivez pour garder une icône épurée sans compteur.",
            )],
        )],
        Pane::Autofill => vec![section(
            Some("Remplissage automatique dans le navigateur"),
            None,
            vec![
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
        )],
        Pane::Developer => vec![section(
            Some("Section Développeur"),
            None,
            vec![toggle(
                "show_developer",
                "Afficher la section Développeur",
                "Affiche Développeur dans la barre latérale : MCP, terminal, Watchtower, extension et générateur.",
            )],
        )],
        Pane::Labs => vec![section(
            Some("Fonctionnalités expérimentales"),
            Some("Activez ou désactivez les nouveautés locales en cours de déploiement dans l'application et l'extension navigateur."),
            vec![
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
        )],
        Pane::Advanced => vec![section(
            Some("Synchronisation réseau"),
            None,
            vec![toggle(
                "remote_relay_sync",
                "Synchronisation à distance chiffrée (relais E2EE iroh)",
                "Permet de synchroniser vos coffres partagés et révocations à distance (en plus du Wi-Fi local). Le relais ne transmet que des paquets QUIC chiffrés de bout en bout, sans jamais pouvoir lire vos données. Effet au prochain déverrouillage.",
            )],
        )],
        Pane::Account | Pane::Organisation | Pane::Backup | Pane::Shortcuts | Pane::About => Vec::new(),
    }
}

/// The settings with one of them changed. A name the settings do not have, or a value of
/// another kind than the one it replaces, is refused: nothing unknown is ever written.
pub fn changed(current: Value, key: &str, value: Value) -> Result<Settings, String> {
    logic::merged(current, &json!({ key: value }))
}

/// The text fields of the forms. They live as long as the page so what is typed survives a
/// change of pane, and they are emptied as soon as their form has been sent.
struct Fields {
    password_current: Entity<InputState>,
    password_new: Entity<InputState>,
    password_confirm: Entity<InputState>,
    password_code: Entity<InputState>,
    totp_password: Entity<InputState>,
    totp_current: Entity<InputState>,
    totp_new: Entity<InputState>,
    kit_password: Entity<InputState>,
    kit_code: Entity<InputState>,
    touch_password: Entity<InputState>,
    export_passphrase: Entity<InputState>,
    quick_passphrase: Entity<InputState>,
    host_path: Entity<InputState>,
    extension_id: Entity<InputState>,
    restriction_password: Entity<InputState>,
}

impl Fields {
    fn new(window: &mut Window, cx: &mut App) -> Self {
        let mut line = |placeholder: &'static str, masked: bool| {
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).masked(masked))
        };
        Self {
            password_current: line("Mot de passe actuel", true),
            password_new: line("Nouveau mot de passe solide (12+ caractères)", true),
            password_confirm: line("Confirmer le nouveau mot de passe", true),
            password_code: line("Code 2FA à 6 chiffres (Google Authenticator)", false),
            totp_password: line("Mot de passe actuel", true),
            totp_current: line("Code à 6 chiffres (ex. 123456)", false),
            totp_new: line("Code à 6 chiffres (ex. 123456)", false),
            kit_password: line("Mot de passe actuel", true),
            kit_code: line("Code 2FA à 6 chiffres", false),
            touch_password: line("Mot de passe", true),
            export_passphrase: line("Phrase secrète de sauvegarde (8 caractères min.)", true),
            quick_passphrase: line("Phrase secrète de sauvegarde (8 caractères min.)", true),
            host_path: line("Chemin de vault-native-host", false),
            extension_id: line("Identifiant de l'extension Chrome (32 lettres a-p)", false),
            restriction_password: line("Mot de passe requis pour enregistrer la restriction", true),
        }
    }

    fn all(&self) -> [&Entity<InputState>; 15] {
        [
            &self.password_current,
            &self.password_new,
            &self.password_confirm,
            &self.password_code,
            &self.totp_password,
            &self.totp_current,
            &self.totp_new,
            &self.kit_password,
            &self.kit_code,
            &self.touch_password,
            &self.export_passphrase,
            &self.quick_passphrase,
            &self.host_path,
            &self.extension_id,
            &self.restriction_password,
        ]
    }
}

/// The key and the QR code the backend made for an authenticator app, until they are confirmed.
struct TotpSetup {
    secret: String,
    qr: Arc<Image>,
    /// The side of the QR code on screen.
    size: f32,
    /// The account already has a code: this one takes its place.
    replacing: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum KitAction {
    Generate,
    Revoke,
}

/// What the person ticked for the browser restriction, before the password saves it.
#[derive(Clone, PartialEq, Eq)]
struct Restriction {
    restricted: bool,
    autofill_only: bool,
    hide_eye: bool,
    allowed: BTreeSet<String>,
}

/// What the page reads from the backend when it opens, and again after each action.
struct Loaded {
    status: Value,
    values: Value,
    backup: Option<Result<Value, String>>,
    cloud: Value,
    vaults: Value,
}

pub struct SettingsPage {
    activity_log: activity::ActivityLog,
    organisation: Option<(Entity<Center>, Subscription)>,
    engine: Option<Engine>,
    /// The settings as last read or saved.
    values: Value,
    /// The vaults a new entry can be saved in by default: their identifier and their name.
    vaults: Vec<(String, SharedString)>,
    avatar: crate::avatar::Avatar,
    profile_type: Option<crate::settings::AccountType>,
    pending_type: Option<crate::settings::AccountType>,
    account: Option<OpenAccount>,
    /// The backend's `status`: the accounts, the programs of this install, the version.
    status: Value,
    update: Option<crate::updater::AvailableUpdate>,
    /// The backend's `backup_status` for the open account, or why it could not be read.
    backup: Option<Result<Value, String>>,
    /// The backend's `detect_cloud_folders`.
    cloud: Value,
    /// The backend's `list_vaults`: who may read each vault.
    engine_vaults: Value,
    agent_menu: Option<String>,
    load_generation: u64,
    loading: bool,
    projects: projects::Page,
    mcp_editor: Result<mcp::Editor, String>,
    watch_summary: Vec<String>,
    watch_busy: bool,
    watch_notice: Option<SharedString>,
    pane: Pane,
    /// The list of choices that is unfolded, by the name of its setting.
    open: Option<&'static str>,
    problem: Option<SharedString>,
    /// What the last action did, shown a few seconds at the bottom of the page.
    notice: Option<SharedString>,
    notice_generation: u64,
    /// The action that is running: the others wait for it.
    busy: Option<&'static str>,
    fields: Fields,
    /// The secret fields shown in clear.
    revealed: HashSet<EntityId>,
    /// What went wrong in a form, by the name of the form.
    errors: HashMap<&'static str, SharedString>,
    totp_setup: Option<TotpSetup>,
    kit_action: Option<KitAction>,
    touch_confirm: bool,
    preset_menu: bool,
    export_format: ExportFormat,
    exported: Option<Exported>,
    restriction: Option<Restriction>,
    manual_extension: bool,
    focus: FocusHandle,
    /// Where the open pane is scrolled to: a pane opens at its top.
    scroll: ScrollHandle,
    _watch: Vec<Subscription>,
}

impl EventEmitter<SettingsEvent> for SettingsPage {}

/// The title above a card.
fn heading(text: impl Into<SharedString>) -> Div {
    div().mt(px(10.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(secondary_color())).child(text.into())
}

/// `.sec-note` and `.section-desc`: a quiet explanation.
fn note(text: impl Into<SharedString>) -> Div {
    div().text_size(px(12.5)).text_color(rgb(secondary_color())).child(text.into())
}

/// `.code-block`: a path or a command, in the monospaced face.
fn code_block(text: impl Into<SharedString>) -> Div {
    div()
        .px(px(12.))
        .py(px(9.))
        .rounded(px(8.))
        .bg(rgb(subtle_color()))
        .border_1()
        .border_color(neutral_tint(BORDER_ALPHA))
        .font_family(FONT_MONO)
        .text_size(px(12.))
        .child(text.into())
}

/// The line between two rows of a card.
fn divider() -> Div {
    div().mx(px(16.)).h(px(1.)).flex_none().bg(neutral_tint(BORDER_ALPHA))
}

/// `.btn.btn-sm` with a label made at run time.
fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, tone: ButtonTone) -> Stateful<Div> {
    small_button(id, "", tone).child(label.into())
}

/// `.switch`: the track and its knob.
fn switch(on: bool) -> Div {
    div()
        .w(px(38.))
        .h(px(22.))
        .flex_none()
        .rounded(px(11.))
        .p(px(2.))
        .flex()
        .bg(if on { rgb(0x34c759).into() } else { neutral_tint(0.16) })
        .when(on, |track| track.justify_end())
        .child(div().size(px(18.)).rounded(px(9.)).bg(rgb(0xffffff)).shadow(shadow(1., 2., 0.18)))
}

/// A checkbox: ticked in the accent colour.
fn checkbox(on: bool) -> Div {
    div()
        .size(px(17.))
        .flex_none()
        .rounded(px(5.))
        .flex()
        .items_center()
        .justify_center()
        .map(|slot| {
            if on { slot.bg(rgb(accent_color())).child(icon(paths::CHECK, 12., 0xffffff)) } else { slot.border_1().border_color(neutral_tint(0.28)).bg(rgb(surface_color())) }
        })
}

/// The title and the explanation of a switch or of a checkbox.
fn labels(title: impl Into<SharedString>, detail: impl Into<SharedString>) -> Div {
    let detail = detail.into();
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(div().font_weight(FontWeight::MEDIUM).child(title.into()))
        .when(!detail.is_empty(), |text| text.child(div().text_size(px(12.5)).text_color(rgb(secondary_color())).child(detail)))
}

impl SettingsPage {
    pub fn new(
        engine: Option<Engine>,
        vaults: Vec<(String, SharedString)>,
        account: Option<OpenAccount>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let fields = Fields::new(window, cx);
        // What is typed moves the strength bar and wakes the buttons of its form.
        let watch = fields.all().into_iter().map(|field| cx.subscribe(field, |_, _, _: &InputEvent, cx| cx.notify())).collect();
        let mut page = Self {
            activity_log: Default::default(),
            organisation: None,
            engine,
            values: json!(Settings::load().normalized()),
            vaults,
            profile_type: account.as_ref().and_then(|a| crate::settings::AccountType::saved(&a.id)),
            pending_type: None,
            avatar: account.as_ref().map_or(crate::avatar::Avatar::Glasses, |a| crate::avatar::Avatar::load(&a.id)),
            account,
            status: Value::Null,
            update: crate::updater::cached(),
            backup: None,
            cloud: Value::Null,
            engine_vaults: Value::Null,
            agent_menu: None,
            load_generation: 0,
            loading: false,
            projects: projects::Page::new(window, cx),
            mcp_editor: mcp::Editor::load(),
            watch_summary: Vec::new(),
            watch_busy: false,
            watch_notice: None,
            pane: Pane::General,
            open: None,
            problem: None,
            notice: None,
            notice_generation: 0,
            busy: None,
            fields,
            revealed: HashSet::new(),
            errors: HashMap::new(),
            totp_setup: None,
            kit_action: None,
            touch_confirm: false,
            preset_menu: false,
            export_format: ExportFormat::Lvbk,
            exported: None,
            restriction: None,
            manual_extension: false,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            _watch: watch,
        };
        page.load(window, cx);
        page.watch_pending_host(cx);
        page
    }

    /// Gives the keyboard to the settings.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }

    pub(crate) fn watch_status(&mut self, summary: Vec<String>, busy: bool, notice: Option<SharedString>, cx: &mut Context<Self>) {
        self.watch_summary = summary;
        self.watch_busy = busy;
        self.watch_notice = notice;
        cx.notify();
    }

    pub fn show(&mut self, pane: Pane, cx: &mut Context<Self>) {
        if pane == Pane::Organisation && !self.profile_type.is_some_and(crate::settings::AccountType::is_organization) { return; }
        if pane != Pane::Organisation {
            self.organisation = None;
        }
        self.pane = pane;
        self.agent_menu = None;
        self.activity_log = Default::default();
        if pane == Pane::Security {
            self.refresh_activity(cx);
        }
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.open = None;
        self.preset_menu = false;
        self.touch_confirm = false;
        self.errors.clear();
        cx.notify();
    }

    /// The panes the sidebar lists: those of an account only while one is open.
    fn panes(&self) -> impl Iterator<Item = &'static PaneEntry> {
        let has_account = self.account.is_some();
        let organization = self.profile_type.is_some_and(crate::settings::AccountType::is_organization);
        PANES.iter().filter(move |entry| (has_account || !entry.needs_account)
            && (entry.pane != Pane::Organisation || organization))
    }

    fn account_id(&self) -> Option<String> {
        self.account.as_ref().map(|account| account.id.clone())
    }

    /// What the backend tells of the open account.
    fn account_state(&self) -> AccountState {
        self.account.as_ref().map(|account| logic::account_state(&self.status, &account.id)).unwrap_or_default()
    }

    pub(crate) fn update_zoom(&mut self, percent: u16, cx: &mut Context<Self>) {
        self.values["ui_zoom"] = json!(percent);
        cx.notify();
    }

    /// Reads from the backend what the panes show: the accounts, the settings, the backups.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(engine) = self.engine.clone() else { return };
        self.loading = true;
        cx.notify();
        self.load_generation += 1;
        let generation = self.load_generation;
        let account_id = self.account_id();
        let reading = cx.background_spawn(async move {
            let status = engine.run(Command::Status)?;
            let values = engine.run(Command::GetSettings)?;
            let (backup, vaults) = match account_id {
                Some(account_id) => (
                    Some(engine.run(Command::BackupStatus { account_id: Some(account_id.clone()) })),
                    engine.for_account(&account_id).run(Command::ListVaults).unwrap_or(Value::Null),
                ),
                None => (None, Value::Null),
            };
            let cloud = engine.run(Command::DetectCloudFolders)?;
            Ok::<_, String>(Loaded { status, values, backup, cloud, vaults })
        });
        cx.spawn_in(window, async move |this, cx| {
            let loaded = reading.await;
            this.update_in(cx, |this, window, cx| {
                if generation != this.load_generation { return; }
                this.loading = false;
                match loaded {
                    Ok(loaded) => {
                        if this.fields.host_path.read(cx).value().is_empty()
                            && let Some(path) = loaded.status["host_path"].as_str().filter(|path| !path.is_empty())
                        {
                            let path = path.to_string();
                            this.fields.host_path.update(cx, |field, cx| field.set_value(path, window, cx));
                        }
                        this.status = loaded.status;
                        this.values = loaded.values;
                        this.backup = loaded.backup;
                        this.cloud = loaded.cloud;
                        this.engine_vaults = loaded.vaults;
                    }
                    Err(message) => this.problem = Some(format!("Réglages illisibles : {message}").into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Asks the backend now and then whether a browser or an agent waits to be allowed, for as
    /// long as the page lives.
    fn watch_pending_host(&self, cx: &mut Context<Self>) {
        let Some(engine) = self.engine.clone() else { return };
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(3)).await;
                let asking = engine.clone();
                let answer = cx.background_spawn(async move { asking.run(Command::PendingHost) }).await;
                let alive = this.update(cx, |this, cx| {
                    if let Ok(answer) = answer
                        && this.status.is_object()
                        && this.status["pending_host"] != answer["public_key"]
                    {
                        this.status["pending_host"] = answer["public_key"].clone();
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Says what an action did, for a few seconds.
    fn say(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.notice = Some(text.into());
        self.notice_generation += 1;
        let generation = self.notice_generation;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(3200)).await;
            this.update(cx, |this, cx| {
                if this.notice_generation == generation {
                    this.notice = None;
                    cx.notify();
                }
            })
        })
        .detach();
    }

    /// Puts a text in the clipboard through the backend, which empties it later as the
    /// settings ask, then says `said`.
    fn copy(&mut self, text: String, said: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        self.run(
            "copy",
            move |engine| engine.run(Command::Copy { text }),
            move |this, answer, _, cx| match answer {
                Ok(_) => this.say(said, cx),
                Err(message) => this.problem = Some(message.into()),
            },
            window,
            cx,
        );
    }

    /// Runs one action through the backend, off the window's thread, then hands its answer to
    /// `done` on the window's thread. One action at a time: a click during another is ignored.
    fn run<T: Send + 'static>(
        &mut self,
        name: &'static str,
        work: impl FnOnce(&Engine) -> Result<T, String> + Send + 'static,
        done: impl FnOnce(&mut Self, Result<T, String>, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        let Some(engine) = self.engine.clone() else {
            self.problem = Some(NO_ENGINE.into());
            cx.notify();
            return;
        };
        self.busy = Some(name);
        let working = cx.background_spawn(async move { work(&engine) });
        cx.spawn_in(window, async move |this, cx| {
            let answer = working.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = None;
                done(this, answer, window, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// A button that acts only while nothing else runs and its form is ready.
    fn armed(
        &self,
        button: Stateful<Div>,
        ready: bool,
        cx: &mut Context<Self>,
        act: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        if ready && self.busy.is_none() {
            button.on_click(cx.listener(move |this, _, window, cx| act(this, window, cx)))
        } else {
            button.opacity(0.5)
        }
    }

    fn text(&self, field: &Entity<InputState>, cx: &App) -> String {
        field.read(cx).value().to_string()
    }

    fn clear(&mut self, fields: &[&Entity<InputState>], window: &mut Window, cx: &mut Context<Self>) {
        for field in fields {
            let was_revealed = self.revealed.remove(&field.entity_id());
            field.update(cx, |field, cx| {
                if was_revealed { field.set_masked(true, window, cx); }
                field.set_value("", window, cx);
            });
        }
    }

    fn error_line(&self, form: &'static str) -> Option<Div> {
        self.errors.get(form).map(|message| div().text_size(px(12.5)).text_color(rgb(danger_color())).child(message.clone()))
    }

    /// `.field-group`: a label over a framed text field. A secret one has an eye to show it.
    fn field(
        &self,
        id: &'static str,
        label: Option<&'static str>,
        state: &Entity<InputState>,
        secret: bool,
        mono: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let shown = self.revealed.contains(&state.entity_id());
        let (to_focus, to_toggle) = (state.clone(), state.clone());
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(5.))
            .when_some(label, |column, label| {
                column.child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(rgb(secondary_color())).child(label))
            })
            .child(
                div()
                    .id(id)
                    .h(px(34.))
                    .pl(px(11.))
                    .pr(px(if secret { 2. } else { 11. }))
                    .gap(px(4.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(neutral_tint(BORDER_STRONG_ALPHA))
                    .bg(rgb(surface_color()))
                    .flex()
                    .items_center()
                    .cursor_text()
                    .on_click(move |_, window, cx| to_focus.update(cx, |field, cx| field.focus(window, cx)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .when(mono, |cell| cell.font_family(FONT_MONO))
                            .child(bare_input(state, 13.5, 22.)),
                    )
                    .when(secret, |row| {
                        row.child(
                            icon_button((id, 1usize), if shown { paths::EYE_OFF } else { paths::EYE }, 15., secondary_color()).on_click(
                                cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    let id = to_toggle.entity_id();
                                    to_toggle.update(cx, |field, cx| field.set_masked(shown, window, cx));
                                    if shown {
                                        this.revealed.remove(&id);
                                    } else {
                                        this.revealed.insert(id);
                                    }
                                    cx.notify();
                                }),
                            ),
                        )
                    }),
            )
    }

    /// Saves some settings through the backend, off the window's thread, on the settings as the
    /// disk holds them now. The page shows the new values once they are saved.
    fn save(&mut self, patch: Value, said: Option<SharedString>, window: &mut Window, cx: &mut Context<Self>) {
        self.open = None;
        self.preset_menu = false;
        let Some(engine) = self.engine.clone() else {
            self.problem = Some(NO_ENGINE.into());
            cx.notify();
            return;
        };
        let retention_changed = patch.get("activity_retention_days").is_some();
        let backup_changed = patch.get("auto_backup_enabled").is_some();
        let saving = cx.background_spawn(async move { save_patch(&engine, &patch) });
        cx.spawn_in(window, async move |this, cx| {
            let saved = saving.await;
            this.update_in(cx, |this, window, cx| {
                match saved {
                    Ok(values) => {
                        this.values = values;
                        if retention_changed && this.pane == Pane::Security { this.refresh_activity(cx); }
                        if let Some(language) = this.values["language"].as_str() {
                            crate::language::apply(language);
                            cx.refresh_windows();
                        }
                        this.problem = None;
                        cx.emit(SettingsEvent::Saved);
                        if let Some(said) = said {
                            this.say(said, cx);
                        }
                        if backup_changed {
                            this.load(window, cx);
                        }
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

    fn set(&mut self, key: &'static str, value: Value, window: &mut Window, cx: &mut Context<Self>) {
        // Withdraw consent before disk I/O, even if this pane is closed during the save.
        if value == false && (key.starts_with("watchtower_") || matches!(key, "hibp_breach_check_enabled" | "tfa_directory_auto_refresh")) {
            cx.emit(SettingsEvent::WatchOff(key));
        }
        self.save(json!({ key: value }), None, window, cx);
    }

    fn choices(&self, choices: &Choices) -> Vec<(Value, SharedString)> {
        match choices {
            Choices::Fixed(fixed) => fixed.iter().map(|(pick, label)| (pick.value(), SharedString::from(crate::language::tr(label)))).collect(),
            Choices::Vaults => std::iter::once((json!("suggest"), SharedString::from(crate::language::tr("Suggest a vault"))))
                .chain(self.vaults.iter().map(|(id, name)| (json!(id), name.clone())))
                .collect(),
        }
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("settings-sidebar")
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
                    .h(px(34.))
                    .flex_none()
                    .pl(px(5.))
                    .mb(px(8.))
                    .gap(px(5.))
                    .flex()
                    .items_center()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(
                        icon_button("settings-back", paths::ARROW_LEFT, 22., secondary_color())
                            .debug_selector(|| "settings-sidebar-back".into())
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::Close))),
                    )
                    .child(div().debug_selector(|| "settings-sidebar-label".into()).child(crate::language::tr("Settings"))),
            )
            .child(self.sidebar_items(cx))
    }

    fn sidebar_items(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("settings-sidebar-items")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .pb(px(16.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .children(self.panes().enumerate().flat_map(|(index, entry)| {
                let (pane, active) = (entry.pane, self.pane == entry.pane);
                let line = entry.separated.then(|| div().my(px(6.)).mx(px(9.)).h(px(1.)).flex_none().bg(neutral_tint(BORDER_ALPHA)).into_any_element());
                let row = div()
                    .id(("settings-pane", index))
                    .h(px(34.))
                    .flex_none()
                    .px(px(9.))
                    .gap(px(9.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .text_size(px(13.5))
                    .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                    .map(|row| if active { row.bg(neutral_tint(ACTIVE_ALPHA)) } else { row.hover(|style| style.bg(neutral_tint(HOVER_ALPHA))) })
                    .child(
                        div()
                            .size(px(22.))
                            .flex_none()
                            .rounded(px(6.))
                            .bg(rgb(entry.tint))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(entry.path, 13., 0xffffff)),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(crate::language::tr(entry.label)))
                    .on_click(cx.listener(move |this, _, _, cx| this.show(pane, cx)))
                    .into_any_element();
                line.into_iter().chain(std::iter::once(row))
            }))
    }

    fn shortcut_row(&self, category: crate::templates::Template, cx: &mut Context<Self>) -> AnyElement {
        let on = self.values["sidebar_categories"].as_array().is_some_and(|keys| {
            keys.iter().any(|key| key.as_str() == Some(category.key()))
        });
        div()
            .id((ElementId::from("sidebar-category"), category.key()))
            .px(px(16.))
            .py(px(11.))
            .gap(px(14.))
            .flex()
            .items_center()
            .child(category.art(18.))
            .child(labels(category.shortcut_label(), ""))
            .child(switch(on))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.save(json!({"sidebar_categories": {category.key(): !on}}), None, window, cx);
            }))
            .into_any_element()
    }

    fn toggle_control(key: &'static str, title: &'static str, detail: &'static str, on: bool) -> Stateful<Div> {
        div()
            .id(key)
            .px(px(16.))
            .py(px(11.))
            .gap(px(14.))
            .flex()
            .items_center()
            .child(labels(crate::language::tr(title), crate::language::tr(detail)))
            .child(switch(on))
    }

    fn toggle_row(&self, key: &'static str, title: &'static str, detail: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let on = self.values[key].as_bool().unwrap_or(false);
        Self::toggle_control(key, title, detail, on)
            .on_click(cx.listener(move |this, _, window, cx| this.set(key, json!(!on), window, cx)))
            .into_any_element()
    }

    fn choice_row(
        &self,
        key: &'static str,
        label: &'static str,
        choices: &Choices,
        needs: Option<&'static str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let options = self.choices(choices);
        let current = &self.values[key];
        let shown = options.iter().find(|(value, _)| value == current).map(|(_, label)| label.clone());
        // A choice that depends on a switch waits for it, like the greyed list of the shipped app.
        let usable = needs.is_none_or(|needed| self.values[needed].as_bool().unwrap_or(false));
        let unfolded = usable && self.open == Some(key);
        div()
            .flex()
            .flex_col()
            .when(!usable, |row| row.opacity(0.5))
            .child(
                div()
                    .id(key)
                    .px(px(16.))
                    .py(px(9.))
                    .gap(px(14.))
                    .flex()
                    .items_center()
                    .child(div().flex_1().min_w_0().font_weight(FontWeight::MEDIUM).child(crate::language::tr(label)))
                    .child(
                        div()
                            .h(px(29.))
                            .pl(px(11.))
                            .pr(px(8.))
                            .gap(px(6.))
                            .flex_none()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(neutral_tint(BORDER_ALPHA))
                            .bg(rgb(surface_color()))
                            .flex()
                            .items_center()
                            .text_size(px(13.))
                            // A value no choice stands for (a vault that is gone) is said, not hidden.
                            .child(shown.unwrap_or_else(|| "Autre valeur".into()))
                            .child(icon(paths::CHEVRON_DOWN, 13., tertiary_color())),
                    )
                    .when(usable, |row| {
                        row.on_click(cx.listener(move |this, _, _, cx| {
                            this.open = if this.open == Some(key) { None } else { Some(key) };
                            cx.notify();
                        }))
                    }),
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
                            .hover(|style| style.bg(neutral_tint(HOVER_ALPHA)))
                            .child(div().size(px(15.)).flex_none().when(chosen, |slot| slot.child(icon(paths::CHECK, 15., accent_color()))))
                            .child(label)
                            .on_click(cx.listener(move |this, _, window, cx| this.set(key, value.clone(), window, cx)))
                    },
                )))
            })
            .into_any_element()
    }

    /// The preset of the security pane: the one the settings match, and the three to choose from.
    fn preset_block(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut block = card().child(
            div()
                .px(px(16.))
                .py(px(11.))
                .gap(px(14.))
                .flex()
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_weight(FontWeight::MEDIUM)
                        .child(format!("Préréglage de déverrouillage de l'application : ({})", logic::detect_security_preset(&self.values))),
                )
                .child(small_button("preset-choose", "Choisir un préréglage", ButtonTone::Secondary).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.preset_menu = !this.preset_menu;
                        cx.notify();
                    },
                ))),
        );
        if self.preset_menu {
            block = block.child(div().px(px(10.)).pb(px(8.)).flex().flex_col().children(logic::PRESETS.iter().enumerate().map(
                |(index, preset)| {
                    div()
                        .id(("preset", index))
                        .px(px(8.))
                        .py(px(7.))
                        .rounded(px(7.))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .hover(|style| style.bg(neutral_tint(HOVER_ALPHA)))
                        .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(preset.label))
                        .child(div().text_size(px(12.)).text_color(rgb(secondary_color())).child(preset.description))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.save(preset.values(), Some(format!("Préréglage « {} » appliqué.", preset.label).into()), window, cx);
                        }))
                },
            )));
        }
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(block)
            .child(note("Ces paramètres s'appliquent uniquement à cet appareil et à toutes les extensions de navigateur connectées."))
            .into_any_element()
    }

    /// The switch of Touch ID for the open account, and the password it asks the first time.
    /// `None` when no account is open: there is no password to remember.
    fn touch_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let account = self.account.as_ref()?;
        let (supported, long, short) = logic::biometric(&self.status);
        if !supported {
            return Some(
                div()
                    .px(px(16.))
                    .py(px(11.))
                    .child(note("Déverrouillage biométrique indisponible sur cet appareil. Le mot de passe reste requis."))
                    .into_any_element(),
            );
        }
        let remembered = self.account_state().touch_id;
        let on = remembered && self.values["unlock_with_touch_id"].as_bool().unwrap_or(false);
        let account_id = account.id.clone();
        let short_label = short.clone();
        let row = self.armed(
            div()
                .id("touch-id")
                .px(px(16.))
                .py(px(11.))
                .gap(px(14.))
                .flex()
                .items_center()
                .child(labels(format!("{} {short}", crate::language::tr("Unlock with")), ""))
                .child(switch(on)),
            true,
            cx,
            move |this, window, cx| {
                if on {
                    this.touch_confirm = false;
                    let (account_id, said) = (account_id.clone(), format!("{short_label} désactivé."));
                    this.run(
                        "touch",
                        move |engine| engine.run(Command::DisableTouchId { account_id: Some(account_id) }),
                        move |this, answer, window, cx| match answer {
                            Ok(_) => {
                                this.say(said, cx);
                                this.load(window, cx);
                                cx.emit(SettingsEvent::Saved);
                            }
                            Err(message) => this.problem = Some(message.into()),
                        },
                        window,
                        cx,
                    );
                } else if remembered {
                    this.save(json!({ "unlock_with_touch_id": true }), Some(format!("{short_label} activé.").into()), window, cx);
                } else {
                    this.touch_confirm = true;
                    this.fields.touch_password.update(cx, |field, cx| field.focus(window, cx));
                    cx.notify();
                }
            },
        );
        let mut column = div().flex().flex_col().child(row);
        if self.touch_confirm && !remembered {
            let account_id = account.id.clone();
            let ready = !self.text(&self.fields.touch_password, cx).is_empty();
            column = column.child(
                div()
                    .px(px(16.))
                    .pb(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(note("Confirmez votre mot de passe pour l'enregistrer dans le gestionnaire d'identifiants local :"))
                    .child(self.field("touch-password", None, &self.fields.touch_password, true, false, cx))
                    .children(self.error_line("touch"))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(self.armed(button("touch-enable", format!("Activer {short}"), ButtonTone::Primary), ready, cx, move |this, window, cx| {
                                this.errors.remove("touch");
                                let password = zeroize::Zeroizing::new(this.text(&this.fields.touch_password, cx));
                                let (account_id, said) = (account_id.clone(), format!("{long} activé."));
                                this.run(
                                    "touch",
                                    move |engine| {
                                        engine.run(Command::EnableTouchId { account_id: Some(account_id), password: password.to_string() })
                                    },
                                    move |this, answer, window, cx| match answer {
                                        Ok(_) => {
                                            this.touch_confirm = false;
                                            this.clear(&[&this.fields.touch_password.clone()], window, cx);
                                            this.say(said, cx);
                                            this.load(window, cx);
                                            cx.emit(SettingsEvent::Saved);
                                        }
                                        Err(message) => {
                                            this.errors.insert("touch", message.into());
                                        }
                                    },
                                    window,
                                    cx,
                                );
                            }))
                            .child(small_button("touch-cancel", "Annuler", ButtonTone::Ghost).on_click(cx.listener(|this, _, window, cx| {
                                this.touch_confirm = false;
                                this.errors.remove("touch");
                                this.clear(&[&this.fields.touch_password.clone()], window, cx);
                                cx.notify();
                            }))),
                    ),
            );
        }
        Some(column.into_any_element())
    }

    /// What follows the card of a section: a note, a link, a button.
    fn after(&self, after: After, cx: &mut Context<Self>) -> AnyElement {
        match after {
            After::RecoveryLink => {
                let reminder = note("LocalVault ne peut pas réinitialiser votre mot de passe à distance. Pour éviter de l'oublier, ressaisissez-le régulièrement ou configurez un code de récupération local.");
                if self.account.is_none() {
                    return reminder.into_any_element();
                }
                let label = if self.account_state().has_recovery_code {
                    "Gérer le code de récupération (configuré)"
                } else {
                    "Configurer le code de récupération"
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(reminder)
                    .child(
                        div().flex().child(
                            div()
                                .id("recovery-link")
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(accent_color()))
                                .hover(|style| style.opacity(0.75))
                                .child(label)
                                // The recovery key is made and revoked in the pane of the account.
                                .on_click(cx.listener(|this, _, _, cx| this.show(Pane::Account, cx))),
                        ),
                    )
                    .into_any_element()
            }
            After::Watchtower => {
                let ready = !self.watch_summary.is_empty() && !self.watch_busy;
                div().flex().flex_col().gap(px(7.))
                    .child(div().flex().child(
                        button("watch-refresh", if self.watch_busy { "Actualisation…" } else { "Actualiser maintenant" }, ButtonTone::Secondary)
                            .when(!ready, |b| b.opacity(0.5))
                            .when(ready, |b| b.on_click(cx.listener(|_,_,_,cx| cx.emit(SettingsEvent::RefreshWatchtower))))))
                    .when_some(self.watch_notice.clone(), |d, text| d.child(note(text)))
                    .child(note(if self.watch_summary.is_empty() { "Aucune source en ligne activée." } else { "Dernière actualisation réussie" }))
                    .children(self.watch_summary.iter().cloned().map(note))
                    .into_any_element()
            }
        }
    }

    /// The cards of a pane described as data: its switches, its choices and what follows them.
    fn section_blocks(&self, pane: Pane, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut blocks = Vec::new();
        for section in sections(pane) {
            let rows: Vec<AnyElement> = section
                .rows
                .iter()
                .filter_map(|row| match row {
                    Row::Toggle { key, title, detail } => Some(self.toggle_row(key, title, detail, cx)),
                    Row::Choice { key, label, choices, needs } => Some(self.choice_row(key, label, choices, *needs, cx)),
                    Row::Touch => self.touch_row(cx),
                    Row::Density => Some(self.density_row(cx)),
                    Row::Zoom => Some(self.zoom_row(cx)),
                    Row::Shortcut(kind) => Some(self.shortcut_row(*kind, cx)),
                })
                .collect();
            if let Some(title) = section.title {
                blocks.push(heading(crate::language::tr(title)).into_any_element());
            }
            if let Some(text) = section.note {
                blocks.push(note(text).into_any_element());
            }
            let mut group = card();
            for (index, row) in rows.into_iter().enumerate() {
                if index > 0 {
                    group = group.child(divider());
                }
                group = group.child(row);
            }
            blocks.push(group.into_any_element());
            if let Some(after) = section.after {
                blocks.push(self.after(after, cx));
            }
        }
        blocks
    }
}

impl Render for SettingsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Reuse the full sharing UI and its proof dialogs. Only the main window polls invitations.
        if self.pane == Pane::Organisation && self.organisation.is_none() {
            let center = cx.new(|cx| Center::new(None, window, cx));
            let watch = cx.subscribe(&center, |this, _, event: &CenterEvent, cx| match event {
                CenterEvent::Toast(text) => this.say(text.clone(), cx),
                CenterEvent::Closed | CenterEvent::ShowAll => cx.emit(SettingsEvent::Close),
                CenterEvent::Changed => cx.emit(SettingsEvent::VaultsChanged),
                CenterEvent::ShowVault(id) => cx.emit(SettingsEvent::ShowVault(*id)),
            });
            center.update(cx, |center, cx| {
                if let Some(engine) = self.engine.clone() {
                    center.use_backend(crate::share_data::backend_of(engine));
                }
                center.open_organisation(window, cx);
                if let Some(page) = center.sharing_page() {
                    page.update(cx, |page, _| page.use_settings_sidebar());
                }
            });
            self.organisation = Some((center, watch));
        }
        let title = PANES.iter().find(|entry| entry.pane == self.pane).map_or("", |entry| entry.label);
        let blocks = match self.pane {
            Pane::Account => self.account_pane(cx),
            Pane::Backup => self.backup_pane(cx),
            Pane::Shortcuts => about::shortcuts(),
            Pane::About => self.about_pane(cx),
            pane => {
                let mut blocks = Vec::new();
                if pane == Pane::Security {
                    blocks.push(self.preset_block(cx));
                    if self.engine.is_some() { blocks.push(self.activity_block(cx)); }
                }
                if pane != Pane::Developer {
                    blocks.extend(self.section_blocks(pane, cx));
                }
                match pane {
                    Pane::Browser => blocks.extend(self.browser_blocks(cx)),
                    Pane::Developer => blocks.extend(self.project_blocks(cx)),
                    Pane::Advanced => blocks.extend(self.advanced_blocks(cx)),
                    _ => {}
                }
                blocks
            }
        };
        let content = div()
            .child(crate::ui::settings_header(crate::language::tr(title), None))
            .when_some(self.problem.clone(), |column, problem| {
                column.child(div().text_size(px(13.)).text_color(rgb(danger_color())).child(problem))
            })
            .children(blocks);
        div()
            .size_full()
            .relative()
            .flex()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.emit(SettingsEvent::Close);
                }
            }))
            .font_family(FONT_SANS)
            .bg(rgb(window_color()))
            .text_color(rgb(ink_color()))
            // A click here is not a click outside a menu of the screen underneath.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(self.sidebar(cx))
            .child(if let Some((center, _)) = &self.organisation {
                div().relative().flex_1().min_w_0().h_full().child(center.clone()).into_any_element()
            } else {
                crate::ui::settings_content("settings-content", content)
                    .flex_1()
                    .track_scroll(&self.scroll)
                    .into_any_element()
            })
            .when_some(self.notice.clone(), |root, text| {
                // `.toast`, as the main screen shows it.
                root.child(
                    div()
                        .absolute()
                        .right(px(22.))
                        .bottom(px(22.))
                        .max_w(px(560.))
                        .py(px(10.))
                        .px(px(16.))
                        .rounded(px(18.))
                        .bg(rgba_hex(ink_color(), 0.92))
                        .text_color(rgb(surface_color()))
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .shadow(shadow(10., 28., 0.22))
                        .child(text),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    // Named one by one: the interface kit exports a `test` attribute of its own.
    use super::{Choices, PANES, Row, Settings, changed, logic, sections};
    use serde_json::json;

    #[cfg(debug_assertions)]
    #[gpui_kit::test]
    fn switching_panes_keeps_the_title_and_column_aligned(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::{AppContext as _, component, px, size};

        cx.update(component::init);
        let mut settings = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let account = super::OpenAccount { id: "layout-test".into(), name: "Demo".into() };
            let page = cx.new(|cx| super::SettingsPage::new(None, Vec::new(), Some(account), window, cx));
            page.update(cx, |page, _| page.profile_type = Some(crate::settings::AccountType::Organization));
            settings = Some(page.clone());
            component::Root::new(page, window, cx)
        });
        let page = settings.unwrap();
        let closes = std::rc::Rc::new(std::cell::Cell::new(0));
        let events = closes.clone();
        let _watch = cx.update(|_, cx| {
            cx.subscribe(&page, move |_, event: &super::SettingsEvent, _| {
                if matches!(event, super::SettingsEvent::Close) {
                    events.set(events.get() + 1);
                }
            })
        });
        for (width, height) in [(1140., 760.), (900., 440.)] {
            cx.simulate_resize(size(px(width), px(height)));
            let mut reference = None;
            for entry in PANES {
                page.update(cx, |page, cx| page.show(entry.pane, cx));
                cx.run_until_parked();
                assert_eq!(page.read_with(cx, |page, _| page.pane), entry.pane);
                assert!(cx.debug_bounds("settings-back").is_none(), "duplicate return arrow in {}", entry.label);
                let column = cx.debug_bounds("settings-column").unwrap();
                let title = cx.debug_bounds("settings-title").unwrap();
                let back = cx.debug_bounds("settings-sidebar-back").unwrap();
                let version = cx.debug_bounds("settings-version");
                if entry.pane == super::Pane::About {
                    let version = version.expect("the About pane shows the app version");
                    assert!(version.size.width > px(0.) && version.top() >= title.bottom());
                    assert!(version.left() >= column.left() && version.right() <= column.right());
                } else {
                    assert!(version.is_none(), "unexpected version in {}", entry.label);
                }
                let layout = (column.origin, column.size.width, title.origin, back);
                assert_eq!(*reference.get_or_insert(layout), layout, "{}", entry.label);
                assert_eq!(column.size.width, px((width - 232. - 56.).min(680.)));
                assert_eq!(column.center().x, px((width + 232.) / 2.));
                assert_eq!(title.left(), column.left());
                assert!(back.right() < column.left());

                cx.simulate_event(gpui_kit::ScrollEvent {
                    position: gpui_kit::point(column.center().x, px(400.)),
                    delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-620.))),
                    ..Default::default()
                });
                cx.run_until_parked();
                let moved = cx.debug_bounds("settings-column").unwrap().top() < column.top();
                if entry.pane == super::Pane::Developer {
                    assert!(moved, "the long developer pane must scroll");
                }
                assert_eq!(cx.debug_bounds("settings-sidebar-back"), Some(back), "{}", entry.label);

                if height < 500. {
                    cx.simulate_event(gpui_kit::ScrollEvent {
                        position: gpui_kit::point(px(100.), px(250.)),
                        delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-400.))),
                        ..Default::default()
                    });
                    cx.run_until_parked();
                    assert_eq!(cx.debug_bounds("settings-sidebar-back"), Some(back));
                }
                let before = closes.get();
                let label = cx.debug_bounds("settings-sidebar-label").unwrap();
                assert!(back.right() < label.left());
                cx.simulate_click(label.center(), gpui_kit::Modifiers::none());
                cx.run_until_parked();
                assert_eq!(closes.get(), before, "the settings label must not close {}", entry.label);

                cx.simulate_click(back.center(), gpui_kit::Modifiers::none());
                cx.run_until_parked();
                assert_eq!(closes.get(), before + 1, "back from {}", entry.label);
            }
        }
    }

    #[cfg(debug_assertions)]
    #[gpui_kit::test]
    fn inspecting_agent_rights_preserves_rules_and_respects_account_and_role(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::{AppContext as _, Modifiers, component, px, size};

        cx.update(component::init);
        let mut settings = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let account = super::OpenAccount { id: "demo".into(), name: "Demo".into() };
            let page = cx.new(|cx| super::SettingsPage::new(None, vec![("b".into(), "Projets".into())], Some(account), window, cx));
            page.update(cx, |page, cx| {
                page.show(super::Pane::Developer, cx);
                page.values = json!({
                    "mcp_enabled":true, "mcp_block_when_locked":false,
                    "agent_open_vaults":[{"account_id":"demo","vault_id":"b"}]
                });
                page.engine_vaults = json!([
                    {"id":"a","account_id":"demo","kind":"personal","name":"Personnel","can_manage":true,"access":{"agents":"none"}},
                    {"id":"b","account_id":"demo","kind":"shared","name":"Projets","role":"owner","can_manage":true,"access":{"agents":"read"}},
                    {"id":"c","account_id":"other","kind":"shared","name":"Other","can_manage":true,"access":{"agents":"write"}},
                    {"id":"d","account_id":"demo","kind":"shared","name":"Équipe","role":"autofill","can_manage":false,"access":{"agents":"write"}}
                ]);
            });
            settings = Some(page.clone());
            component::Root::new(page, window, cx)
        });
        let page = settings.unwrap();
        for permission in vault_desktop_engine::mcp_policy::Permission::ALL {
            assert!(crate::language::has_translation(permission.label()));
        }
        let rights = |page: &super::SettingsPage| (page.values.clone(), page.engine_vaults.clone());
        let before = page.read_with(cx, |page, _| rights(page));
        cx.simulate_resize(size(px(960.), px(820.)));
        cx.run_until_parked();
        assert!(cx.debug_bounds("agent-table").is_none());
        let tab = cx.debug_bounds("project-tab-1").unwrap();
        cx.simulate_click(tab.center(), Modifiers::none());
        cx.run_until_parked();
        assert!(cx.debug_bounds("agent-table").is_some());
        assert!(cx.debug_bounds("agent-rule-0").is_some());
        assert!(cx.debug_bounds("agent-locked-0").is_none());
        assert!(cx.debug_bounds("agent-locked-1").is_some());
        assert!(cx.debug_bounds("agent-rule-2").is_none());
        assert!(cx.debug_bounds("agent-locked-2").is_none());
        assert!(cx.debug_bounds("agent-rule-3").is_none());
        assert!(cx.debug_bounds("agent-locked-3").is_none());
        assert!(page.read_with(cx, |page, _| page.allows_projects("b") && !page.allows_projects("d")));
        page.update(cx, |page, cx| { page.loading = true; cx.notify(); });
        cx.run_until_parked();
        let toggle = cx.debug_bounds("agent-toggle-mcp_enabled").unwrap();
        cx.simulate_click(toggle.center(), Modifiers::none());
        cx.run_until_parked();
        assert!(page.read_with(cx, |page, _| page.problem.is_none() && page.busy.is_none()));
        page.update(cx, |page, cx| { page.loading = false; cx.notify(); });
        cx.run_until_parked();
        let row = cx.debug_bounds("agent-rule-1").unwrap();
        cx.simulate_click(row.center(), Modifiers::none());
        cx.run_until_parked();
        let selected = cx.debug_bounds("agent-choice-1").unwrap();
        cx.simulate_click(selected.center(), Modifiers::none());
        cx.run_until_parked();
        assert!(cx.debug_bounds("agent-choice-1").is_none());
        assert_eq!(before, page.read_with(cx, |page, _| rights(page)));
        assert!(page.read_with(cx, |page, _| page.problem.is_none() && page.busy.is_none()));
    }

    #[test]
    fn sidebar_shortcuts_migrate_and_can_be_completely_hidden() {
        let mut old = json!(Settings::default());
        old.as_object_mut().unwrap().remove("sidebar_categories");
        let restored: Settings = serde_json::from_value(old).unwrap();
        assert_eq!(restored.sidebar_categories, ["card"]);
        let cleared = logic::merged(json!(restored), &json!({"sidebar_categories":{"card":false}})).unwrap();
        assert!(cleared.sidebar_categories.is_empty());
        assert!(logic::merged(json!(cleared), &json!({"sidebar_categories":{"unknown":true}})).is_err());
        assert!(logic::merged(json!(cleared), &json!({"sidebar_categories":{"card":"true"}})).is_err());
    }

    #[test]
    fn every_row_names_a_setting_of_the_kind_it_saves() {
        let defaults = json!(Settings::default());
        for entry in &PANES {
            for row in sections(entry.pane).iter().flat_map(|section| &section.rows) {
                match row {
                    Row::Toggle { key, .. } => assert!(defaults[*key].is_boolean(), "{key} is not a switch"),
                    Row::Choice { key, choices: Choices::Fixed(fixed), needs, .. } => {
                        assert!(!defaults[*key].is_null(), "{key} is not a setting");
                        // The value a new install starts with is one of the choices offered.
                        assert!(fixed.iter().any(|(pick, _)| pick.value() == defaults[*key]), "{key} starts outside its choices");
                        for (pick, _) in *fixed {
                            changed(defaults.clone(), key, pick.value()).unwrap();
                        }
                        // What a choice waits for is a switch.
                        assert!(needs.is_none_or(|needed| defaults[needed].is_boolean()), "{key} waits for something that is not a switch");
                    }
                    Row::Choice { key, choices: Choices::Vaults, .. } => assert_eq!(defaults[*key], "suggest"),
                    Row::Touch => assert!(defaults["unlock_with_touch_id"].is_boolean()),
                    Row::Density => {
                        assert_eq!(defaults["density"], "comfortable");
                        changed(defaults.clone(), "density", json!("compact")).unwrap();
                    }
                    Row::Shortcut(kind) => {
                        let enable = json!({"sidebar_categories": {kind.key(): true}});
                        let enabled = logic::merged(defaults.clone(), &enable).unwrap();
                        assert!(enabled.sidebar_categories.iter().any(|key| key == kind.key()));
                        let disable = json!({"sidebar_categories": {kind.key(): false}});
                        let disabled = logic::merged(json!(enabled), &disable).unwrap();
                        assert!(!disabled.sidebar_categories.iter().any(|key| key == kind.key()));
                        assert_eq!(disabled.sidebar_categories.contains(&"card".into()), kind.key() != "card");
                    }
                    Row::Zoom => {
                        assert_eq!(defaults["ui_zoom"], 100);
                        changed(defaults.clone(), "ui_zoom", json!(110)).unwrap();
                    }
                }
            }
        }
    }

    #[test]
    fn the_panes_of_an_account_are_the_only_ones_that_need_one_and_each_pane_is_listed_once() {
        let needing: Vec<&str> = PANES.iter().filter(|entry| entry.needs_account).map(|entry| entry.label).collect();
        assert_eq!(needing, ["Mon compte", "Organisation", "Sauvegarde"]);
        for entry in &PANES {
            assert_eq!(PANES.iter().filter(|other| other.pane == entry.pane).count(), 1, "{} is listed twice", entry.label);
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
