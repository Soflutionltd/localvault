//! The devices of the open account, over the whole window: the pairing QR code and the code
//! received from another device, the paired devices, the sync folder and the guardians. The
//! texts and the order are those of the shipped app's "Appareillage", "Avancé" and "Sauvegarde"
//! panes; every action goes through the backend, on the account this window opened.

use std::sync::{Arc, Mutex};

use chrono::{Datelike, Local, TimeZone, Timelike};
use gpui_kit::component::input::{Escape, InputState, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::Value;
use vault_desktop_engine::Command;

use crate::editor::bare_input;
use crate::engine::Engine;
use crate::ui::{
    accent_color, ACTIVE_ALPHA, surface_color, subtle_color, window_color, BORDER_ALPHA, BORDER_STRONG_ALPHA,
    ButtonTone, danger_color, FONT_MONO, FONT_SANS, HOVER_ALPHA, ink_color, secondary_color, tertiary_color, neutral_tint,
    icon, icon_button, modal_shadow, paths, rgba_hex, small_button,
};

pub(crate) const NO_ENGINE: &str = "Le moteur n'est pas démarré : rien ne peut être lu ni enregistré ici.";
const NO_ACCOUNT: &str =
    "Le coffre de démonstration ne se synchronise pas : ouvrez un compte pour configurer ses appareils.";
const SUCCESS: u32 = 0x1e8e5a;

// ---- What the backend answers, read without drawing ----------------------------------------

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().trim().to_string()
}

/// A device paired with the account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peer {
    pub endpoint_id: String,
    pub name: String,
}

impl Peer {
    /// The start of its identifier, as the shipped app shows it under the name.
    pub fn short_id(&self) -> String {
        format!("{}…", self.endpoint_id.chars().take(18).collect::<String>())
    }
}

/// The answer of `PeerSummaries`.
pub fn peers_of(answer: &Value) -> Vec<Peer> {
    let rows = answer.as_array().map(Vec::as_slice).unwrap_or_default();
    rows.iter()
        .map(|row| {
            let name = text(&row["device_name"]);
            Peer {
                endpoint_id: text(&row["endpoint_id"]),
                name: if name.is_empty() { "Appareil LocalVault".into() } else { name },
            }
        })
        .collect()
}

/// The answer of `PairingQr`: the code, or the proof the account wants first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QrAnswer {
    NeedsProof { account_id: Option<String>, has_totp: bool },
    Ready { payload: String, svg: String },
}

pub fn qr_answer(answer: &Value) -> Result<QrAnswer, String> {
    if answer["needs_proof"].as_bool().unwrap_or(false) {
        let account_id = Some(text(&answer["account_id"])).filter(|id| !id.is_empty());
        return Ok(QrAnswer::NeedsProof { account_id, has_totp: answer["has_totp"].as_bool().unwrap_or(false) });
    }
    let (payload, svg) = (text(&answer["payload"]), text(&answer["svg"]));
    if payload.is_empty() || svg.is_empty() {
        return Err("Code QR illisible.".into());
    }
    Ok(QrAnswer::Ready { payload, svg })
}

/// The six digits of a two-factor code, whatever was typed around them.
pub fn proof_digits(typed: &str) -> Result<String, &'static str> {
    let digits: String = typed.chars().filter(char::is_ascii_digit).collect();
    if digits.len() == 6 { Ok(digits) } else { Err("Saisissez le code 2FA à 6 chiffres.") }
}

/// A cloud folder found on this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Provider {
    pub label: String,
    pub root: String,
    pub path: String,
}

impl Provider {
    /// Whether the sync folder of the account sits in this cloud.
    pub fn holds(&self, folder: &str) -> bool {
        folder_inside_root(folder, &self.root) || (!folder.is_empty() && folder == self.path)
    }
}

fn folder_inside_root(folder: &str, root: &str) -> bool {
    let (folder, root) = (folder.trim_end_matches('/'), root.trim_end_matches('/'));
    !folder.is_empty() && !root.is_empty() && (folder == root || folder.starts_with(&format!("{root}/")))
}

/// The answer of `DetectCloudFolders`: the clouds that have a folder and a name.
pub fn providers_of(answer: &Value) -> Vec<Provider> {
    let rows = answer["providers"].as_array().map(Vec::as_slice).unwrap_or_default();
    rows.iter()
        .filter_map(|row| {
            let (label, path) = (text(&row["label"]), text(&row["path"]));
            let root = Some(text(&row["root"])).filter(|root| !root.is_empty()).unwrap_or_else(|| path.clone());
            (!root.is_empty() && !label.is_empty()).then_some(Provider { label, root, path })
        })
        .collect()
}

/// The sync folder of one account, in the answer of `Status`.
pub fn folder_of(status: &Value, account_id: &str) -> String {
    let accounts = status["accounts"].as_array().map(Vec::as_slice).unwrap_or_default();
    accounts.iter().find(|account| account["id"] == account_id).map(|account| text(&account["sync_folder_path"])).unwrap_or_default()
}

/// What is said once the sync folder is set (`applied_ops` updates came with it) or removed.
pub fn folder_toast(path: &str, label: &str, applied_ops: u64) -> String {
    if path.is_empty() {
        return "Synchronisation par dossier désactivée.".into();
    }
    let label = if label.is_empty() { "dossier" } else { label };
    if applied_ops == 0 {
        return format!("Synchro {label} activée.");
    }
    let plural = if applied_ops > 1 { "s" } else { "" };
    format!("Synchro {label} activée ({applied_ops} mise{plural} à jour importée{plural}).")
}

/// `formatBytes()` of the shipped app.
pub fn format_bytes(bytes: u64) -> String {
    const MEBIBYTE: u64 = 1024 * 1024;
    if bytes == 0 {
        "0 o".into()
    } else if bytes < MEBIBYTE {
        format!("{} Ko", ((bytes + 512) / 1024).max(1))
    } else {
        format!("{:.1} Mo", bytes as f64 / MEBIBYTE as f64)
    }
}

/// `formatUnix()` of the shipped app: the day, the month, the hour and the minute.
pub fn format_unix<Zone: TimeZone>(seconds: u64, zone: &Zone) -> String {
    let moment = i64::try_from(seconds).ok().filter(|seconds| *seconds > 0).and_then(|seconds| zone.timestamp_opt(seconds, 0).single());
    match moment {
        Some(at) => format!("{:02}/{:02} {:02}:{:02}", at.day(), at.month(), at.hour(), at.minute()),
        None => "jamais".into(),
    }
}

/// Someone who keeps an encrypted copy of the account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Guardian {
    pub endpoint_id: String,
    /// The name given to this person, or the name of their device.
    pub name: String,
    pub title: String,
    pub detail: String,
}

/// An encrypted copy this account keeps for someone else.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Guarded {
    pub owner_hex: String,
    pub owner: String,
    pub detail: String,
}

/// The guardians and the copies kept for others, in the answer of `BackupStatus`.
pub fn guardians_of<Zone: TimeZone>(answer: &Value, zone: &Zone) -> (Vec<Guardian>, Vec<Guarded>) {
    let rows = |key: &str| answer[key].as_array().cloned().unwrap_or_default();
    let guardians = rows("guardians")
        .iter()
        .map(|row| {
            let device = text(&row["device_name"]);
            let name = Some(text(&row["label"])).filter(|label| !label.is_empty()).unwrap_or_else(|| device.clone());
            let detail = match (row["last_pushed_unix"].as_u64(), text(&row["last_error"])) {
                (Some(pushed), _) if pushed > 0 => format!(
                    "Dernier dépôt : {} ({})",
                    format_unix(pushed, zone),
                    format_bytes(row["last_blob_bytes"].as_u64().unwrap_or(0))
                ),
                (_, error) if !error.is_empty() => format!("En attente ({error})"),
                _ => "En attente du premier dépôt".into(),
            };
            Guardian { endpoint_id: text(&row["endpoint_id"]), title: format!("{name} ({device})"), name, detail }
        })
        .collect();
    let guarded = rows("guarded_vaults")
        .iter()
        .map(|row| Guarded {
            owner_hex: text(&row["owner_ed25519_hex"]),
            owner: text(&row["owner_label"]),
            detail: format!(
                "{} · mis à jour le {}",
                format_bytes(row["size_bytes"].as_u64().unwrap_or(0)),
                format_unix(row["updated_unix"].as_u64().unwrap_or(0), zone)
            ),
        })
        .collect();
    (guardians, guarded)
}

/// The identity card of the account, in the answer of `IdentityCard`.
pub fn card_of(answer: &Value) -> Result<String, String> {
    Some(text(&answer["payload"])).filter(|card| !card.is_empty()).ok_or_else(|| "Carte d'identité illisible.".to_string())
}

/// How many guardians received the copy, out of how many, in the answer of `PushGuardians`.
pub fn pushed_count(answer: &Value) -> (usize, usize) {
    let results = answer["results"].as_array().map(Vec::as_slice).unwrap_or_default();
    (results.iter().filter(|result| result["ok"].as_bool().unwrap_or(false)).count(), results.len())
}

// ---- Pieces shared with the page of the accounts -------------------------------------------

/// A QR code drawn by the backend, ready to show.
pub(crate) fn svg_picture(svg: String) -> Arc<Image> {
    Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()))
}

/// `.input`: a framed field on one line.
pub(crate) fn field(state: &Entity<InputState>) -> Div {
    div()
        .w_full()
        .h(px(36.))
        .px(px(11.))
        .flex()
        .items_center()
        .rounded(px(9.))
        .border_1()
        .border_color(neutral_tint(BORDER_STRONG_ALPHA))
        .bg(rgb(surface_color()))
        .child(bare_input(state, 13.5, 22.).w_full())
}

/// `.input.input-mono` on a `<textarea>`: a framed field of several lines for a pasted code.
pub(crate) fn code_area(state: &Entity<TextareaState>) -> Div {
    div()
        .w_full()
        .px(px(11.))
        .py(px(8.))
        .rounded(px(9.))
        .border_1()
        .border_color(neutral_tint(BORDER_STRONG_ALPHA))
        .bg(rgb(surface_color()))
        .font_family(FONT_MONO)
        // The component keeps 10 px at its sides and 8 px above its text: taken back here.
        .child(div().mx(px(-10.)).mt(px(-6.)).child(Textarea::new(state).appearance(false).text_size(px(12.5)).text_color(rgb(ink_color()))))
}

/// `.field-label` above a field.
pub(crate) fn field_label(text: impl Into<SharedString>) -> Div {
    div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(rgb(secondary_color())).child(text.into())
}

/// `.setting-group`: a card of the page.
pub(crate) fn group() -> Div {
    div()
        .flex_none()
        .p(px(16.))
        .gap(px(10.))
        .flex()
        .flex_col()
        .rounded(px(12.))
        .bg(rgb(surface_color()))
        .border_1()
        .border_color(neutral_tint(BORDER_ALPHA))
}

pub(crate) fn group_title(text: impl Into<SharedString>) -> Div {
    div().text_size(px(14.5)).font_weight(FontWeight::SEMIBOLD).child(text.into())
}

/// `.sec-note`.
pub(crate) fn note(text: impl Into<SharedString>) -> Div {
    div().text_size(px(12.5)).text_color(rgb(secondary_color())).child(text.into())
}

/// `.gate-error`.
pub(crate) fn problem(text: impl Into<SharedString>) -> Div {
    div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(rgb(danger_color())).child(text.into())
}

/// `.btn.btn-sm` with a label made at run time, dimmed while it cannot be used.
pub(crate) fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, tone: ButtonTone, enabled: bool) -> Stateful<Div> {
    small_button(id, "", tone).child(label.into()).when(!enabled, |button| button.opacity(0.5))
}

/// `.recovery-row`: one line of a list, its text on the left and its buttons on the right.
pub(crate) fn list_row(title: impl Into<SharedString>, detail: impl Into<SharedString>, mono: bool) -> Div {
    div()
        .px(px(12.))
        .py(px(10.))
        .gap(px(12.))
        .flex()
        .items_center()
        .rounded(px(9.))
        .border_1()
        .border_color(neutral_tint(BORDER_ALPHA))
        .bg(rgb(subtle_color()))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(div().font_weight(FontWeight::SEMIBOLD).text_size(px(13.5)).child(title.into()))
                .child(note(detail).when(mono, |detail| detail.font_family(FONT_MONO).text_size(px(11.5)))),
        )
}

/// The left column of a page shown over the whole window.
pub(crate) fn sidebar() -> Div {
    div().w(px(232.)).flex_none().h_full().pt(px(46.)).px(px(10.)).flex().flex_col().gap(px(2.))
}

/// The first row of that column: an arrow and the name of the page; it leaves the page.
pub(crate) fn sidebar_back(id: &'static str, title: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(34.))
        .px(px(9.))
        .mb(px(8.))
        .gap(px(8.))
        .rounded(px(8.))
        .flex()
        .items_center()
        .text_size(px(15.))
        .font_weight(FontWeight::SEMIBOLD)
        .hover(|style| style.bg(neutral_tint(HOVER_ALPHA)))
        .child(icon(paths::ARROW_LEFT, 16., secondary_color()))
        .child(title)
}

/// One row of that column, lit when it is the one shown.
pub(crate) fn sidebar_row(id: impl Into<ElementId>, active: bool) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(34.))
        .px(px(9.))
        .gap(px(9.))
        .rounded(px(8.))
        .flex()
        .items_center()
        .text_size(px(13.5))
        .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
        .map(|row| if active { row.bg(neutral_tint(ACTIVE_ALPHA)) } else { row.hover(|style| style.bg(neutral_tint(HOVER_ALPHA))) })
}

/// The small coloured square in front of a row of the left column.
pub(crate) fn sidebar_tile(path: &str, tint: u32) -> Div {
    div().size(px(22.)).flex_none().rounded(px(6.)).bg(rgb(tint)).flex().items_center().justify_center().child(icon(path, 13., 0xffffff))
}

/// The scrolling column on the right of the page.
pub(crate) fn content(id: &'static str, title: impl Into<SharedString>, body: Div) -> Stateful<Div> {
    div().id(id).flex_1().min_w_0().h_full().overflow_y_scroll().pt(px(46.)).pb(px(40.)).px(px(28.)).child(
        div()
            .w_full()
            .max_w(px(680.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(div().text_size(px(22.)).font_weight(FontWeight::BOLD).mb(px(4.)).child(title.into()))
            .child(body),
    )
}

/// `.modal-backdrop`: a veil over the page that takes every click.
pub(crate) fn veil(id: &'static str) -> Stateful<Div> {
    div().id(id).absolute().top_0().left_0().size_full().occlude().bg(crate::ui::rgba_hex(0, 0.36)).flex().items_center().justify_center()
}

/// `.compact-modal`: its title, a cross that closes it, then what it asks.
pub(crate) fn dialog(title: impl Into<SharedString>, close: Stateful<Div>, body: Div) -> Div {
    div()
        .occlude()
        .w(px(460.))
        .max_h(relative(0.9))
        .p(px(20.))
        .gap(px(14.))
        .flex()
        .flex_col()
        .rounded(px(16.))
        .bg(rgb(surface_color()))
        .shadow(modal_shadow())
        .text_size(px(13.5))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(div().flex_1().min_w_0().text_size(px(16.)).font_weight(FontWeight::BOLD).child(title.into()))
                .child(close),
        )
        .child(body)
}

pub(crate) fn close_button(id: &'static str) -> Stateful<Div> {
    icon_button(id, paths::CLOSE, 16., secondary_color())
}

/// `.actions-row`.
pub(crate) fn actions() -> Div {
    div().flex().flex_wrap().items_center().gap(px(8.))
}

/// `.pair-qr-frame`: the white square a QR code sits in.
pub(crate) fn qr_frame() -> Div {
    div()
        .size(px(204.))
        .flex_none()
        .p(px(10.))
        .gap(px(12.))
        .rounded(px(12.))
        .bg(rgb(0xffffff))
        .border_1()
        .border_color(neutral_tint(BORDER_ALPHA))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .text_center()
}

// ---- The page ------------------------------------------------------------------------------

pub enum DevicesEvent {
    /// Continue the optional introduction without requiring a successful pairing.
    ContinueTour,
    /// The person leaves the page.
    Close,
    /// Something was done: the screen underneath says it.
    Toast(SharedString),
    /// The pairing code wants the account's two-factor code, which is set up in the settings.
    OpenSecuritySettings,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pane {
    Pairing,
    Folder,
    Guardians,
}

const PANES: [(Pane, &str, &str, u32); 3] = [
    (Pane::Pairing, "Appareillage", paths::QR, 0x30b0c7),
    (Pane::Folder, "Synchro par dossier", paths::ARCHIVE, 0x0a84ff),
    (Pane::Guardians, "Proches gardiens", paths::SHIELD, 0x34c759),
];

const PAIRING_STEPS: [&str; 3] = [
    "Ouvrez LocalVault sur votre iPhone ou votre autre ordinateur.",
    "Choisissez « S'identifier » ou « Scanner QR » dans Synchronisation.",
    "Scannez ce code QR (valable 30 minutes, à usage unique).",
];

enum Qr {
    Loading,
    /// The account administers a protected vault: its code is asked for on request only.
    NeedsProof,
    Failed(SharedString),
    Ready { payload: String, picture: Arc<Image> },
}

pub(crate) enum Listing<Rows> {
    Loading,
    Failed(SharedString),
    Ready(Rows),
}

/// What a confirmation does once it is given.
#[derive(Clone)]
enum Risky {
    RevokePeer(String),
    RevokeGuardian(String),
    DeleteGuarded(String),
}

enum Dialog {
    /// `askMemberChange()`: the two-factor code, and the password where no fingerprint can be asked.
    Proof { account_id: Option<String>, has_totp: bool, error: Option<SharedString> },
    /// What the shipped app asks with `window.confirm()`.
    Confirm { question: SharedString, yes: &'static str, action: Risky },
    /// `openGuardianRestoreQrModal()`.
    RestoreQr { owner: SharedString, payload: String, picture: Arc<Image> },
}

/// What is running, by the button that started it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Busy {
    Sync,
    Pair,
    Folder,
    FolderSync,
    Guardians,
    Risky,
}

pub struct DevicesPage {
    onboarding: bool,
    engine: Option<Engine>,
    /// The account this window opened; none for the demo vault, which has no device to pair.
    account_id: Option<String>,
    pane: Pane,
    qr: Qr,
    peers: Listing<Vec<Peer>>,
    pairing_code: Entity<TextareaState>,
    pairing_error: Option<SharedString>,
    folder: String,
    providers: Vec<Provider>,
    backup: Listing<(Vec<Guardian>, Vec<Guarded>)>,
    guardian_name: Entity<InputState>,
    guardian_card: Entity<TextareaState>,
    guardian_error: Option<SharedString>,
    proof_code: Entity<InputState>,
    proof_password: Entity<InputState>,
    /// Whether this computer can ask a fingerprint, and what it calls it.
    biometric: bool,
    biometric_label: SharedString,
    dialog: Option<Dialog>,
    busy: Option<Busy>,
    focus: FocusHandle,
    /// Held by each command while it runs: two of them never cross.
    turn: Arc<Mutex<()>>,
}

impl EventEmitter<DevicesEvent> for DevicesPage {}

impl DevicesPage {
    pub fn new(engine: Option<Engine>, account_id: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with_pairing(engine, account_id, false, window, cx)
    }

    pub(crate) fn with_pairing(engine: Option<Engine>, account_id: Option<String>, onboarding: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let area = |placeholder: &'static str, rows: usize, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| TextareaState::new(window, cx).rows(rows).placeholder(placeholder))
        };
        let line = |placeholder: &'static str, masked: bool, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).masked(masked))
        };
        let mut page = Self {
            onboarding,
            engine,
            account_id,
            pane: Pane::Pairing,
            qr: Qr::Loading,
            peers: Listing::Loading,
            pairing_code: area("Coller ici le code d'appairage généré par votre autre appareil…", 3, window, cx),
            pairing_error: None,
            folder: String::new(),
            providers: Vec::new(),
            backup: Listing::Loading,
            guardian_name: line("Nom du proche (ex. Conjoint, Associé, Ami…)", false, window, cx),
            guardian_card: area("Collez ici la carte d'identité LocalVault de votre proche…", 2, window, cx),
            guardian_error: None,
            proof_code: line("Code 2FA à 6 chiffres", false, window, cx),
            proof_password: line("Mot de passe", true, window, cx),
            biometric: true,
            biometric_label: "Touch ID".into(),
            dialog: None,
            busy: None,
            focus: cx.focus_handle(),
            turn: Arc::default(),
        };
        if page.usable() {
            page.load_status(window, cx);
            page.load_qr(onboarding, window, cx);
            if !onboarding {
                page.load_peers(window, cx);
                page.load_providers(window, cx);
                page.load_backup(window, cx);
            }
        }
        page
    }

    /// Gives the keyboard to the page.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }

    pub fn show(&mut self, pane: Pane, cx: &mut Context<Self>) {
        self.pane = pane;
        cx.notify();
    }

    /// The pane shown, for the tests of the screen that opens this page.
    pub fn pane(&self) -> Pane {
        self.pane
    }

    /// Whether there is a backend and an account to work on.
    fn usable(&self) -> bool {
        self.engine.is_some() && self.account_id.is_some()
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

    fn toast(&self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        cx.emit(DevicesEvent::Toast(text.into()));
    }

    fn load_status(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ask(window, cx, |engine| engine.run(Command::Status), |this, status, _, _| {
            if let Ok(status) = status {
                this.read_status(&status);
            }
        });
    }

    /// Takes from the answer of `Status` what the page shows.
    pub fn read_status(&mut self, status: &Value) {
        self.biometric = status["biometric_supported"].as_bool().unwrap_or(true);
        if let Some(label) = status["biometric_short_label"].as_str().filter(|label| !label.is_empty()) {
            self.biometric_label = label.to_string().into();
        }
        self.folder = folder_of(status, self.account_id.as_deref().unwrap_or_default());
    }

    /// Asks the backend for the pairing code. `ask` tells whether the proof a protected account
    /// wants may be asked for now, or only when the person clicks.
    fn load_qr(&mut self, ask: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.qr = Qr::Loading;
        let account_id = self.account_id.clone();
        self.ask(
            window,
            cx,
            move |engine| {
                let answer = engine.run(Command::PairingQr { account_id, totp_code: None, current_password: None })?;
                qr_answer(&answer)
            },
            move |this, answer, window, cx| match answer {
                Ok(QrAnswer::NeedsProof { has_totp: false, .. }) if this.onboarding => {
                    this.qr = Qr::Failed("Activez la double authentification dans Réglages, puis Mon compte, avant d’associer l’iPhone.".into());
                }
                Ok(QrAnswer::NeedsProof { account_id, has_totp }) if ask => {
                    this.qr = Qr::NeedsProof;
                    this.proof_code.update(cx, |state, cx| state.set_value("", window, cx));
                    this.proof_password.update(cx, |state, cx| state.set_value("", window, cx));
                    // Without a two-factor code to type, the keyboard stays with the page.
                    if has_totp {
                        this.proof_code.update(cx, |state, cx| state.focus(window, cx));
                    } else {
                        window.focus(&this.focus, cx);
                    }
                    this.dialog = Some(Dialog::Proof { account_id, has_totp, error: None });
                }
                other => this.show_qr(other),
            },
        );
    }

    /// Shows the answer of `PairingQr`.
    pub fn show_qr(&mut self, answer: Result<QrAnswer, String>) {
        self.qr = match answer {
            Ok(QrAnswer::Ready { payload, svg }) => Qr::Ready { payload, picture: svg_picture(svg) },
            Ok(QrAnswer::NeedsProof { .. }) => Qr::NeedsProof,
            Err(message) => Qr::Failed(message.into()),
        };
    }

    /// The proof was typed: the pairing code is asked again with it.
    fn confirm_proof(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Proof { account_id, error, .. }) = &mut self.dialog else {
            return;
        };
        let digits = match proof_digits(&self.proof_code.read(cx).value()) {
            Ok(digits) => digits,
            Err(message) => {
                *error = Some(message.into());
                self.proof_code.update(cx, |state, cx| state.focus(window, cx));
                return cx.notify();
            }
        };
        let password = self.proof_password.read(cx).value().to_string();
        if !self.biometric && password.is_empty() {
            *error = Some("Saisissez votre mot de passe.".into());
            self.proof_password.update(cx, |state, cx| state.focus(window, cx));
            return cx.notify();
        }
        let account_id = account_id.clone().or_else(|| self.account_id.clone());
        let current_password = (!self.biometric).then_some(password);
        self.close_dialog(window, cx);
        self.qr = Qr::Loading;
        self.ask(
            window,
            cx,
            move |engine| {
                let answer = engine.run(Command::PairingQr { account_id, totp_code: Some(digits), current_password })?;
                qr_answer(&answer)
            },
            |this, answer, _, _| this.show_qr(answer),
        );
    }

    fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.dialog.take(), Some(Dialog::Proof { .. })) {
            // The proof was not given: the code was not shown.
            self.qr = Qr::Failed("Appairage annulé.".into());
            self.proof_code.update(cx, |state, cx| state.set_value("", window, cx));
            self.proof_password.update(cx, |state, cx| state.set_value("", window, cx));
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn load_peers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let account_id = self.account_id.clone();
        self.ask(window, cx, move |engine| engine.run(Command::PeerSummaries { account_id }), |this, answer, _, _| this.show_peers(answer));
    }

    /// Shows the answer of `PeerSummaries`.
    pub fn show_peers(&mut self, answer: Result<Value, String>) {
        self.peers = match answer {
            Ok(answer) => Listing::Ready(peers_of(&answer)),
            Err(message) => Listing::Failed(message.into()),
        };
    }

    fn load_providers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ask(window, cx, |engine| engine.run(Command::DetectCloudFolders), |this, answer, _, _| {
            if let Ok(answer) = answer {
                this.providers = providers_of(&answer);
            }
        });
    }

    fn load_backup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let account_id = self.account_id.clone();
        self.ask(window, cx, move |engine| engine.run(Command::BackupStatus { account_id }), |this, answer, _, _| this.show_backup(answer));
    }

    /// Shows the guardians of the answer of `BackupStatus`.
    pub fn show_backup(&mut self, answer: Result<Value, String>) {
        self.backup = match answer {
            Ok(answer) => Listing::Ready(guardians_of(&answer, &Local)),
            Err(message) => Listing::Failed(message.into()),
        };
    }

    fn sync_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.replace(Busy::Sync).is_some() {
            return;
        }
        let account_id = self.account_id.clone();
        self.ask(window, cx, move |engine| engine.run(Command::SyncNow { account_id }), |this, answer, window, cx| {
            this.busy = None;
            match answer {
                Ok(answer) => {
                    this.toast(format!("{} appareil(s) synchronisé(s).", answer["peers"].as_u64().unwrap_or(0)), cx);
                    this.load_peers(window, cx);
                }
                Err(message) => this.toast(message, cx),
            }
        });
    }

    fn copy(&mut self, what: String, said: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.ask(window, cx, move |engine| engine.run(Command::Copy { text: what }), move |this, answer, _, cx| match answer {
            Ok(_) => this.toast(said, cx),
            Err(message) => this.toast(message, cx),
        });
    }

    fn copy_pairing_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Qr::Ready { payload, .. } = &self.qr {
            self.copy(payload.clone(), "Code d'appairage copié.", window, cx);
        }
    }

    fn accept_pairing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let payload = self.pairing_code.read(cx).value().trim().to_string();
        if payload.is_empty() || self.busy.is_some() {
            return;
        }
        self.busy = Some(Busy::Pair);
        self.pairing_error = None;
        let account_id = self.account_id.clone();
        self.ask(window, cx, move |engine| engine.run(Command::AcceptPairing { account_id, payload }), |this, answer, window, cx| {
            this.busy = None;
            match answer {
                Ok(_) => {
                    this.pairing_code.update(cx, |state, cx| state.set_value("", window, cx));
                    this.toast("Appareil connecté et synchronisé.", cx);
                    this.load_peers(window, cx);
                }
                Err(message) => this.pairing_error = Some(message.into()),
            }
        });
    }

    fn ask_confirmation(&mut self, question: String, yes: &'static str, action: Risky, cx: &mut Context<Self>) {
        if self.busy.is_none() {
            self.dialog = Some(Dialog::Confirm { question: question.into(), yes, action });
            cx.notify();
        }
    }

    /// The confirmation was given: the device, the guardian or the kept copy goes.
    fn confirmed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Confirm { action, .. }) = self.dialog.take() else {
            return;
        };
        window.focus(&self.focus, cx);
        self.busy = Some(Busy::Risky);
        let account_id = self.account_id.clone();
        let (command, said) = match action.clone() {
            Risky::RevokePeer(endpoint_id) => (Command::RevokePeer { account_id, endpoint_id }, "Appareil révoqué."),
            Risky::RevokeGuardian(endpoint_id) => (Command::RevokeGuardian { account_id, endpoint_id }, "Proche gardien révoqué."),
            Risky::DeleteGuarded(owner_ed25519_hex) => {
                (Command::DeleteGuardedVault { account_id, owner_ed25519_hex }, "Sauvegarde hébergée supprimée.")
            }
        };
        self.ask(window, cx, move |engine| engine.run(command), move |this, answer, window, cx| {
            this.busy = None;
            match answer {
                Ok(_) => {
                    this.toast(said, cx);
                    match action {
                        Risky::RevokePeer(_) => this.load_peers(window, cx),
                        Risky::RevokeGuardian(_) | Risky::DeleteGuarded(_) => this.load_backup(window, cx),
                    }
                }
                Err(message) => this.toast(message, cx),
            }
        });
    }

    /// Sets, changes or removes (an empty path) the sync folder of the account.
    fn apply_folder(&mut self, path: String, label: String, window: &mut Window, cx: &mut Context<Self>) {
        self.busy = Some(Busy::Folder);
        let account_id = self.account_id.clone();
        let asked = path.clone();
        self.ask(window, cx, move |engine| engine.run(Command::SetSyncFolder { path, account_id }), move |this, answer, _, cx| {
            this.busy = None;
            match answer {
                Ok(answer) => {
                    this.folder = asked;
                    this.toast(folder_toast(&this.folder, &label, answer["applied_ops"].as_u64().unwrap_or(0)), cx);
                }
                Err(message) => this.toast(message, cx),
            }
        });
    }

    /// Opens the folder panel, in the given cloud or where the folder is now, then takes what
    /// was chosen as the sync folder.
    fn pick_folder(&mut self, provider: Option<Provider>, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.replace(Busy::Folder).is_some() {
            return;
        }
        let current = Some(self.folder.clone()).filter(|folder| !folder.is_empty());
        let (initial_dir, title, label) = match provider {
            Some(provider) => {
                let start = if provider.holds(&self.folder) { self.folder.clone() } else { provider.root.clone() };
                (Some(start), Some(format!("Choisir un dossier sur {}", provider.label)), provider.label)
            }
            None => (current, None, "dossier personnalisé".to_string()),
        };
        self.ask(
            window,
            cx,
            move |engine| engine.run(Command::PickSyncFolder { initial_dir, title }),
            move |this, answer, window, cx| {
                this.busy = None;
                match answer.map(|answer| text(&answer["path"])) {
                    Ok(path) if !path.is_empty() => this.apply_folder(path, label, window, cx),
                    Ok(_) => {}
                    Err(message) => this.toast(message, cx),
                }
            },
        );
    }

    fn sync_folder_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.replace(Busy::FolderSync).is_some() {
            return;
        }
        let account_id = self.account_id.clone();
        self.ask(window, cx, move |engine| engine.run(Command::SyncNow { account_id }), |this, answer, _, cx| {
            this.busy = None;
            match answer {
                Ok(_) => this.toast("Synchronisation terminée.", cx),
                Err(message) => this.toast(message, cx),
            }
        });
    }

    fn copy_identity_card(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let account_id = self.account_id.clone();
        self.ask(
            window,
            cx,
            move |engine| {
                let card = card_of(&engine.run(Command::IdentityCard { account_id })?)?;
                engine.run(Command::Copy { text: card })
            },
            |this, answer, _, cx| match answer {
                Ok(_) => this.toast("Carte d'identité copiée : envoyez-la au proche qui souhaite vous choisir comme gardien.", cx),
                Err(message) => this.toast(message, cx),
            },
        );
    }

    fn push_guardians(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.replace(Busy::Guardians).is_some() {
            return;
        }
        let account_id = self.account_id.clone();
        self.ask(window, cx, move |engine| engine.run(Command::PushGuardians { account_id }), |this, answer, window, cx| {
            this.busy = None;
            match answer {
                Ok(answer) => {
                    let (reached, all) = pushed_count(&answer);
                    this.toast(format!("{reached}/{all} proche(s) gardien(s) mis à jour."), cx);
                    this.load_backup(window, cx);
                }
                Err(message) => this.toast(message, cx),
            }
        });
    }

    fn enroll_guardian(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let card = self.guardian_card.read(cx).value().trim().to_string();
        if card.is_empty() || self.busy.is_some() {
            return;
        }
        self.busy = Some(Busy::Guardians);
        self.guardian_error = None;
        let (account_id, label) = (self.account_id.clone(), self.guardian_name.read(cx).value().trim().to_string());
        self.ask(window, cx, move |engine| engine.run(Command::EnrollGuardian { account_id, card, label }), |this, answer, window, cx| {
            this.busy = None;
            match answer {
                Ok(answer) => {
                    this.guardian_name.update(cx, |state, cx| state.set_value("", window, cx));
                    this.guardian_card.update(cx, |state, cx| state.set_value("", window, cx));
                    this.toast(
                        if answer["push"]["ok"].as_bool().unwrap_or(false) {
                            "Proche gardien ajouté et sauvegarde chiffrée déposée."
                        } else {
                            "Proche gardien ajouté (le dépôt partira dès qu'il sera en ligne)."
                        },
                        cx,
                    );
                    this.load_backup(window, cx);
                }
                Err(message) => this.guardian_error = Some(message.into()),
            }
        });
    }

    /// Makes the one-time code that lets someone take back the copy kept for them, and shows it.
    fn help_restore(&mut self, guarded: Guarded, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.replace(Busy::Guardians).is_some() {
            return;
        }
        let account_id = self.account_id.clone();
        let owner_ed25519_hex = guarded.owner_hex.clone();
        self.ask(
            window,
            cx,
            move |engine| {
                let answer = engine.run(Command::CreateGuardianRestoreQr { account_id, owner_ed25519_hex })?;
                qr_answer(&answer)
            },
            move |this, answer, _, cx| {
                this.busy = None;
                match answer {
                    Ok(QrAnswer::Ready { payload, svg }) => {
                        let owner = if guarded.owner.is_empty() { "Proche".into() } else { guarded.owner.into() };
                        this.dialog = Some(Dialog::RestoreQr { owner, payload, picture: svg_picture(svg) });
                    }
                    Ok(QrAnswer::NeedsProof { .. }) => this.toast("Code QR illisible.", cx),
                    Err(message) => this.toast(message, cx),
                }
            },
        );
    }

    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog.is_some() {
            self.close_dialog(window, cx);
        } else {
            cx.emit(DevicesEvent::Close);
        }
    }

    // ---- Drawing ---------------------------------------------------------------------------

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        sidebar()
            .child(sidebar_back("devices-back", "Appareils").on_click(cx.listener(|_, _, _, cx| cx.emit(DevicesEvent::Close))))
            .children(PANES.iter().enumerate().map(|(index, (pane, label, path, tint))| {
                let pane = *pane;
                sidebar_row(("devices-pane", index), self.pane == pane)
                    .child(sidebar_tile(path, *tint))
                    .child(div().flex_1().min_w_0().truncate().child(*label))
                    .on_click(cx.listener(move |this, _, _, cx| this.show(pane, cx)))
            }))
    }

    fn welcome_pairing(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        use crate::share_ui::{backdrop, compact_modal, description};
        let code = if self.usable() { self.qr_column(cx) } else { problem(NO_ACCOUNT) };
        let instruction = match &self.qr {
            Qr::Ready { .. } => "Dans LocalVault sur votre iPhone, choisissez de scanner un code QR, puis scannez celui-ci. Ce code personnel est à usage unique et expire après 30 minutes.",
            Qr::Loading => "Préparation du code d’association…",
            Qr::NeedsProof => "Confirmez votre identité pour afficher le code d’association.",
            Qr::Failed(_) => "Vous pouvez réessayer ou associer votre iPhone plus tard.",
        };
        let panel = compact_modal(506.)
            .child(div().text_size(px(23.)).font_weight(FontWeight::BOLD).child("Associer mon iPhone"))
            .child(description(instruction))
            .child(div().flex().justify_center().child(code))
            .child(description("Une fois l’iPhone associé, cliquez sur « Suivant ». Vous pouvez aussi continuer sans l’associer."))
            .child(div().flex().justify_between()
                .child(button("pair-back", "Retour", ButtonTone::Ghost, true)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(DevicesEvent::Close))))
                .child(button("pair-continue", "Suivant", ButtonTone::Primary, true)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(DevicesEvent::ContinueTour)))));
        backdrop("pairing-welcome").child(panel)
    }

    fn qr_column(&self, cx: &mut Context<Self>) -> Div {
        let show = || {
            button("qr-show", "Afficher le code QR", ButtonTone::Secondary, true)
                .on_click(cx.listener(|this, _, window, cx| this.load_qr(true, window, cx)))
        };
        let message_frame = || qr_frame().bg(rgb(surface_color()));
        let frame = match &self.qr {
            Qr::Loading => message_frame().child(note("Génération du code QR…")),
            Qr::NeedsProof => message_frame().child(note("Code 2FA demandé : ce compte administre un coffre protégé.")).child(show()),
            Qr::Failed(message) => message_frame().child(problem(message.clone())).child(show()),
            Qr::Ready { picture, .. } => qr_frame().child(img(picture.clone()).size(px(182.)).flex_none()),
        };
        div().flex_none().flex().flex_col().items_center().gap(px(8.)).child(frame)
            .when_some(match &self.qr {
                Qr::Ready { payload, .. } => vault_sync::pairing_code(payload).ok(),
                _ => None,
            }, |column, code| column.child(note(code)))
            .child(
            div()
                .id("qr-refresh")
                .text_size(px(12.5))
                .text_color(rgb(secondary_color()))
                .hover(|style| style.text_color(rgb(accent_color())))
                .child("Actualiser le code QR")
                .on_click(cx.listener(|this, _, window, cx| this.load_qr(true, window, cx))),
        )
    }

    fn pairing_pane(&self, cx: &mut Context<Self>) -> Div {
        let ready = matches!(self.qr, Qr::Ready { .. });
        let mut steps = div().flex().flex_col().gap(px(10.));
        for (index, step) in PAIRING_STEPS.iter().enumerate() {
            steps = steps.child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(10.))
                    .text_size(px(13.))
                    .child(
                        div()
                            .size(px(20.))
                            .mt(px(1.))
                            .flex_none()
                            .rounded_full()
                            .bg(rgb(accent_color()))
                            .text_color(rgb(0xffffff))
                            .text_size(px(11.))
                            .font_weight(FontWeight::BOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(SharedString::from((index + 1).to_string())),
                    )
                    .child(div().flex_1().min_w_0().child(*step)),
            );
        }
        let code = group()
            .child(group_title("Connecter un appareil par QR code"))
            .child(note("Scannez ce code QR depuis votre iPhone ou un autre appareil LocalVault. La synchronisation fonctionne en Wi-Fi local comme à distance via relais chiffré de bout en bout, sans serveur cloud."))
            .child(
                div().mt(px(4.)).flex().items_start().gap(px(22.)).child(self.qr_column(cx)).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .child(div().text_size(px(14.)).font_weight(FontWeight::BOLD).child("Comment connecter un appareil"))
                        .child(steps)
                        .child(div().mt(px(4.)).text_size(px(11.5)).text_color(rgb(tertiary_color())).child("Wi-Fi local ou à distance (relais chiffré) · aucun serveur cloud."))
                        .child(
                            actions()
                                .child(
                                    button("sync-now", "Synchroniser maintenant", ButtonTone::Primary, self.busy.is_none())
                                        .on_click(cx.listener(|this, _, window, cx| this.sync_now(window, cx))),
                                )
                                .child(
                                    button("qr-copy", "Copier le code texte", ButtonTone::Secondary, ready)
                                        .on_click(cx.listener(|this, _, window, cx| this.copy_pairing_code(window, cx))),
                                ),
                        ),
                ),
            );
        let received = group()
            .child(group_title("Appairer avec un code reçu"))
            .child(code_area(&self.pairing_code))
            .when_some(self.pairing_error.clone(), |group, message| group.child(problem(message)))
            .child(
                actions().child(
                    button("pair-accept", "Connecter et synchroniser", ButtonTone::Primary, self.busy.is_none())
                        .on_click(cx.listener(|this, _, window, cx| this.accept_pairing(window, cx))),
                ),
            );
        let mut paired = group()
            .child(group_title("Appareils appairés (P2P)"))
            .child(note("En cas de perte ou de vol d'un appareil, révoquez-le ici : il est retiré de la synchro et toutes les clés de vos coffres tournent immédiatement."));
        match &self.peers {
            Listing::Loading => paired = paired.child(note("Chargement des appareils…")),
            Listing::Failed(message) => paired = paired.child(problem(message.clone())),
            Listing::Ready(peers) if peers.is_empty() => paired = paired.child(note("Aucun autre appareil appairé pour le moment.")),
            Listing::Ready(peers) => {
                for (index, peer) in peers.iter().enumerate() {
                    let (question, endpoint_id) = (
                        format!("Révoquer « {} » ? Les clés de vos coffres seront renouvelées immédiatement.", peer.name),
                        peer.endpoint_id.clone(),
                    );
                    paired = paired.child(list_row(peer.name.clone(), peer.short_id(), true).child(
                        button(("peer-revoke", index), "Révoquer", ButtonTone::Danger, self.busy.is_none()).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.ask_confirmation(question.clone(), "Révoquer", Risky::RevokePeer(endpoint_id.clone()), cx);
                            },
                        )),
                    ));
                }
            }
        }
        div().flex().flex_col().gap(px(12.)).child(code).child(received).child(paired)
    }

    fn folder_pane(&self, cx: &mut Context<Self>) -> Div {
        let active = !self.folder.is_empty();
        let idle = self.busy.is_none();
        let mut choices = actions();
        for (index, provider) in self.providers.iter().enumerate() {
            let current = provider.holds(&self.folder);
            let (label, chosen) = (format!("{}{}…", if current { "✓ " } else { "" }, provider.label), provider.clone());
            choices = choices.child(
                button(("folder-cloud", index), label, if current { ButtonTone::Primary } else { ButtonTone::Secondary }, idle)
                    .on_click(cx.listener(move |this, _, window, cx| this.pick_folder(Some(chosen.clone()), window, cx))),
            );
        }
        choices = choices.child(
            button("folder-pick", "Choisir un dossier…", ButtonTone::Secondary, idle)
                .on_click(cx.listener(|this, _, window, cx| this.pick_folder(None, window, cx))),
        );
        if active {
            let syncing = self.busy == Some(Busy::FolderSync);
            choices = choices
                .child(
                    button("folder-sync", if syncing { "Synchronisation…" } else { "Synchroniser maintenant" }, ButtonTone::Primary, idle)
                        .on_click(cx.listener(|this, _, window, cx| this.sync_folder_now(window, cx))),
                )
                .child(button("folder-off", "Désactiver", ButtonTone::Secondary, idle).on_click(cx.listener(|this, _, window, cx| {
                    if this.busy.is_none() {
                        this.apply_folder(String::new(), String::new(), window, cx);
                    }
                })));
        }
        group()
            .child(group_title("Synchronisation par dossier chiffré (BYO Sync)"))
            .child(note("Synchronise vos appareils même quand l'un est éteint, via votre propre cloud (iCloud Drive, Google Drive, Dropbox, OneDrive, Syncthing ou NAS). Aucun serveur LocalVault : seuls des fichiers de deltas chiffrés (.lvdelta) sont déposés."))
            .child(
                div()
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(8.))
                    .bg(rgb(surface_color()))
                    .border_1()
                    .border_color(if active { rgba_hex(SUCCESS, 0.3) } else { neutral_tint(BORDER_ALPHA) })
                    .font_family(FONT_MONO)
                    .text_size(px(11.5))
                    .text_color(rgb(if active { SUCCESS } else { secondary_color() }))
                    .child(if active {
                        SharedString::from(format!("Dossier actif : {}", self.folder))
                    } else {
                        "Aucun dossier configuré (P2P / Relais uniquement).".into()
                    }),
            )
            .child(choices)
    }

    fn guardians_pane(&self, cx: &mut Context<Self>) -> Div {
        let idle = self.busy.is_none();
        let sub_heading = |text: &'static str| div().mt(px(6.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(text);
        let mut pane = group()
            .child(group_title("Proches gardiens en P2P (zéro cloud)"))
            .child(note("Confiez une copie chiffrée et rembourrée (.lvbk) à un proche qui utilise LocalVault. Il ne peut rien lire (ni titres, ni sites, ni nombre d'entrées). Après un vol total, scannez son QR pour tout récupérer."))
            .child(
                actions()
                    .child(
                        button("card-copy", "Copier ma carte d'identité", ButtonTone::Secondary, true)
                            .on_click(cx.listener(|this, _, window, cx| this.copy_identity_card(window, cx))),
                    )
                    .child(
                        button("guardians-push", "Mettre à jour mes gardiens", ButtonTone::Secondary, idle)
                            .on_click(cx.listener(|this, _, window, cx| this.push_guardians(window, cx))),
                    ),
            )
            .child(
                div()
                    .p(px(12.))
                    .gap(px(8.))
                    .flex()
                    .flex_col()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(neutral_tint(BORDER_ALPHA))
                    .bg(rgb(subtle_color()))
                    .child(field(&self.guardian_name))
                    .child(code_area(&self.guardian_card))
                    .when_some(self.guardian_error.clone(), |form, message| form.child(problem(message)))
                    .child(
                        actions().child(
                            button("guardian-add", "Ajouter ce proche gardien", ButtonTone::Primary, idle)
                                .on_click(cx.listener(|this, _, window, cx| this.enroll_guardian(window, cx))),
                        ),
                    ),
            );
        let (guardians, guarded) = match &self.backup {
            Listing::Loading => return pane.child(note("Chargement des proches gardiens…")),
            Listing::Failed(message) => return pane.child(problem(message.clone())),
            Listing::Ready(backup) => backup,
        };
        pane = pane.child(sub_heading("Mes proches gardiens"));
        if guardians.is_empty() {
            pane = pane.child(note("Aucun proche gardien ajouté."));
        }
        for (index, guardian) in guardians.iter().enumerate() {
            let (question, endpoint_id) = (
                format!("Révoquer le proche gardien « {} » et supprimer votre copie chiffrée chez lui ?", guardian.name),
                guardian.endpoint_id.clone(),
            );
            pane = pane.child(list_row(guardian.title.clone(), guardian.detail.clone(), false).child(
                button(("guardian-revoke", index), "Révoquer", ButtonTone::Danger, idle).on_click(cx.listener(move |this, _, _, cx| {
                    this.ask_confirmation(question.clone(), "Révoquer", Risky::RevokeGuardian(endpoint_id.clone()), cx);
                })),
            ));
        }
        pane = pane.child(sub_heading("Coffres de proches que j'héberge (chiffrés, illisibles)"));
        if guarded.is_empty() {
            pane = pane.child(note("Vous n'hébergez actuellement aucune sauvegarde de proche."));
        }
        for (index, kept) in guarded.iter().enumerate() {
            let title = if kept.owner.is_empty() { "Proche LocalVault".to_string() } else { kept.owner.clone() };
            let (question, owner_hex, helped) = (
                format!("Supprimer la sauvegarde chiffrée hébergée pour « {} » ?", kept.owner),
                kept.owner_hex.clone(),
                kept.clone(),
            );
            pane = pane.child(
                list_row(title, kept.detail.clone(), false).child(
                    actions()
                        .flex_none()
                        .child(
                            button(("guarded-help", index), "Aider à restaurer (QR)", ButtonTone::Primary, idle)
                                .on_click(cx.listener(move |this, _, window, cx| this.help_restore(helped.clone(), window, cx))),
                        )
                        .child(button(("guarded-delete", index), "Supprimer", ButtonTone::Secondary, idle).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.ask_confirmation(question.clone(), "Supprimer", Risky::DeleteGuarded(owner_hex.clone()), cx);
                            },
                        ))),
                ),
            );
        }
        pane
    }

    fn dialog_window(&self, shown: &Dialog, cx: &mut Context<Self>) -> impl IntoElement {
        let close = |id: &'static str| close_button(id).on_click(cx.listener(|this, _, window, cx| this.close_dialog(window, cx)));
        let cancel = || {
            button("dialog-cancel", "Annuler", ButtonTone::Ghost, true)
                .on_click(cx.listener(|this, _, window, cx| this.close_dialog(window, cx)))
        };
        let window_of = match shown {
            Dialog::Proof { has_totp: false, .. } => dialog_of_missing_code(close("proof-close"), cancel(), cx),
            Dialog::Proof { error, .. } => {
                let mut form = div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(note("Ce compte administre un coffre protégé : le nouvel appareil en deviendra administrateur. Confirmez avec le code 2FA du compte."))
                    .child(field_label("Code 2FA du compte"))
                    .child(field(&self.proof_code).font_family(FONT_MONO));
                form = if self.biometric {
                    form.child(note(format!("{} vous sera ensuite demandé.", self.biometric_label)))
                } else {
                    form.child(field_label("Mot de passe")).child(field(&self.proof_password))
                };
                dialog(
                    "Appairer un nouvel appareil",
                    close("proof-close"),
                    form.when_some(error.clone(), |form, message| form.child(problem(message))).child(
                        actions().justify_end().child(cancel()).child(
                            button("proof-confirm", "Confirmer", ButtonTone::Primary, true)
                                .on_click(cx.listener(|this, _, window, cx| this.confirm_proof(window, cx))),
                        ),
                    ),
                )
            }
            Dialog::Confirm { question, yes, .. } => dialog(
                "Confirmation",
                close("confirm-close"),
                div().flex().flex_col().gap(px(14.)).child(div().child(question.clone())).child(
                    actions().justify_end().child(cancel()).child(
                        button("confirm-yes", *yes, ButtonTone::Danger, true)
                            .on_click(cx.listener(|this, _, window, cx| this.confirmed(window, cx))),
                    ),
                ),
            ),
            Dialog::RestoreQr { owner, payload, picture } => {
                let payload = payload.clone();
                dialog(
                    format!("Aider « {owner} » à restaurer"),
                    close("restore-close"),
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(14.))
                        .child(note("Faites scanner ce code QR à usage unique (valable 10 minutes) depuis le nouvel appareil LocalVault de votre proche, ou copiez-lui le code texte. Le bloc transféré reste intégralement chiffré."))
                        .child(qr_frame().child(img(picture.clone()).size(px(182.)).flex_none()))
                        .child(
                            actions()
                                .child(button("restore-copy", "Copier le code de restauration", ButtonTone::Primary, true).on_click(
                                    cx.listener(move |this, _, window, cx| {
                                        this.copy(payload.clone(), "Code de restauration gardien copié.", window, cx);
                                    }),
                                ))
                                .child(
                                    button("restore-done", "Fermer", ButtonTone::Secondary, true)
                                        .on_click(cx.listener(|this, _, window, cx| this.close_dialog(window, cx))),
                                ),
                        ),
                )
            }
        };
        veil("devices-dialog").child(window_of)
    }
}

/// The proof cannot be given: the account has no two-factor code yet.
fn dialog_of_missing_code(close: Stateful<Div>, cancel: Stateful<Div>, cx: &mut Context<DevicesPage>) -> Div {
    dialog(
        "Appairer un nouvel appareil",
        close,
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(note("Ce compte administre un coffre protégé : le nouvel appareil en deviendra administrateur. Confirmez avec le code 2FA du compte."))
            .child(note("Cette action demande la double authentification du compte, qui n'est pas encore activée. Activez-la, puis recommencez."))
            .child(
                actions().justify_end().child(cancel).child(
                    button("proof-enable", "Activer la double authentification", ButtonTone::Primary, true).on_click(cx.listener(
                        |this, _, window, cx| {
                            this.close_dialog(window, cx);
                            cx.emit(DevicesEvent::OpenSecuritySettings);
                        },
                    )),
                ),
            ),
    )
}

impl Render for DevicesPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = PANES.iter().find(|(pane, ..)| *pane == self.pane).map_or("", |(_, label, ..)| *label);
        let body = if self.onboarding { div() } else if self.engine.is_none() {
            group().child(problem(NO_ENGINE))
        } else if self.account_id.is_none() {
            group().child(note(NO_ACCOUNT))
        } else {
            match self.pane {
                Pane::Pairing => self.pairing_pane(cx),
                Pane::Folder => self.folder_pane(cx),
                Pane::Guardians => self.guardians_pane(cx),
            }
        };
        div()
            .size_full()
            .relative()
            .flex()
            .track_focus(&self.focus)
            // Escape reaches here as a key when no field has the caret, as a field's action otherwise.
            .on_action(cx.listener(|this, _: &Escape, window, cx| this.escape(window, cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    this.escape(window, cx);
                }
            }))
            .font_family(FONT_SANS)
            .when(!self.onboarding, |page| page.bg(rgb(window_color())))
            .text_color(rgb(ink_color()))
            // A click here is not a click outside a menu of the screen underneath.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when(self.onboarding, |page| page.child(self.welcome_pairing(cx)))
            .when(!self.onboarding, |page| page.child(self.sidebar(cx)).child(content("devices-content", title, body)))
            .when_some(self.dialog.as_ref(), |page, shown| page.child(self.dialog_window(shown, cx)))
    }
}

#[cfg(test)]
mod tests {
    // Named one by one: the interface kit exports a `test` attribute of its own.
    use super::{
        Guarded, Peer, Provider, QrAnswer, folder_of, folder_toast, format_bytes, format_unix, guardians_of, peers_of,
        proof_digits, providers_of, pushed_count, qr_answer,
    };
    use chrono::Utc;
    use serde_json::json;

    #[test]
    fn paired_devices_keep_their_name_or_get_one_and_show_the_start_of_their_identifier() {
        let peers = peers_of(&json!([
            { "endpoint_id": "0123456789abcdef0123456789abcdef", "device_name": "iPhone de Camille" },
            { "endpoint_id": "abcd", "device_name": "" },
        ]));
        assert_eq!(peers[0], Peer { endpoint_id: "0123456789abcdef0123456789abcdef".into(), name: "iPhone de Camille".into() });
        assert_eq!(peers[0].short_id(), "0123456789abcdef01…");
        assert_eq!((peers[1].name.as_str(), peers[1].short_id().as_str()), ("Appareil LocalVault", "abcd…"));
        assert!(peers_of(&json!({ "ok": true })).is_empty());
    }

    #[test]
    fn a_pairing_code_is_ready_or_waits_for_the_proof_of_the_account() {
        assert_eq!(
            qr_answer(&json!({ "payload": "lv-pair:abc", "svg": "<svg/>" })),
            Ok(QrAnswer::Ready { payload: "lv-pair:abc".into(), svg: "<svg/>".into() })
        );
        assert_eq!(
            qr_answer(&json!({ "needs_proof": true, "account_id": "acc-1", "has_totp": true })),
            Ok(QrAnswer::NeedsProof { account_id: Some("acc-1".into()), has_totp: true })
        );
        assert_eq!(qr_answer(&json!({ "needs_proof": true })), Ok(QrAnswer::NeedsProof { account_id: None, has_totp: false }));
        assert!(qr_answer(&json!({ "payload": "", "svg": "<svg/>" })).is_err());
        assert_eq!(proof_digits(" 123 456 "), Ok("123456".into()));
        assert_eq!(proof_digits("12345"), Err("Saisissez le code 2FA à 6 chiffres."));
        assert_eq!(proof_digits("1234567"), Err("Saisissez le code 2FA à 6 chiffres."));
    }

    #[test]
    fn a_cloud_holds_the_sync_folder_when_the_folder_sits_inside_it() {
        let found = providers_of(&json!({
            "current": "",
            "providers": [
                { "id": "icloud", "label": "iCloud Drive", "root": "/Users/camille/iCloud", "path": "/Users/camille/iCloud/LocalVault/Sync" },
                { "id": "nas", "label": "NAS", "path": "/Volumes/nas/LocalVault" },
                { "id": "nameless", "label": "", "root": "/tmp/x" },
                { "id": "nowhere", "label": "Nulle part" },
            ],
        }));
        assert_eq!(found.len(), 2);
        let (icloud, nas) = (&found[0], &found[1]);
        assert_eq!(nas, &Provider { label: "NAS".into(), root: "/Volumes/nas/LocalVault".into(), path: "/Volumes/nas/LocalVault".into() });
        assert!(icloud.holds("/Users/camille/iCloud/LocalVault/Sync"));
        assert!(icloud.holds("/Users/camille/iCloud/"));
        assert!(!icloud.holds("/Users/camille/iCloud-autre/Sync"));
        assert!(!icloud.holds(""));
        assert!(!nas.holds("/Users/camille/iCloud"));
    }

    #[test]
    fn the_sync_folder_is_the_one_of_the_account_and_what_is_said_follows_what_came_with_it() {
        let status = json!({ "accounts": [
            { "id": "primary", "sync_folder_path": " /Users/camille/Sync " },
            { "id": "acc-1", "sync_folder_path": "" },
        ] });
        assert_eq!(folder_of(&status, "primary"), "/Users/camille/Sync");
        assert_eq!(folder_of(&status, "acc-1"), "");
        assert_eq!(folder_of(&status, "acc-2"), "");
        assert_eq!(folder_toast("", "", 0), "Synchronisation par dossier désactivée.");
        assert_eq!(folder_toast("/x", "iCloud Drive", 0), "Synchro iCloud Drive activée.");
        assert_eq!(folder_toast("/x", "", 1), "Synchro dossier activée (1 mise à jour importée).");
        assert_eq!(folder_toast("/x", "dossier personnalisé", 3), "Synchro dossier personnalisé activée (3 mises à jour importées).");
    }

    #[test]
    fn sizes_and_dates_read_like_the_shipped_app() {
        assert_eq!(format_bytes(0), "0 o");
        assert_eq!(format_bytes(10), "1 Ko");
        assert_eq!(format_bytes(4096), "4 Ko");
        assert_eq!(format_bytes(3 * 1024 * 1024 + 512 * 1024), "3.5 Mo");
        assert_eq!(format_unix(0, &Utc), "jamais");
        // 14 December 2026, 09:05 UTC.
        assert_eq!(format_unix(1_797_239_100, &Utc), "14/12 09:05");
    }

    #[test]
    fn guardians_say_when_they_last_received_the_copy_and_kept_copies_whose_they_are() {
        let (guardians, guarded) = guardians_of(
            &json!({
                "guardians": [
                    { "endpoint_id": "aa", "label": "Conjoint", "device_name": "Mac de Dominique", "last_pushed_unix": 1_797_239_100u64, "last_blob_bytes": 2048 },
                    { "endpoint_id": "bb", "label": "", "device_name": "iPhone de Sacha", "last_pushed_unix": null, "last_error": "hors ligne" },
                    { "endpoint_id": "cc", "label": "Ami", "device_name": "PC", "last_pushed_unix": null, "last_error": null },
                ],
                "guarded_vaults": [
                    { "owner_ed25519_hex": "ff00", "owner_label": "Dominique Durand", "size_bytes": 2_097_152, "updated_unix": 1_797_239_100u64 },
                    { "owner_ed25519_hex": "ee11", "owner_label": "", "size_bytes": 0, "updated_unix": 0 },
                ],
            }),
            &Utc,
        );
        assert_eq!(guardians[0].title, "Conjoint (Mac de Dominique)");
        assert_eq!(guardians[0].detail, "Dernier dépôt : 14/12 09:05 (2 Ko)");
        assert_eq!((guardians[1].name.as_str(), guardians[1].title.as_str()), ("iPhone de Sacha", "iPhone de Sacha (iPhone de Sacha)"));
        assert_eq!(guardians[1].detail, "En attente (hors ligne)");
        assert_eq!(guardians[2].detail, "En attente du premier dépôt");
        assert_eq!(
            guarded[0],
            Guarded { owner_hex: "ff00".into(), owner: "Dominique Durand".into(), detail: "2.0 Mo · mis à jour le 14/12 09:05".into() }
        );
        assert_eq!(guarded[1].detail, "0 o · mis à jour le jamais");
        assert_eq!(guardians_of(&json!({}), &Utc), (Vec::new(), Vec::new()));
    }

    #[test]
    fn a_push_counts_the_guardians_it_reached() {
        assert_eq!(pushed_count(&json!({ "results": [{ "ok": true }, { "ok": false }, { "ok": true }] })), (2, 3));
        assert_eq!(pushed_count(&json!({})), (0, 0));
    }
}
