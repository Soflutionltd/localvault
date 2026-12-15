//! The accounts of this computer, over the whole window: their list, the name, the e-mail and
//! the colour of each, a new account or one joined with a pairing code, an account taken off the
//! list, and the window that gives an account back with its recovery code or from a guardian.
//! The texts are those of the shipped app's `drawAccountsModal()`, `drawAddAccountModal()`, its
//! account settings and its lock screen.
//!
//! This window shows one account at a time. The backend opens the account it creates, joins or
//! recovers, and may open the linked ones behind it: each of them is closed again for the
//! backend as soon as the command is over, and is opened here with its password when chosen.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::component::input::{Escape, InputEvent, InputState, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::Value;
use vault_desktop_engine::{Command, linked_accounts_opening, needs_new_device_code};
use zeroize::Zeroizing;

use crate::accounts::shipped_app_running;
use crate::devices_page::{
    Listing, NO_ENGINE, actions, button, close_button, code_area, content, dialog, field, field_label, group, group_title,
    note, problem, sidebar, sidebar_back, sidebar_row, veil,
};
use crate::engine::Engine;
use crate::main_screen::initials;
use crate::settings::PRIMARY_ACCOUNT_ID;
use crate::ui::{
    accent_color, surface_color, subtle_color, window_color, BORDER_ALPHA, ButtonTone, danger_color, FONT_MONO, FONT_SANS, ink_color,
    secondary_color, neutral_tint, icon, icon_button, paths, rgba_hex, shadow, tracked,
};

const SHIPPED_APP_OPEN: &str = "LocalVault est ouvert : quittez-le avant de modifier les comptes ici.";
const OK_GREEN: u32 = 0x16a34a;
const WEAK_RED: u32 = 0xdc2626;

/// `.pav-*`: the colours an account can take, with the two ends of their gradient.
const COLORS: [(&str, &str, u32, u32); 6] = [
    ("blue", "Bleu", 0x2563eb, 0x3b82f6),
    ("indigo", "Indigo", 0x4f46e5, 0x6366f1),
    ("emerald", "Vert", 0x059669, 0x10b981),
    ("amber", "Ambre", 0xd97706, 0xf59e0b),
    ("rose", "Rose", 0xe11d48, 0xf43f5e),
    ("slate", "Ardoise", 0x334155, 0x475569),
];
/// The order of the colours when an account is added, as the shipped app lays them out.
const NEW_ACCOUNT_COLORS: [&str; 6] = ["indigo", "emerald", "amber", "rose", "blue", "slate"];

// ---- What the backend answers and the rules of the forms, without drawing ------------------

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().trim().to_string()
}

/// One account of this computer, in the answer of `Status`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountRow {
    pub id: String,
    pub name: String,
    pub email: String,
    pub color: String,
    pub path: String,
    /// Open for the backend.
    pub unlocked: bool,
    pub has_recovery_code: bool,
    pub touch_id: bool,
}

/// The accounts whose vault file exists, in the order of the settings.
pub fn accounts_of(status: &Value) -> Vec<AccountRow> {
    let rows = status["accounts"].as_array().map(Vec::as_slice).unwrap_or_default();
    rows.iter()
        .filter(|row| row["exists"].as_bool().unwrap_or(false))
        .map(|row| {
            let (name, color) = (text(&row["name"]), text(&row["color"]));
            AccountRow {
                id: text(&row["id"]),
                name: if name.is_empty() { "Compte".into() } else { name },
                email: text(&row["email"]),
                color: if color.is_empty() { "blue".into() } else { color },
                path: text(&row["path"]),
                unlocked: row["unlocked"].as_bool().unwrap_or(false),
                has_recovery_code: row["has_recovery_code"].as_bool().unwrap_or(false),
                touch_id: row["touch_id"].as_bool().unwrap_or(false),
            }
        })
        .collect()
}

/// The accounts the backend holds open besides the one this window shows.
pub fn open_elsewhere(status: &Value, keep: Option<&str>) -> Vec<String> {
    let rows = status["accounts"].as_array().map(Vec::as_slice).unwrap_or_default();
    rows.iter()
        .filter(|row| row["unlocked"].as_bool().unwrap_or(false))
        .map(|row| text(&row["id"]))
        .filter(|id| !id.is_empty() && Some(id.as_str()) != keep)
        .collect()
}

/// Closes, for the backend, every account but the one this window shows: those the last command
/// opened (`opened`), and those an unlock opens behind it. Blocks until they are closed: call it
/// off the window's thread.
pub fn close_others(engine: &Engine, keep: Option<&str>, opened: &[&str]) {
    for _ in 0..1200 {
        if !linked_accounts_opening() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut closing: Vec<String> = opened.iter().filter(|id| Some(**id) != keep).map(|id| (*id).to_string()).collect();
    if let Ok(status) = engine.run(Command::Status) {
        closing.extend(open_elsewhere(&status, keep));
    }
    closing.sort();
    closing.dedup();
    for account_id in closing.iter().filter(|id| !id.is_empty()) {
        engine.lock(account_id);
    }
    engine.wait_closed();
}

/// `isValidLocalEmail()`: something, an at sign, a domain with a dot and two characters after it.
pub fn is_valid_email(raw: &str) -> bool {
    let clean = raw.trim();
    if clean.chars().any(char::is_whitespace) {
        return false;
    }
    let mut parts = clean.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let domain: Vec<char> = domain.chars().collect();
    !local.is_empty() && domain.iter().enumerate().any(|(index, character)| *character == '.' && index >= 1 && domain.len() - index > 2)
}

/// How strong a password is, by the six points of the shipped app's `evaluatePasswordStrength()`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strength {
    pub label: &'static str,
    pub color: u32,
    pub ratio: f32,
    /// Good or strong: enough for a master password of 12 characters or more.
    pub solid: bool,
}

pub fn strength(password: &str) -> Option<Strength> {
    if password.is_empty() {
        return None;
    }
    let length = password.chars().count();
    let has = |test: fn(&char) -> bool| password.chars().any(|character| test(&character));
    let score = [
        length >= 8,
        length >= 12,
        length >= 16,
        has(char::is_ascii_lowercase) && has(char::is_ascii_uppercase),
        has(char::is_ascii_digit),
        has(|character| !character.is_ascii_alphanumeric()),
    ]
    .into_iter()
    .filter(|point| *point)
    .count();
    Some(match score {
        5.. => Strength { label: "Fort", color: OK_GREEN, ratio: 1., solid: true },
        4 => Strength { label: "Bon", color: 0x0284c7, ratio: 0.78, solid: true },
        3 => Strength { label: "Moyen", color: 0xd97706, ratio: 0.52, solid: false },
        _ => Strength { label: "Faible", color: WEAK_RED, ratio: 0.25, solid: false },
    })
}

/// `isSolidMasterPassword()`.
pub fn is_solid_master_password(password: &str) -> bool {
    password.chars().count() >= 12 && strength(password).is_some_and(|strength| strength.solid)
}

/// What keeps a new account from being created, in the order the shipped app checks it.
pub fn create_problem(name: &str, email: &str, password: &str, confirm: &str) -> Option<&'static str> {
    if name.trim().is_empty() {
        Some("Le nom du compte est requis.")
    } else if !is_valid_email(email) {
        Some("Saisissez une adresse e-mail valide.")
    } else if !is_solid_master_password(password) {
        Some("Choisissez un mot de passe solide (12+ caractères, niveau Bon ou Fort).")
    } else if password != confirm {
        Some("Les deux mots de passe doivent être identiques.")
    } else {
        None
    }
}

/// What keeps the name and the e-mail of an account from being saved.
pub fn edit_problem(name: &str, email: &str) -> Option<&'static str> {
    if name.trim().is_empty() {
        Some("Le nom du compte ne peut pas être vide.")
    } else if !email.trim().is_empty() && !is_valid_email(email) {
        Some("Format d'adresse e-mail invalide (ex. nom@domaine.fr).")
    } else {
        None
    }
}

/// What keeps a recovery code from being tried.
pub fn recovery_problem(code: &str, password: &str, confirm: &str) -> Option<&'static str> {
    if code.trim().is_empty() {
        Some("Saisissez votre code de récupération.")
    } else if password.chars().count() < 8 {
        Some("Le nouveau mot de passe doit contenir au moins 8 caractères.")
    } else if password != confirm {
        Some("Les deux mots de passe ne correspondent pas.")
    } else {
        None
    }
}

// ---- Pieces --------------------------------------------------------------------------------

/// `.profile-avatar.pav-*`: the two letters of an account on its colour.
pub(crate) fn avatar(name: &str, color: &str, size: f32) -> Div {
    let (_, _, from, to) = COLORS.iter().find(|(key, ..)| *key == color).copied().unwrap_or(COLORS[0]);
    let large = size > 30.;
    div()
        .size(px(size))
        .flex_none()
        .rounded(px(if large { 12. } else { 8. }))
        .bg(linear_gradient(155., linear_color_stop(rgb(from), 0.), linear_color_stop(rgb(to), 1.)))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(if large { 15. } else { 11. }))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(0xffffff))
        .child(tracked(&initials(name), if large { 0.3 } else { 0.22 }))
}

/// `.color-swatch`: a disc of one colour, ringed when it is the chosen one.
fn swatch(id: impl Into<ElementId>, color: &str, chosen: bool) -> Stateful<Div> {
    let (_, _, from, to) = COLORS.iter().find(|(key, ..)| *key == color).copied().unwrap_or(COLORS[0]);
    div()
        .id(id)
        .size(px(34.))
        .flex_none()
        .rounded_full()
        .border_2()
        .border_color(if chosen { rgb(accent_color()).into() } else { neutral_tint(0.) })
        .flex()
        .items_center()
        .justify_center()
        .child(div().size(px(26.)).rounded_full().bg(linear_gradient(155., linear_color_stop(rgb(from), 0.), linear_color_stop(rgb(to), 1.))))
}

/// A password field with the eye that shows what is typed.
fn password_field(id: &'static str, state: &Entity<InputState>, revealed: bool) -> (Div, Stateful<Div>) {
    (field(state), icon_button(id, if revealed { paths::EYE_OFF } else { paths::EYE }, 16., secondary_color()))
}

/// `.segmented`: two choices side by side, the chosen one raised.
fn segment(id: &'static str, label: &'static str, chosen: bool) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(29.))
        .px(px(12.))
        .rounded(px(7.))
        .flex()
        .items_center()
        .text_size(px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(if chosen { ink_color() } else { secondary_color() }))
        .when(chosen, |segment| segment.bg(rgb(surface_color())).shadow(shadow(1., 3., 0.12)))
        .child(label)
}

fn segmented() -> Div {
    div().flex().flex_none().p(px(3.)).gap(px(2.)).rounded(px(9.)).bg(rgb(subtle_color()))
}

/// `.check-inline` and the switches of the forms: a box, ticked or not, and its text.
fn check(id: &'static str, on: bool, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(8.))
        .text_size(px(13.))
        .child(
            div()
                .size(px(17.))
                .flex_none()
                .rounded(px(5.))
                .border_1()
                .border_color(if on { rgb(accent_color()).into() } else { neutral_tint(0.3) })
                .bg(if on { rgb(accent_color()) } else { rgb(surface_color()) })
                .flex()
                .items_center()
                .justify_center()
                .when(on, |tick| tick.child(icon(paths::CHECK, 12., 0xffffff))),
        )
        .child(label.into())
}

/// `.pwd-meter-wrap`: the bar, what it says, then the rules met or not.
fn strength_block(password: &str, confirm: &str) -> Div {
    let found = strength(password);
    let said: SharedString = match found {
        None => "12 caractères min. recommandés".into(),
        Some(found) if is_solid_master_password(password) => format!("{} ✓", found.label).into(),
        Some(found) => format!("{} (renforcez-le)", found.label).into(),
    };
    let has = |test: fn(&char) -> bool| password.chars().any(|character| test(&character));
    let matches = !password.is_empty() && password == confirm;
    let rules = [
        ("12+ caractères", password.chars().count() >= 12),
        ("Maj. & min.", has(char::is_ascii_lowercase) && has(char::is_ascii_uppercase)),
        ("Chiffre", has(char::is_ascii_digit)),
        ("Symbole", has(|character| !character.is_ascii_alphanumeric())),
        (if matches { "Identique ✓" } else { "Identique" }, matches),
    ];
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    div().flex_1().h(px(6.)).rounded_full().bg(rgb(subtle_color())).border_1().border_color(neutral_tint(BORDER_ALPHA)).overflow_hidden().child(
                        div().h_full().rounded_full().w(relative(found.map_or(0., |found| found.ratio))).bg(rgb(found.map_or(secondary_color(), |found| found.color))),
                    ),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(found.map_or(secondary_color(), |found| found.color)))
                        .child(said),
                ),
        )
        .child(div().flex().flex_wrap().gap(px(6.)).children(rules.map(|(rule, met)| {
            let color = if met { OK_GREEN } else { WEAK_RED };
            div()
                .px(px(8.))
                .py(px(2.))
                .rounded_full()
                .border_1()
                .border_color(rgba_hex(color, 0.4))
                .bg(rgba_hex(color, 0.1))
                .text_size(px(11.))
                .text_color(rgb(color))
                .child(rule)
        })))
}

// ---- The window that gives an account back -------------------------------------------------

pub enum RecoveryEvent {
    Close,
    /// The account is the person's again, under this password; it is closed for the backend.
    Done { account_id: String, password: Zeroizing<String> },
}

/// How the account comes back.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Way {
    /// Its recovery code sets a new password.
    Code,
    /// A guardian hands back the encrypted copy they keep.
    Guardian,
}

/// The shipped app's recovery form of the lock screen, and the guardian half of its restore
/// window. `keep` is the account this window shows, which stays open for the backend.
pub struct RecoveryModal {
    engine: Engine,
    account: Option<(String, SharedString)>,
    keep: Option<String>,
    guardian: bool,
    way: Way,
    code: Entity<InputState>,
    new_password: Entity<InputState>,
    confirm: Entity<InputState>,
    restore_code: Entity<TextareaState>,
    /// For a guardian's copy: opened with the recovery code of the emergency kit, not the password.
    with_kit: bool,
    passphrase: Entity<InputState>,
    kit_code: Entity<InputState>,
    kit_password: Entity<InputState>,
    remember: bool,
    biometric: bool,
    biometric_label: SharedString,
    error: Option<SharedString>,
    busy: bool,
    focus: FocusHandle,
}

impl EventEmitter<RecoveryEvent> for RecoveryModal {}

impl RecoveryModal {
    /// `account` is the one whose recovery code is asked for, when it has one; `guardian` offers
    /// the copy kept by a guardian, which replaces the main account of this computer.
    pub fn new(
        engine: Engine,
        account: Option<(String, SharedString)>,
        keep: Option<String>,
        guardian: bool,
        way: Way,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let line = |placeholder: &'static str, masked: bool, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).masked(masked))
        };
        let modal = Self {
            way: if account.is_none() { Way::Guardian } else { way },
            code: line("LV-XXXX-XXXX-XXXX-…", false, window, cx),
            new_password: line("8 caractères minimum", true, window, cx),
            confirm: line("Confirmer", true, window, cx),
            restore_code: cx.new(|cx| {
                TextareaState::new(window, cx).rows(3).placeholder("Collez ici le code de restauration affiché par votre proche gardien…")
            }),
            with_kit: false,
            passphrase: line("Mot de passe (ou phrase de sauvegarde)", true, window, cx),
            kit_code: line("Code de récupération (LV-XXXX-XXXX-…)", false, window, cx),
            kit_password: line("Nouveau mot de passe (8 caractères min.)", true, window, cx),
            remember: false,
            biometric: false,
            biometric_label: "Touch ID".into(),
            error: None,
            busy: false,
            focus: cx.focus_handle(),
            engine,
            account,
            keep,
            guardian,
        };
        let (engine, account_id) = (modal.engine.clone(), modal.account.as_ref().map(|(id, _)| id.clone()));
        let reading = cx.background_spawn(async move { engine.run(Command::Status) });
        cx.spawn(async move |this, cx| {
            let status = reading.await;
            this.update(cx, |this, cx| {
                if let Ok(status) = status {
                    this.biometric = status["biometric_supported"].as_bool().unwrap_or(false);
                    if let Some(label) = status["biometric_short_label"].as_str().filter(|label| !label.is_empty()) {
                        this.biometric_label = label.to_string().into();
                    }
                    let remembered = accounts_of(&status).into_iter().any(|row| Some(&row.id) == account_id.as_ref() && row.touch_id);
                    this.remember = this.biometric && remembered;
                    cx.notify();
                }
            })
        })
        .detach();
        modal
    }

    /// Gives the keyboard to the first field.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        match self.way {
            Way::Code => self.code.update(cx, |state, cx| state.focus(window, cx)),
            Way::Guardian => self.restore_code.update(cx, |state, cx| state.focus(window, cx)),
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        // A recovery on its way finishes first: it either gives the account back or says why not.
        if !self.busy {
            cx.emit(RecoveryEvent::Close);
        }
    }

    fn refuse(&mut self, message: &'static str, cx: &mut Context<Self>) {
        self.error = Some(message.into());
        cx.notify();
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.error = None;
        let read = |state: &Entity<InputState>, cx: &App| Zeroizing::new(state.read(cx).value().to_string());
        let keep = self.keep.clone();
        // What is asked of the backend, the account it gives back and the password that opens it.
        let (command, account_id, password) = match (self.way, &self.account) {
            (Way::Code, Some((account_id, _))) => {
                let (code, password, confirm) = (read(&self.code, cx), read(&self.new_password, cx), read(&self.confirm, cx));
                if let Some(message) = recovery_problem(&code, &password, &confirm) {
                    return self.refuse(message, cx);
                }
                let command = Command::RecoverWithCode {
                    account_id: Some(account_id.clone()),
                    path: None,
                    recovery_code: code.trim().to_string(),
                    new_password: password.to_string(),
                    remember_touch_id: self.remember,
                };
                (command, account_id.clone(), password)
            }
            _ => {
                let restore_qr = self.restore_code.read(cx).value().trim().to_string();
                if restore_qr.is_empty() {
                    return self.refuse("Collez le code de restauration fourni par votre proche gardien.", cx);
                }
                let (passphrase, recovery_code, new_master_password, password) = if self.with_kit {
                    let password = read(&self.kit_password, cx);
                    (None, Some(self.kit_code.read(cx).value().trim().to_string()), Some(password.to_string()), password)
                } else {
                    let password = read(&self.passphrase, cx);
                    (Some(password.to_string()), None, None, password)
                };
                let command = Command::RestoreFromGuardianQr { restore_qr, passphrase, recovery_code, new_master_password, target_path: None };
                (command, PRIMARY_ACCOUNT_ID.to_string(), password)
            }
        };
        self.busy = true;
        cx.notify();
        let (engine, given_back) = (self.engine.clone(), account_id.clone());
        let working = cx.background_spawn(async move {
            // Two programs never write one vault: the shipped app has it while it runs.
            if shipped_app_running() {
                return Err(SHIPPED_APP_OPEN.to_string());
            }
            let answer = engine.run(command);
            close_others(&engine, keep.as_deref(), &[&given_back]);
            match answer {
                // The account is back and wants its two-factor code on this computer: the
                // opening that follows asks for it.
                Err(message) if !needs_new_device_code(&message) => Err(message),
                _ => Ok(()),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let outcome = working.await;
            this.update_in(cx, |this, _, cx| {
                this.busy = false;
                match outcome {
                    Ok(()) => cx.emit(RecoveryEvent::Done { account_id, password }),
                    Err(message) => this.error = Some(message.into()),
                }
                cx.notify();
            })
        })
        .detach();
    }

    fn code_form(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(field_label("Code de récupération"))
            .child(field(&self.code).font_family(FONT_MONO))
            .child(field_label("Nouveau mot de passe"))
            .child(field(&self.new_password))
            .child(field_label("Confirmer le nouveau mot de passe"))
            .child(field(&self.confirm))
            .when(self.biometric, |form| {
                form.child(
                    check("recovery-remember", self.remember, format!("Déverrouiller avec {}", self.biometric_label))
                        .mt(px(4.))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.remember = !this.remember;
                            cx.notify();
                        })),
                )
                .child(note("Met à jour le gestionnaire d'identifiants local avec le nouveau mot de passe."))
            })
    }

    fn guardian_form(&self, cx: &mut Context<Self>) -> Div {
        let kit = |with_kit: bool| {
            cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| {
                this.with_kit = with_kit;
                cx.notify();
            })
        };
        let form = div().flex().flex_col().gap(px(8.)).child(code_area(&self.restore_code)).child(
            actions()
                .child(button("restore-with-password", "Mot de passe", if self.with_kit { ButtonTone::Secondary } else { ButtonTone::Primary }, true).on_click(kit(false)))
                .child(
                    button("restore-with-kit", "Code de récupération (Kit d'urgence)", if self.with_kit { ButtonTone::Primary } else { ButtonTone::Secondary }, true)
                        .on_click(kit(true)),
                ),
        );
        if self.with_kit {
            form.child(field(&self.kit_code).font_family(FONT_MONO)).child(field(&self.kit_password))
        } else {
            form.child(field(&self.passphrase))
        }
    }
}

impl Render for RecoveryModal {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let way = |way: Way| {
            cx.listener(move |this: &mut Self, _: &ClickEvent, window, cx| {
                this.way = way;
                this.error = None;
                this.focus(window, cx);
                cx.notify();
            })
        };
        let title: SharedString = match (self.way, &self.account) {
            (Way::Code, Some((_, name))) => format!("Récupérer {name}").into(),
            _ => "Restaurer une sauvegarde".into(),
        };
        let (submit, working) = match self.way {
            Way::Code => ("Réinitialiser et ouvrir", "Récupération…"),
            Way::Guardian => ("Restaurer et ouvrir le coffre", "Restauration en cours…"),
        };
        let body = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .when(self.guardian && self.account.is_some(), |body| {
                body.child(
                    div().flex().child(
                        segmented()
                            .child(segment("way-code", "Code de récupération", self.way == Way::Code).on_click(way(Way::Code)))
                            .child(segment("way-guardian", "Proche gardien P2P", self.way == Way::Guardian).on_click(way(Way::Guardian))),
                    ),
                )
            })
            .child(match self.way {
                Way::Code => self.code_form(cx),
                Way::Guardian => self.guardian_form(cx),
            })
            .when_some(self.error.clone(), |body, message| body.child(problem(message)))
            .child(
                actions()
                    .justify_end()
                    .child(button("recovery-cancel", "Annuler", ButtonTone::Ghost, !self.busy).on_click(cx.listener(|this, _, _, cx| this.close(cx))))
                    .child(
                        button("recovery-submit", if self.busy { working } else { submit }, ButtonTone::Primary, !self.busy)
                            .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                    ),
            );
        veil("recovery-veil")
            .track_focus(&self.focus)
            .font_family(FONT_SANS)
            .text_color(rgb(ink_color()))
            .on_action(cx.listener(|this, _: &Escape, _, cx| this.close(cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.close(cx);
                }
            }))
            .child(dialog(title, close_button("recovery-close").on_click(cx.listener(|this, _, _, cx| this.close(cx))), body))
    }
}

// ---- The page ------------------------------------------------------------------------------

pub enum AccountsEvent {
    /// The person leaves the page.
    Close,
    /// Something was done: the screen underneath says it.
    Toast(SharedString),
    /// The list of accounts, or the name of one, changed.
    Changed,
    /// Another account is to be shown in the window, which closes the one it shows.
    ShowAccount(String),
    /// The pairing code of the open account is asked for.
    OpenDevices,
}

/// What the page shows first.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Start {
    /// The accounts, the open one first.
    List,
    /// The name, the e-mail and the colour of the open account.
    Profile,
    /// A new account.
    Add,
}

#[derive(Clone, PartialEq, Eq, Debug)]
enum Shown {
    Account(String),
    Add,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hint {
    Fine,
    Wrong,
}

pub struct AccountsPage {
    engine: Option<Engine>,
    /// The account this window shows; none over the demo vault.
    open_id: Option<String>,
    rows: Listing<Vec<AccountRow>>,
    /// Whether this computer has its main account: without it an account can only be joined.
    has_primary: bool,
    biometric: bool,
    biometric_label: SharedString,
    start: Option<Start>,
    shown: Shown,
    name: Entity<InputState>,
    email: Entity<InputState>,
    color: String,
    hint: Option<(SharedString, Hint)>,
    joining: bool,
    create_name: Entity<InputState>,
    create_email: Entity<InputState>,
    create_password: Entity<InputState>,
    create_confirm: Entity<InputState>,
    join_name: Entity<InputState>,
    join_email: Entity<InputState>,
    join_code: Entity<TextareaState>,
    join_password: Entity<InputState>,
    new_color: String,
    revealed: bool,
    remember: bool,
    add_error: Option<SharedString>,
    recovery: Option<(Entity<RecoveryModal>, Subscription)>,
    busy: bool,
    focus: FocusHandle,
    /// Held by each command while it runs: two of them never cross.
    turn: Arc<Mutex<()>>,
    _typing: Vec<Subscription>,
}

impl EventEmitter<AccountsEvent> for AccountsPage {}

impl AccountsPage {
    pub fn new(engine: Option<Engine>, open_id: Option<String>, start: Start, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let line = |placeholder: &'static str, masked: bool, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).masked(masked))
        };
        let name = line("Ex. Compte personnel, Mon entreprise…", false, window, cx);
        let create_name = line("Ex. Entreprise, Équipe, Perso 2…", false, window, cx);
        let create_email = line("equipe@exemple.fr", false, window, cx);
        let create_password = line("Choisir un mot de passe solide (12+ caractères)", true, window, cx);
        let create_confirm = line("Répéter le mot de passe", true, window, cx);
        // What is typed moves the avatar, the strength of the password and the button.
        let typing = [&name, &create_name, &create_email, &create_password, &create_confirm]
            .into_iter()
            .map(|state| cx.subscribe(state, |_, _, _: &InputEvent, cx| cx.notify()))
            .collect();
        let mut page = Self {
            engine,
            open_id,
            rows: Listing::Loading,
            has_primary: true,
            biometric: false,
            biometric_label: "Touch ID sur ce Mac".into(),
            start: Some(start),
            shown: if start == Start::Add { Shown::Add } else { Shown::Account(String::new()) },
            name,
            email: line("prenom@exemple.fr", false, window, cx),
            color: "blue".into(),
            hint: None,
            joining: false,
            create_name,
            create_email,
            create_password,
            create_confirm,
            join_name: line("Ex. Compte Équipe…", false, window, cx),
            join_email: line("contact@exemple.fr (optionnel)", false, window, cx),
            join_code: cx.new(|cx| TextareaState::new(window, cx).rows(3).placeholder("Coller le code d'appairage du compte à rejoindre…")),
            join_password: line("Mot de passe local (8 caractères min.)", true, window, cx),
            new_color: "indigo".into(),
            revealed: false,
            remember: false,
            add_error: None,
            recovery: None,
            busy: false,
            focus: cx.focus_handle(),
            turn: Arc::default(),
            _typing: typing,
        };
        page.reload(window, cx);
        page
    }

    /// Gives the keyboard to the page.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }

    /// Runs one piece of work on the backend, off the window's thread, then hands its outcome
    /// back to the page.
    fn ask<Answer: Send + 'static>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        work: impl FnOnce(&Engine) -> Result<Answer, String> + Send + 'static,
        done: impl FnOnce(&mut Self, Result<Answer, String>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let Some(engine) = self.engine.clone() else {
            done(self, Err(NO_ENGINE.into()), window, cx);
            cx.notify();
            return;
        };
        let turn = self.turn.clone();
        let working = cx.background_spawn(async move {
            let _turn = turn.lock().unwrap_or_else(|err| err.into_inner());
            work(&engine)
        });
        cx.spawn_in(window, async move |this, cx| {
            let outcome = working.await;
            this.update_in(cx, |this, window, cx| {
                done(this, outcome, window, cx);
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ask(window, cx, |engine| engine.run(Command::Status), |this, status, window, cx| this.show_status(status, window, cx));
    }

    /// Shows the answer of `Status`: the accounts, and the one the page was opened for.
    pub fn show_status(&mut self, status: Result<Value, String>, window: &mut Window, cx: &mut Context<Self>) {
        let status = match status {
            Ok(status) => status,
            Err(message) => {
                self.rows = Listing::Failed(message.into());
                return;
            }
        };
        self.has_primary = status["exists"].as_bool().unwrap_or(false);
        self.biometric = status["biometric_supported"].as_bool().unwrap_or(false);
        if let Some(label) = status["biometric_label"].as_str().filter(|label| !label.is_empty()) {
            self.biometric_label = label.to_string().into();
        }
        let rows = accounts_of(&status);
        if self.start.take().is_some() {
            // The first answer: the boxes take what this computer offers.
            self.remember = self.biometric;
            self.joining = !self.has_primary;
            self.new_color = if self.joining { "emerald" } else { "indigo" }.into();
        }
        let known = |id: &str| rows.iter().any(|row| row.id == id);
        let fallback = self.open_id.clone().filter(|id| known(id)).or_else(|| rows.first().map(|row| row.id.clone()));
        let next = match &self.shown {
            Shown::Add => Shown::Add,
            Shown::Account(id) if known(id) => Shown::Account(id.clone()),
            Shown::Account(_) => fallback.map_or(Shown::Add, Shown::Account),
        };
        self.rows = Listing::Ready(rows);
        if next != self.shown || matches!(next, Shown::Account(_)) {
            self.show(next, window, cx);
        }
    }

    fn row(&self, id: &str) -> Option<&AccountRow> {
        match &self.rows {
            Listing::Ready(rows) => rows.iter().find(|row| row.id == id),
            _ => None,
        }
    }

    /// The account shown on the right, for the tests of the screen that opens this page.
    pub fn shown_account(&self) -> Option<&str> {
        match &self.shown {
            Shown::Account(id) if !id.is_empty() => Some(id),
            _ => None,
        }
    }

    fn show(&mut self, shown: Shown, window: &mut Window, cx: &mut Context<Self>) {
        if let Shown::Account(id) = &shown
            && let Some(row) = self.row(id).cloned()
        {
            self.name.update(cx, |state, cx| state.set_value(row.name.clone(), window, cx));
            self.email.update(cx, |state, cx| state.set_value(row.email.clone(), window, cx));
            self.color = row.color;
        }
        if shown != self.shown {
            self.hint = None;
        }
        self.shown = shown;
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Shown::Account(account_id) = self.shown.clone() else {
            return;
        };
        let (name, email) = (self.name.read(cx).value().trim().to_string(), self.email.read(cx).value().trim().to_string());
        if let Some(message) = edit_problem(&name, &email) {
            self.hint = Some((message.into(), Hint::Wrong));
            return cx.notify();
        }
        if std::mem::replace(&mut self.busy, true) {
            return;
        }
        let (color, saved) = (self.color.clone(), name.clone());
        self.ask(
            window,
            cx,
            move |engine| engine.run(Command::UpdateAccount { account_id, name, email, color }),
            move |this, status, window, cx| {
                this.busy = false;
                match status {
                    Ok(status) => {
                        this.show_status(Ok(status), window, cx);
                        this.hint = Some(("Compte enregistré localement.".into(), Hint::Fine));
                        cx.emit(AccountsEvent::Toast(format!("Compte « {saved} » mis à jour.").into()));
                        cx.emit(AccountsEvent::Changed);
                    }
                    Err(message) => this.hint = Some((message.into(), Hint::Wrong)),
                }
            },
        );
    }

    /// Takes an account off the list of this computer; its encrypted file stays on the disk.
    fn remove(&mut self, account_id: String, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.busy, true) {
            return;
        }
        let name = self.row(&account_id).map(|row| row.name.clone()).unwrap_or_default();
        self.ask(
            window,
            cx,
            move |engine| {
                if shipped_app_running() {
                    return Err(SHIPPED_APP_OPEN.to_string());
                }
                engine.run(Command::RemoveAccount { account_id })
            },
            move |this, status, window, cx| {
                this.busy = false;
                match status {
                    Ok(status) => {
                        this.show_status(Ok(status), window, cx);
                        cx.emit(AccountsEvent::Toast(format!("Compte « {name} » retiré de l'application.").into()));
                        cx.emit(AccountsEvent::Changed);
                    }
                    Err(message) => cx.emit(AccountsEvent::Toast(message.into())),
                }
            },
        );
    }

    /// Creates an account, or joins one with the pairing code of another device.
    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.add_error = None;
        let read = |state: &Entity<InputState>, cx: &App| state.read(cx).value().to_string();
        let (color, remember_touch_id, joining) = (self.new_color.clone(), self.biometric && self.remember, self.joining);
        let (command, name) = if joining {
            let (name, email, password) = (read(&self.join_name, cx).trim().to_string(), read(&self.join_email, cx), read(&self.join_password, cx));
            let payload = self.join_code.read(cx).value().trim().to_string();
            if self.has_primary {
                (Command::JoinAccount { name: name.clone(), email, color, password, payload, remember_touch_id }, name)
            } else {
                // The first account of this computer: it becomes its main account.
                let name = if name.is_empty() { "Compte partagé".to_string() } else { name };
                (Command::JoinInitialAccount { name: name.clone(), email, password, payload, remember_touch_id }, name)
            }
        } else {
            let (name, email) = (read(&self.create_name, cx).trim().to_string(), read(&self.create_email, cx).trim().to_string());
            let (password, confirm) = (Zeroizing::new(read(&self.create_password, cx)), Zeroizing::new(read(&self.create_confirm, cx)));
            if let Some(message) = create_problem(&name, &email, &password, &confirm) {
                self.add_error = Some(message.into());
                return cx.notify();
            }
            (Command::AddAccount { name: name.clone(), email, color, password: password.to_string(), remember_touch_id }, name)
        };
        self.busy = true;
        let keep = self.open_id.clone();
        self.ask(
            window,
            cx,
            move |engine| {
                if shipped_app_running() {
                    return Err(SHIPPED_APP_OPEN.to_string());
                }
                let answer = engine.run(command);
                let added = answer.as_ref().ok().map(|answer| {
                    let id = Some(text(&answer["created_account_id"])).filter(|id| !id.is_empty());
                    id.unwrap_or_else(|| text(&answer["joined_account_id"]))
                });
                // The backend opened the new account: this window opens it when it is chosen.
                close_others(engine, keep.as_deref(), &[added.as_deref().unwrap_or_default()]);
                let answer = answer?;
                Ok((added.unwrap_or_default(), answer["applied_ops"].as_u64().unwrap_or(0), engine.run(Command::Status)?))
            },
            move |this, outcome, window, cx| {
                this.busy = false;
                match outcome {
                    Ok((added, applied_ops, status)) => {
                        for state in [&this.create_name, &this.create_email, &this.create_password, &this.create_confirm, &this.join_name, &this.join_email, &this.join_password] {
                            state.update(cx, |state, cx| state.set_value("", window, cx));
                        }
                        this.join_code.update(cx, |state, cx| state.set_value("", window, cx));
                        this.shown = Shown::Account(added.clone());
                        this.show_status(Ok(status), window, cx);
                        cx.emit(AccountsEvent::Toast(
                            if joining {
                                format!("Compte « {name} » rejoint ({applied_ops} opération(s) synchronisée(s)).")
                            } else {
                                format!("Compte « {name} » créé.")
                            }
                            .into(),
                        ));
                        cx.emit(AccountsEvent::Changed);
                        // Over the demo vault no account is shown yet: the new one is.
                        if this.open_id.is_none() && !added.is_empty() {
                            cx.emit(AccountsEvent::ShowAccount(added));
                        }
                    }
                    Err(message) => this.add_error = Some(message.into()),
                }
            },
        );
    }

    fn toggle_reveal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.revealed = !self.revealed;
        let masked = !self.revealed;
        for state in [&self.create_password, &self.create_confirm, &self.join_password] {
            state.update(cx, |state, cx| state.set_masked(masked, window, cx));
        }
        cx.notify();
    }

    /// Opens the window that sets a new password with the recovery code of a locked account.
    fn recover(&mut self, account_id: String, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(engine), Some(row)) = (self.engine.clone(), self.row(&account_id).cloned()) else {
            return;
        };
        let keep = self.open_id.clone();
        let modal = cx.new(|cx| RecoveryModal::new(engine, Some((row.id, row.name.into())), keep, false, Way::Code, window, cx));
        modal.update(cx, |modal, cx| modal.focus(window, cx));
        let watch = cx.subscribe_in(&modal, window, |this, _, event, window, cx| {
            this.recovery = None;
            this.focus(window, cx);
            if matches!(event, RecoveryEvent::Done { .. }) {
                cx.emit(AccountsEvent::Toast("Mot de passe réinitialisé.".into()));
                this.reload(window, cx);
            }
            cx.notify();
        });
        self.recovery = Some((modal, watch));
        cx.notify();
    }

    fn escape(&mut self, cx: &mut Context<Self>) {
        if self.recovery.is_none() {
            cx.emit(AccountsEvent::Close);
        }
    }

    // ---- Drawing ---------------------------------------------------------------------------

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut column = sidebar().child(sidebar_back("accounts-back", "Comptes").on_click(cx.listener(|_, _, _, cx| cx.emit(AccountsEvent::Close))));
        if let Listing::Ready(rows) = &self.rows {
            for (index, row) in rows.iter().enumerate() {
                let id = row.id.clone();
                column = column.child(
                    sidebar_row(("accounts-row", index), self.shown == Shown::Account(row.id.clone()))
                        .child(avatar(&row.name, &row.color, 22.))
                        .child(div().flex_1().min_w_0().truncate().child(SharedString::from(row.name.clone())))
                        .on_click(cx.listener(move |this, _, window, cx| this.show(Shown::Account(id.clone()), window, cx))),
                );
            }
        }
        column.child(
            sidebar_row("accounts-add", self.shown == Shown::Add)
                .text_color(rgb(accent_color()))
                .child(div().size(px(22.)).flex_none().flex().items_center().justify_center().child(icon(paths::PLUS, 15., accent_color())))
                .child(div().flex_1().min_w_0().truncate().child("Ajouter un compte"))
                .on_click(cx.listener(|this, _, window, cx| this.show(Shown::Add, window, cx))),
        )
    }

    fn account_pane(&self, row: &AccountRow, cx: &mut Context<Self>) -> Div {
        let open_here = self.open_id.as_deref() == Some(row.id.as_str());
        let typed = self.name.read(cx).value();
        let shown_name = if typed.trim().is_empty() { "Compte personnel" } else { typed.trim() };
        let mut swatches = div().flex().gap(px(6.));
        for (index, (color, ..)) in COLORS.iter().enumerate() {
            swatches = swatches.child(swatch(("account-color", index), color, self.color == *color).on_click(cx.listener(move |this, _, _, cx| {
                this.color = (*color).to_string();
                cx.notify();
            })));
        }
        let profile = group()
            .child(
                div().flex().items_center().gap(px(12.)).child(avatar(shown_name, &self.color, 44.)).child(
                    div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(group_title("Profil & adresse e-mail")).child(note(
                        "Informations stockées localement pour ce compte, affichées dans le sélecteur et sur son Kit d'urgence PDF.",
                    )),
                ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(12.))
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(6.)).child(field_label("Nom du compte")).child(field(&self.name)))
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(6.)).child(field_label("Adresse e-mail")).child(field(&self.email))),
            )
            .child(match &self.hint {
                Some((message, Hint::Wrong)) => problem(message.clone()),
                Some((message, Hint::Fine)) => note(message.clone()).text_color(rgb(OK_GREEN)),
                None => note("Aucun e-mail de vérification n'est envoyé : LocalVault fonctionne 100 % hors ligne."),
            })
            .child(swatches)
            .child(
                actions().child(
                    button("account-save", "Enregistrer le compte", ButtonTone::Primary, !self.busy)
                        .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                ),
            );

        let id = row.id.clone();
        let mut choices = actions();
        if open_here {
            choices = choices.child(
                button("account-share", "Partager ce compte (QR)", ButtonTone::Secondary, true)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(AccountsEvent::OpenDevices))),
            );
        } else {
            let (shown, recovered) = (id.clone(), id.clone());
            choices = choices.child(
                button("account-open", "Déverrouiller", ButtonTone::Primary, true)
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(AccountsEvent::ShowAccount(shown.clone())))),
            );
            if row.has_recovery_code {
                choices = choices.child(
                    button("account-recover", "Mot de passe oublié ? Utiliser un code de récupération", ButtonTone::Ghost, true)
                        .on_click(cx.listener(move |this, _, window, cx| this.recover(recovered.clone(), window, cx))),
                );
            }
        }
        if row.id != PRIMARY_ACCOUNT_ID && !open_here {
            choices = choices.child(
                button("account-remove", "Retirer", ButtonTone::Danger, !self.busy)
                    .on_click(cx.listener(move |this, _, window, cx| this.remove(id.clone(), window, cx))),
            );
        }
        let state = group()
            .child(group_title(if open_here { "Ouvert dans cette fenêtre" } else { "Verrouillé" }))
            .child(
                div()
                    .px(px(13.))
                    .py(px(11.))
                    .rounded(px(10.))
                    .bg(rgb(subtle_color()))
                    .border_1()
                    .border_color(neutral_tint(BORDER_ALPHA))
                    .font_family(FONT_MONO)
                    .text_size(px(12.))
                    .child(SharedString::from(row.path.clone())),
            )
            .child(choices)
            .when(row.id != PRIMARY_ACCOUNT_ID, |state| {
                state.child(note(if open_here {
                    "Pour retirer ce compte de la liste, ouvrez d'abord un autre compte dans cette fenêtre."
                } else {
                    "Retirer ce compte de la liste (le fichier chiffré sur disque reste conservé)"
                }))
            });
        div().flex().flex_col().gap(px(12.)).child(profile).child(state)
    }

    fn add_pane(&self, cx: &mut Context<Self>) -> Div {
        let joining = self.joining;
        let tab = |joining: bool| {
            cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| {
                this.joining = joining;
                this.new_color = if joining { "emerald" } else { "indigo" }.into();
                this.add_error = None;
                cx.notify();
            })
        };
        let eye = |id: &'static str, state: &Entity<InputState>| {
            let (field, eye) = password_field(id, state, self.revealed);
            div().flex().items_center().gap(px(6.)).child(field.flex_1().min_w_0()).child(eye.on_click(cx.listener(|this, _, window, cx| this.toggle_reveal(window, cx))))
        };
        let mut swatches = div().flex().gap(px(6.));
        for (index, color) in NEW_ACCOUNT_COLORS.iter().enumerate() {
            swatches = swatches.child(swatch(("new-color", index), color, self.new_color == *color).on_click(cx.listener(move |this, _, _, cx| {
                this.new_color = (*color).to_string();
                cx.notify();
            })));
        }
        let mut form = group().gap(px(8.));
        // Without its main account, this computer can only join an account that exists.
        if self.has_primary {
            form = form.child(
                div().flex().mb(px(4.)).child(
                    segmented()
                        .child(segment("add-create", "Créer un compte local", !joining).on_click(tab(false)))
                        .child(segment("add-join", "Rejoindre un compte partagé", joining).on_click(tab(true))),
                ),
            );
        }
        form = form.child(note(if joining {
            "Rejoignez un compte existant (par exemple celui d'une entreprise ou d'un partenaire) en collant le code d'appairage affiché dans « Configurer un autre appareil » sur l'autre appareil."
        } else {
            "Crée un compte isolé avec sa propre base chiffrée, sa clé de secours PDF et son propre dossier Drive de synchro (partageable à distance)."
        }));
        let ready;
        if joining {
            ready = true;
            form = form
                .child(field_label("Nom du compte"))
                .child(field(&self.join_name))
                .child(field_label("Email (optionnel)"))
                .child(field(&self.join_email))
                .child(field_label("Couleur"))
                .child(swatches)
                .child(field_label("Code d'appairage"))
                .child(code_area(&self.join_code))
                .child(field_label("Mot de passe local"))
                .child(eye("join-eye", &self.join_password));
        } else {
            let (email, password, confirm) =
                (self.create_email.read(cx).value(), self.create_password.read(cx).value(), self.create_confirm.read(cx).value());
            ready = create_problem(&self.create_name.read(cx).value(), &email, &password, &confirm).is_none();
            let email = email.trim();
            form = form
                .child(field_label("Nom du compte"))
                .child(field(&self.create_name))
                .child(field_label("Adresse e-mail"))
                .child(field(&self.create_email))
                .child(if email.is_empty() {
                    note("Utilisée localement et inscrite sur le Kit d'urgence PDF du compte. Aucun e-mail envoyé.")
                } else if is_valid_email(email) {
                    note("Adresse valide (stockée localement et sur le Kit d'urgence PDF).").text_color(rgb(OK_GREEN))
                } else {
                    note("Format d'adresse e-mail invalide (ex. nom@domaine.fr).").text_color(rgb(danger_color()))
                })
                .child(field_label("Couleur"))
                .child(swatches)
                .child(field_label("Mot de passe"))
                .child(eye("create-eye", &self.create_password))
                .child(strength_block(&password, &confirm))
                .child(field_label("Confirmer le mot de passe"))
                .child(eye("confirm-eye", &self.create_confirm));
        }
        let (label, working) = if joining { ("Rejoindre et synchroniser", "Connexion…") } else { ("Créer et sécuriser le compte →", "Création du compte…") };
        form.when(self.biometric, |form| {
            form.child(check("add-remember", self.remember, format!("Mémoriser avec {}", self.biometric_label)).mt(px(4.)).on_click(cx.listener(
                |this, _, _, cx| {
                    this.remember = !this.remember;
                    cx.notify();
                },
            )))
        })
        .when_some(self.add_error.clone(), |form, message| form.child(problem(message)))
        .child(
            actions().mt(px(6.)).justify_end().child(
                button("add-submit", if self.busy { working } else { label }, ButtonTone::Primary, ready && !self.busy)
                    .on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
            ),
        )
    }
}

impl Render for AccountsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (title, body): (SharedString, Div) = match (&self.rows, &self.shown) {
            _ if self.engine.is_none() => ("Comptes".into(), group().child(problem(NO_ENGINE))),
            (Listing::Failed(message), _) => ("Comptes".into(), group().child(problem(message.clone()))),
            (_, Shown::Add) => ("Ajouter un compte".into(), self.add_pane(cx)),
            (Listing::Ready(_), Shown::Account(id)) => match self.row(id) {
                Some(row) => (row.name.clone().into(), self.account_pane(row, cx)),
                None => ("Comptes".into(), group().child(note("Aucun compte sur cet ordinateur pour le moment."))),
            },
            (Listing::Loading, _) => ("Comptes".into(), group().child(note("Chargement des comptes…"))),
        };
        div()
            .size_full()
            .relative()
            .flex()
            .track_focus(&self.focus)
            // Escape reaches here as a key when no field has the caret, as a field's action otherwise.
            .on_action(cx.listener(|this, _: &Escape, _, cx| this.escape(cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.escape(cx);
                }
            }))
            .font_family(FONT_SANS)
            .bg(rgb(window_color()))
            .text_color(rgb(ink_color()))
            // A click here is not a click outside a menu of the screen underneath.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(self.sidebar(cx))
            .child(content("accounts-content", title, body))
            .when_some(self.recovery.as_ref(), |page, (modal, _)| page.child(modal.clone()))
    }
}

#[cfg(test)]
mod tests {
    // Named one by one: the interface kit exports a `test` attribute of its own.
    use super::{
        accounts_of, create_problem, edit_problem, is_solid_master_password, is_valid_email, open_elsewhere, recovery_problem,
        strength,
    };
    use serde_json::json;

    fn status() -> serde_json::Value {
        json!({ "exists": true, "accounts": [
            { "id": "primary", "name": "Camille Martin", "email": "camille@exemple.fr", "color": "blue", "path": "/home/vault.db",
              "exists": true, "unlocked": true, "has_recovery_code": true, "touch_id": true },
            { "id": "acc-1", "name": "", "email": "", "color": "", "path": "/home/acc-1/vault.db", "exists": true, "unlocked": true },
            { "id": "acc-2", "name": "Équipe", "color": "rose", "path": "/home/acc-2/vault.db", "exists": true, "unlocked": false },
            { "id": "acc-3", "name": "Fichier parti", "path": "/home/acc-3/vault.db", "exists": false, "unlocked": false },
        ] })
    }

    #[test]
    fn the_accounts_listed_are_those_whose_file_exists_with_a_name_and_a_colour() {
        let rows = accounts_of(&status());
        assert_eq!(rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(), ["primary", "acc-1", "acc-2"]);
        assert!(rows[0].unlocked && rows[0].has_recovery_code && rows[0].touch_id);
        assert_eq!((rows[1].name.as_str(), rows[1].color.as_str(), rows[1].has_recovery_code), ("Compte", "blue", false));
        assert_eq!((rows[2].color.as_str(), rows[2].unlocked), ("rose", false));
        assert!(accounts_of(&json!({})).is_empty());
    }

    #[test]
    fn only_the_account_the_window_shows_stays_open_for_the_backend() {
        assert_eq!(open_elsewhere(&status(), Some("primary")), ["acc-1"]);
        assert_eq!(open_elsewhere(&status(), Some("acc-1")), ["primary"]);
        assert_eq!(open_elsewhere(&status(), None), ["primary", "acc-1"]);
    }

    #[test]
    fn an_e_mail_needs_a_name_one_at_sign_and_a_domain_with_a_dot() {
        for fine in ["camille@exemple.fr", " camille.martin@mail.exemple.fr ", "c@e.fr", "c@a.b.cd"] {
            assert!(is_valid_email(fine), "{fine}");
        }
        for wrong in ["", "camille", "camille@exemple", "@exemple.fr", "camille@.fr", "camille@exemple.f", "ca mille@exemple.fr", "a@b@exemple.fr"] {
            assert!(!is_valid_email(wrong), "{wrong}");
        }
    }

    #[test]
    fn a_master_password_is_solid_from_twelve_characters_and_four_points() {
        assert_eq!(strength(""), None);
        assert_eq!(strength("abc").map(|found| found.label), Some("Faible"));
        assert_eq!(strength("abcdefgh1234").map(|found| found.label), Some("Moyen"));
        assert_eq!(strength("Abcdefgh1234").map(|found| found.label), Some("Bon"));
        assert_eq!(strength("Abcdefgh1234!").map(|found| (found.label, found.ratio)), Some(("Fort", 1.)));
        assert!(!is_solid_master_password("abcdefgh1234"));
        assert!(is_solid_master_password("Abcdefgh1234"));
        // Four points on eleven characters are not enough.
        assert_eq!(strength("Abcdefg123!").map(|found| found.label), Some("Bon"));
        assert!(!is_solid_master_password("Abcdefg123!"));
    }

    #[test]
    fn the_forms_say_what_is_missing_in_the_order_of_their_fields() {
        let solid = "Tournesol-Vert-42";
        assert_eq!(create_problem(" ", "camille@exemple.fr", solid, solid), Some("Le nom du compte est requis."));
        assert_eq!(create_problem("Équipe", "camille", solid, solid), Some("Saisissez une adresse e-mail valide."));
        assert_eq!(
            create_problem("Équipe", "camille@exemple.fr", "court", "court"),
            Some("Choisissez un mot de passe solide (12+ caractères, niveau Bon ou Fort).")
        );
        assert_eq!(create_problem("Équipe", "camille@exemple.fr", solid, "autre"), Some("Les deux mots de passe doivent être identiques."));
        assert_eq!(create_problem("Équipe", "camille@exemple.fr", solid, solid), None);

        assert_eq!(edit_problem("", ""), Some("Le nom du compte ne peut pas être vide."));
        assert_eq!(edit_problem("Camille", "camille@"), Some("Format d'adresse e-mail invalide (ex. nom@domaine.fr)."));
        assert_eq!(edit_problem("Camille", " "), None);
        assert_eq!(edit_problem("Camille", "camille@exemple.fr"), None);

        assert_eq!(recovery_problem(" ", "12345678", "12345678"), Some("Saisissez votre code de récupération."));
        assert_eq!(recovery_problem("LV-1", "1234567", "1234567"), Some("Le nouveau mot de passe doit contenir au moins 8 caractères."));
        assert_eq!(recovery_problem("LV-1", "12345678", "12345679"), Some("Les deux mots de passe ne correspondent pas."));
        assert_eq!(recovery_problem("LV-1", "12345678", "12345678"), None);
    }
}
