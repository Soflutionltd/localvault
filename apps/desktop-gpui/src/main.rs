//! LocalVault desktop. Only an explicit --demo launch opens sample data.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(target_os = "macos")]
use std::path::Path;
use std::path::PathBuf;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

#[cfg(target_os = "macos")]
use macos_embedded_touch::{TouchOutcome, ViewRect};

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::Root;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use localvault_gpui::language::tr;
use vault_core::Store;
use zeroize::Zeroizing;

use localvault_gpui::accounts::{self, Account, OpenError, Proof, SecondFactor};
use localvault_gpui::accounts_page::{RecoveryEvent, RecoveryModal, Way};
use localvault_gpui::demo::{demo_vault_path, open_demo_vault};
use localvault_gpui::engine::{Engine, Request};
use vault_desktop_engine::host::PathChosen;
use localvault_gpui::main_screen::{MainEvent, MainScreen, Snapshot};

mod window_menu;
mod tray;
mod approvals;
mod incoming;
mod entry;
use entry::{Entry, Form, Prompt};
use localvault_gpui::vault::Vault;
use localvault_gpui::ui::{
    accent_color, accent_hover_color, surface_color, subtle_color, window_color, danger_color, FONT_SANS, ink_color,
    secondary_color, icon, paths, rgba_hex,
};

/// The demo vault's password for Touch ID, kept in the login Keychain like the shipped app does,
/// under a service of its own so it never meets the real accounts.
#[cfg(target_os = "macos")]
mod keychain {
    use security_framework::passwords::{
        delete_generic_password, get_generic_password, set_generic_password,
    };
    use zeroize::Zeroizing;

    const SERVICE: &str = "com.localvault.gpui-pilot";
    const ACCOUNT: &str = "demo-master-password";
    const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;

    pub fn store(password: &str) -> Result<(), String> {
        let _ = delete_generic_password(SERVICE, ACCOUNT);
        set_generic_password(SERVICE, ACCOUNT, password.as_bytes()).map_err(|err| err.to_string())
    }

    pub fn read() -> Result<Zeroizing<String>, String> {
        let mut bytes = match get_generic_password(SERVICE, ACCOUNT) {
            Ok(bytes) => bytes,
            Err(err) if err.code() == ERR_SEC_ITEM_NOT_FOUND => {
                return Err(
                    "Aucun mot de passe enregistré pour Touch ID. Déverrouillez une fois avec votre mot de passe."
                        .into(),
                );
            }
            Err(err) => return Err(format!("Impossible de lire le Trousseau : {err}")),
        };
        let text = String::from_utf8(bytes.clone()).map_err(|_| "Mot de passe Touch ID illisible.".to_string());
        zeroize::Zeroize::zeroize(&mut bytes);
        text.map(Zeroizing::new)
    }
}

#[cfg(target_os = "macos")]
fn touch_view_rect(slot: Bounds<Pixels>) -> ViewRect {
    ViewRect {
        x: f64::from(f32::from(slot.origin.x)),
        y: f64::from(f32::from(slot.origin.y)),
        width: f64::from(f32::from(slot.size.width)),
        height: f64::from(f32::from(slot.size.height)),
    }
}

/// The NSWindow backing this GPUI window, retrieved on the main thread.
#[cfg(target_os = "macos")]
fn native_window(window: &Window) -> Option<objc2::rc::Retained<objc2_app_kit::NSWindow>> {
    use objc2_app_kit::NSView;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let RawWindowHandle::AppKit(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw() else {
        return None;
    };
    // SAFETY: GPUI hands out the live NSView of this window, and this runs on the main thread.
    let view: &NSView = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    view.window()
}

#[cfg(target_os = "macos")]
fn ns_window_ptr(window: &Window) -> Option<*mut std::ffi::c_void> {
    let ns_window = native_window(window)?;
    Some(objc2::rc::Retained::as_ptr(&ns_window) as *mut std::ffi::c_void)
}

// AppKit can still be bringing the window forward after GPUI reports activation.
#[cfg(target_os = "macos")]
fn touch_window(window: &Window) -> Option<(
    objc2::rc::Retained<objc2_app_kit::NSApplication>,
    objc2::rc::Retained<objc2_app_kit::NSWindow>,
)> {
    let app = objc2_app_kit::NSApplication::sharedApplication(objc2::MainThreadMarker::new()?);
    let native = native_window(window)?;
    if app.isHidden() || !native.isVisible() || native.isMiniaturized() || native.attachedSheet().is_some() {
        return None;
    }
    Some((app, native))
}

enum Phase {
    Locked { error: Option<SharedString> },
    Opening,
    /// The vault is open: the main screen takes the whole window.
    Open(Entity<MainScreen>),
}

/// What this window unlocks.
#[derive(Clone)]
enum Target {
    Empty,
    /// The pilot's own vault of made-up entries, which Touch ID opens too.
    Demo(PathBuf),
    /// An account of this computer, opened with its password.
    Account(Account),
}

/// `showNewDeviceCodePrompt()`: what the card says while it asks for the two-factor code.
const AWAITING_CODE_TTL: Duration = Duration::from_secs(120);

const CONFIRM_LOGIN_INTRO: &str = "Saisissez le code à six chiffres de votre application d’authentification. Gardez ce code pour vous.";

struct UnlockScreen {
    entry: Entry,
    tray: tray::Tray,
    unlock_generation: u64,
    gate_text: f32,
    approvals: approvals::Approvals,
    incoming: incoming::Incoming,
    password: Entity<InputState>,
    /// The two-factor code of an account this computer opens for the first time.
    code: Entity<InputState>,
    /// Set while that code is asked for: the password already given and how it was proved, kept
    /// to try the opening again with the code.
    awaiting_code: Option<(Zeroizing<String>, Proof, Instant)>,
    /// Kept while an account is open here: no other window opens it meanwhile.
    holds: std::collections::HashMap<String, accounts::Hold>,
    /// The backend of the shipped app, started with the first account opened here.
    engine: Option<Engine>,
    /// The last gesture in the window, for the lock after a time without any.
    last_activity: Rc<Cell<Instant>>,
    /// When the watch last ran: a long gap since then means the computer slept.
    last_look: Cell<SystemTime>,
    /// True once the password opened the account in this run: a setting lets Touch ID work only
    /// after that.
    password_given: bool,
    revealed: bool,
    phase: Phase,
    target: Target,
    /// The accounts of this computer, to choose the one to unlock, and whether the one chosen
    /// has a recovery code. Read again each time the window locks.
    choices: Vec<Account>,
    has_recovery_code: bool,
    /// The window that gives an account back, with its recovery code or from a guardian.
    recovery: Option<(Entity<RecoveryModal>, Subscription)>,
    background: Arc<Image>,
    /// Where the fingerprint sits in the window, measured at each paint: the native Touch ID view
    /// is laid exactly over it.
    touch_slot: Rc<Cell<Bounds<Pixels>>>,
    /// True while the native Touch ID view is mounted and waiting for a finger (it shows red).
    touch_active: bool,
    #[cfg(target_os = "macos")]
    pending_touch: Option<Task<()>>,
    _subscriptions: [Subscription; 2],
    _activation: Subscription,
    _appearance: Subscription,
    _main: Option<Subscription>,
}

impl UnlockScreen {
    fn new(target: Target, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let password = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(tr("Password")));
        let subscription = cx.subscribe_in(&password, window, |this, _, event: &InputEvent, window, cx| {
            match event {
                InputEvent::PressEnter { .. } => this.unlock(window, cx),
                InputEvent::Change if (this.entry.prompt == Prompt::Touch || this.touch_active)
                    && !this.password.read(cx).value().is_empty() => {
                    // Manual input takes priority over a pending biometric result.
                    this.stop_touch();
                    this.prefer_password();
                    cx.notify();
                }
                _ => cx.notify(),
            }
        });
        let code = cx.new(|cx| InputState::new(window, cx).placeholder("Code 2FA à 6 chiffres"));
        let code_subscription = cx.subscribe_in(&code, window, |this, _, event: &InputEvent, window, cx| {
            match event {
                InputEvent::PressEnter { .. } if this.entry.form == Form::Verify => this.unlock(window, cx),
                InputEvent::PressEnter { .. } => this.submit_code(window, cx),
                _ => cx.notify(),
            }
        });
        // Like the shipped app: Touch ID listens as soon as the window comes to the front, without
        // a click, and stops when another window takes the focus.
        localvault_gpui::ui::apply(&localvault_gpui::settings::Settings::load().theme, window, cx);
        let appearance = cx.observe_window_appearance(window, |this, window, cx| {
            if !matches!(this.phase, Phase::Open(_)) {
                localvault_gpui::ui::apply(&localvault_gpui::settings::Settings::load().theme, window, cx);
            }
        });
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.touch_on_return(window, cx);
                #[cfg(target_os = "macos")]
                this.collect_pending_passkeys(cx);
            } else {
                this.stop_touch();
                cx.notify();
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                if this.update_in(cx, |this, window, cx| this.watch(window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        let (choices, has_recovery_code) = accounts_to_choose(&target);
        let mut screen = Self {
            entry: Entry::new(window, cx),
            gate_text: 14.,
            tray: tray::Tray::default(),
            unlock_generation: 0,
            approvals: approvals::Approvals::default(),
            incoming: incoming::Incoming::default(),
            choices,
            has_recovery_code,
            recovery: None,
            password,
            code,
            awaiting_code: None,
            holds: Default::default(),
            engine: None,
            last_activity: Rc::new(Cell::new(Instant::now())),
            last_look: Cell::new(SystemTime::now()),
            password_given: false,
            revealed: false,
            phase: Phase::Locked { error: None },
            target,
            background: Arc::new(Image::from_bytes(
                ImageFormat::Png,
                include_bytes!("../assets/gate-background.png").to_vec(),
            )),
            touch_slot: Rc::new(Cell::new(Bounds::default())),
            touch_active: false,
            #[cfg(target_os = "macos")]
            pending_touch: None,
            _subscriptions: [subscription, code_subscription],
            _activation: activation,
            _appearance: appearance,
            _main: None,
        };
        // The backend starts with the window for an account, so the browser extension finds
        // LocalVault even while it is locked. A start that fails is tried again at the opening.
        if !matches!(screen.target, Target::Demo(_)) && !accounts::shipped_app_running() {
            let _ = screen.start_engine(window, cx);
        }
        screen.focus_entry(window, cx);
        screen
    }

    fn toggle_reveal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.revealed = !self.revealed;
        let masked = !self.revealed;
        self.password.update(cx, |state, cx| {
            state.set_masked(masked, window, cx);
            state.focus(window, cx);
        });
        cx.notify();
    }

    fn unlock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.phase, Phase::Opening | Phase::Open(_)) {
            return;
        }
        if self.entry.form != Form::Login {
            return self.entry_submit(window, cx);
        }
        if !self.pick_login(cx) { return }
        let password = Zeroizing::new(self.password.read(cx).value().to_string());
        if password.is_empty() {
            self.phase = Phase::Locked {
                error: Some("Mot de passe incorrect".into()),
            };
            cx.notify();
            return;
        }
        self.password
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.stop_touch();
        let path = match self.target.clone() {
            Target::Empty => return,
            Target::Account(account) => return self.open_account(account, password, Proof::Password, None, window, cx),
            Target::Demo(path) => path,
        };
        self.phase = Phase::Opening;
        cx.notify();
        let generation = self.unlock_generation;
        let marker = self.touch_marker();
        // Deriving the key takes about a second: it runs off the interface thread. Once it opens,
        // the password is remembered for Touch ID, as the shipped app does on this screen.
        let opening = cx.background_spawn(async move {
            let opened: Store = open_demo_vault(&path, &password)?;
            #[cfg(target_os = "macos")]
            if let Some(marker) = marker {
                keychain::store(&password)
                    .map_err(|err| format!("Touch ID n'a pas pu être enregistré : {err}"))?;
                std::fs::write(&marker, b"1")
                    .map_err(|err| format!("Touch ID n'a pas pu être enregistré : {err}"))?;
            }
            #[cfg(not(target_os = "macos"))]
            let _ = marker;
            Ok(Vault::local(opened))
        });
        cx.spawn_in(window, async move |this, cx| {
            let outcome = opening.await;
            this.update_in(cx, |this, window, cx| {
                if this.unlock_generation == generation {
                    this.show_vault(outcome, window, cx);
                }
            })
        })
        .detach();
    }

    /// Opens an account of this computer off the interface thread. A computer the account never
    /// saw is asked for the two-factor code, and the opening is tried again with it.
    fn open_account(
        &mut self,
        account: Account,
        password: Zeroizing<String>,
        proof: Proof,
        factor: Option<SecondFactor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.phase = Phase::Opening;
        cx.notify();
        let opened = account.clone();
        let generation = self.unlock_generation;
        let opening = cx.background_spawn(async move {
            // The sync starts with the vault, off the window's thread: the node binds its sockets.
            let outcome = accounts::open(&account, &password, proof, factor.as_ref()).and_then(|(store, hold)| {
                Vault::synced(&account, store).map(|vault| (vault, hold)).map_err(OpenError::Refused)
            });
            (outcome, password)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (outcome, password) = opening.await;
            if this.read_with(cx, |this, _| this.unlock_generation)? != generation {
                return Ok(());
            }
            this.update_in(cx, |this, window, cx| match outcome {
                Err(OpenError::NeedsPassword) => {
                    this.use_password(Some("Saisissez votre mot de passe pour configurer ou confirmer la double authentification.".into()), window, cx);
                }
                Err(OpenError::NeedsEnrollment) => this.enroll_existing(opened, password, window, cx),
                Err(OpenError::Refused(message)) if this.enrolling_existing() => {
                    this.phase = Phase::Locked { error: Some(message.into()) };
                    this.code.update(cx, |state, cx| state.focus(window, cx));
                    cx.notify();
                }
                Err(OpenError::NeedsTotp) => this.ask_code(password, proof, None, window, cx),
                Err(OpenError::Refused(message)) if this.awaiting_code.is_some() => {
                    this.ask_code(password, proof, Some(message), window, cx);
                }
                Err(OpenError::Refused(message)) => this.show_vault(Err(message), window, cx),
                Ok((mut vault, hold)) => {
                    // The backend takes the account in: without it nothing but the entries works.
                    if let Err(message) = this.hand_to_engine(&opened, &vault, proof == Proof::Password, window, cx) {
                        return this.show_vault(Err(message), window, cx);
                    }
                    vault.managed_by_engine();
                    this.holds.insert(opened.id.clone(), hold);
                    this.last_activity.set(Instant::now());
                    this.awaiting_code = None;
                    this.password_given |= proof == Proof::Password;
                    let setup = this.requested_touch(&opened.id, proof);
                    let welcome = std::mem::take(&mut this.entry.welcome);
                    this.entry.clear(window, cx);
                    this.entry.welcome = welcome;
                    this.show_vault(Ok(vault), window, cx);
                    // A vault that could not be shown is closed for the backend as well.
                    if !matches!(this.phase, Phase::Open(_)) {
                        this.holds.remove(&opened.id);
                        if let Some(engine) = &this.engine {
                            engine.lock(&opened.id);
                        }
                    } else if setup {
                        this.enable_touch_after_login(opened.id, password, window, cx);
                    }
                }
            })
        })
        .detach();
    }

    /// Only after the password and any required second factor opened this exact account.
    fn enable_touch_after_login(&self, id: String, password: Zeroizing<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(engine) = self.engine.as_ref().map(|engine| engine.for_account(&id)) else { return };
        let generation = self.unlock_generation;
        let task = cx.background_spawn(async move {
            use vault_desktop_engine::Command;
            macos_embedded_touch::is_available() && engine.run(Command::EnableTouchId {
                account_id: Some(id), password: password.to_string(),
            }).is_ok()
        });
        cx.spawn_in(window, async move |this, cx| {
            let enabled = task.await;
            this.update_in(cx, |this, _, cx| {
                if generation == this.unlock_generation && let Phase::Open(screen) = &this.phase {
                    let message = if enabled {
                        "Touch ID est activé pour ce compte."
                    } else {
                        "Impossible d’activer Touch ID. Réessayez dans Réglages → Sécurité."
                    };
                    screen.update(cx, |screen, cx| screen.say(message, cx));
                }
            })
        }).detach();
    }

    /// Starts the backend the first time a vault opens, and begins serving what it asks of the
    /// window. The settings are saved through it, whichever vault is shown.
    fn start_engine(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        if self.engine.is_none() {
            let engine = Engine::start(env!("CARGO_PKG_VERSION"))?;
            let requests = engine.requests();
            cx.spawn_in(window, async move |this, cx| {
                while let Ok(request) = requests.recv().await {
                    if this.update_in(cx, |this, window, cx| this.serve(request, window, cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
            // The browser extension and the agents talk to the accounts of this computer: the
            // demo vault is none of theirs.
            if !matches!(self.target, Target::Demo(_)) && !cfg!(test) && engine.serve_extension() {
                let backend = engine.clone();
                let registration = cx.background_spawn(async move { localvault_gpui::login::register_browser(&backend) });
                cx.spawn(async move |this, cx| {
                    if let Err(message) = registration.await {
                        this.update(cx, |this, cx| this.menu_error(message, cx)).ok();
                    }
                }).detach();
            }
            self.engine = Some(engine);
        }
        Ok(())
    }

    /// Hands an opened account to the backend.
    fn hand_to_engine(
        &mut self,
        account: &Account,
        vault: &Vault,
        with_password: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.start_engine(window, cx)?;
        let engine = self.engine.as_ref().ok_or("moteur non démarré")?;
        engine.adopt(&account.id, vault, &account.db_path, with_password)
    }

    /// Shows the card that takes the two-factor code, with what went wrong at the last try.
    fn ask_code(
        &mut self,
        password: Zeroizing<String>,
        proof: Proof,
        problem: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let since = self.awaiting_code.as_ref().map_or_else(Instant::now, |(_, _, since)| *since);
        self.awaiting_code = Some((password, proof, since));
        self.phase = Phase::Locked { error: problem.map(SharedString::from) };
        self.code.update(cx, |state, cx| {
            state.set_value("", window, cx);
            state.focus(window, cx);
        });
        cx.notify();
    }

    fn submit_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.phase, Phase::Opening | Phase::Open(_)) {
            return;
        }
        let (Some((password, proof, since)), Target::Account(account)) = (self.awaiting_code.clone(), self.target.clone())
        else {
            return;
        };
        // `TOUCH_AWAITING_CODE_TTL`: a password is not kept waiting for its code for long.
        if since.elapsed() > AWAITING_CODE_TTL {
            self.cancel_code(window, cx);
            self.phase = Phase::Locked { error: Some("Délai dépassé : saisissez à nouveau votre mot de passe.".into()) };
            return;
        }
        let digits: String = self.code.read(cx).value().chars().filter(char::is_ascii_digit).collect();
        if digits.len() != 6 {
            self.phase = Phase::Locked { error: Some("Saisissez le code 2FA à 6 chiffres.".into()) };
            self.code.update(cx, |state, cx| state.focus(window, cx));
            cx.notify();
            return;
        }
        self.open_account(account, password, proof, Some(SecondFactor::Code(digits)), window, cx);
    }

    /// Back to the password: the one already given is forgotten.
    fn cancel_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // An opening on its way finishes first: it either opens the account or comes back here.
        if matches!(self.phase, Phase::Opening) {
            return;
        }
        self.awaiting_code = None;
        self.entry.cancel_setup();
        self.use_password(None, window, cx);
    }

    /// Keep password mode until an explicit retry or a new foreground visit.
    fn use_password(&mut self, error: Option<SharedString>, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_touch();
        self.prefer_password();
        self.phase = Phase::Locked { error };
        self.password.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    /// Mounts Apple's own Touch ID view over the fingerprint and waits for a finger, like the
    /// shipped app: the fingerprint turns red, and a recognised finger opens the vault.
    #[cfg(target_os = "macos")]
    fn start_touch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.touch_active || !matches!(self.phase, Phase::Locked { .. }) {
            return;
        }
        // The Keychain itself is only read once the finger is recognised, and off this thread:
        // macOS may hold that read while it asks for an authorisation.
        if !self.touch_ready() {
            return self.use_password(Some(self.touch_refusal().into()), window, cx);
        }
        let Some(ns_window) = ns_window_ptr(window) else {
            return self.use_password(Some("Fenêtre macOS introuvable pour Touch ID.".into()), window, cx);
        };
        let rect = touch_view_rect(self.touch_slot.get());
        let generation = macos_embedded_touch::next_generation();
        if !macos_embedded_touch::mount_on_main_thread(ns_window, generation, rect) {
            return self.use_password(Some("Touch ID indisponible sur ce Mac.".into()), window, cx);
        }
        self.touch_active = true;
        if !self.engine.as_ref().is_some_and(Engine::agents_suspended) {
            self.phase = Phase::Locked { error: None };
        }
        cx.notify();
        let (sender, receiver) = async_channel::bounded::<TouchOutcome>(1);
        cx.spawn_in(window, async move |this, cx| {
            // One layout pass first, so Touch ID starts listening without a second click.
            cx.background_executor()
                .timer(std::time::Duration::from_millis(40))
                .await;
            this.update_in(cx, |this, window, cx| {
                if !this.touch_active || macos_embedded_touch::current_generation() != generation {
                    return;
                }
                // No evaluation has started. Resume waiting if AppKit changed focus during layout.
                if !touch_window(window).is_some_and(|(app, native)| app.isActive() && native.isKeyWindow()) {
                    this.stop_touch();
                    this.schedule_touch(window, cx);
                    cx.notify();
                    return;
                }
                if let Some(ns_window) = ns_window_ptr(window) {
                    macos_embedded_touch::evaluate_on_main_thread(
                        ns_window,
                        generation,
                        "déverrouiller LocalVault",
                        move |_, outcome| {
                            let _ = sender.try_send(outcome);
                        },
                    );
                }
            })?;
            let outcome = receiver.recv().await.ok();
            this.update_in(cx, |this, window, cx| {
                if macos_embedded_touch::current_generation() != generation {
                    return;
                }
                this.stop_touch();
                // AppKit can resign the key window before GPUI delivers its blur event.
                // Discard a late result without switching the next visit to password mode.
                if !touch_window(window).is_some_and(|(app, native)| app.isActive() && native.isKeyWindow()) {
                    cx.notify();
                    return;
                }
                match outcome {
                    Some(TouchOutcome::Success) if this.touch_ready() => this.open_remembered(window, cx),
                    Some(TouchOutcome::Success) => this.use_password(Some(this.touch_refusal().into()), window, cx),
                    Some(TouchOutcome::Failed { canceled: true, .. }) | None => this.use_password(None, window, cx),
                    Some(TouchOutcome::Failed { message, .. }) => this.use_password(Some(message.into()), window, cx),
                    Some(TouchOutcome::Unavailable) => {
                        this.use_password(Some("Touch ID indisponible sur ce Mac.".into()), window, cx);
                    }
                }
                cx.notify();
            })
        })
        .detach();
    }

    #[cfg(target_os = "macos")]
    fn can_auto_touch(&self, cx: &App) -> bool {
        // A suspended agent cannot request an unlock. The foreground owner
        // can still authenticate here. Only session adoption resumes access.
        !self.touch_active
            && matches!(self.phase, Phase::Locked { .. })
            && !self.form_active()
            && self.awaiting_code.is_none()
            && self.recovery.is_none()
            && self.password.read(cx).value().is_empty()
            && (self.entry.prompt == Prompt::Touch || matches!(self.target, Target::Demo(_)))
    }

    fn stop_touch(&mut self) {
        #[cfg(target_os = "macos")]
        { self.pending_touch = None; }
        if self.touch_active {
            self.touch_active = false;
            macos_embedded_touch::next_generation();
            macos_embedded_touch::unmount_on_main_thread(None);
        }
    }

    /// Opens the vault with the password remembered in the Keychain, once Touch ID said yes.
    #[cfg(target_os = "macos")]
    fn open_remembered(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reset_inputs(window, cx);
        self.phase = Phase::Opening;
        cx.notify();
        let generation = self.unlock_generation;
        let path = match self.target.clone() {
            Target::Empty => return,
            Target::Demo(path) => path,
            Target::Account(account) => {
                // Nothing is read from the Keychain for an account the shipped app holds.
                if accounts::shipped_app_running() {
                    let refusal = "LocalVault est ouvert : quittez-le pour ouvrir ce compte ici.".to_string();
                    return self.show_vault(Err(refusal), window, cx);
                }
                let reading = {
                    let account = account.clone();
                    cx.background_spawn(async move { accounts::touch_password(&account) })
                };
                cx.spawn_in(window, async move |this, cx| {
                    let read = reading.await;
                    if this.read_with(cx, |this, _| this.unlock_generation)? != generation {
                        return Ok(());
                    }
                    this.update_in(cx, |this, window, cx| match read {
                        Ok(password) => this.open_account(account, password, Proof::TouchId, None, window, cx),
                        Err(message) => this.show_vault(Err(message), window, cx),
                    })
                })
                .detach();
                return;
            }
        };
        let opening = cx.background_spawn(async move {
            let password = keychain::read()?;
            open_demo_vault(&path, &password).map(Vault::local)
        });
        cx.spawn_in(window, async move |this, cx| {
            let outcome = opening.await;
            this.update_in(cx, |this, window, cx| {
                if this.unlock_generation == generation {
                    this.show_vault(outcome, window, cx);
                }
            })
        })
        .detach();
    }

    /// Shows the main screen over an opened vault, or the reason it did not open.
    fn show_vault(&mut self, opened: Result<Vault, String>, window: &mut Window, cx: &mut Context<Self>) {
        let built = opened
            .and_then(|vault| self.start_engine(window, cx).map(|()| vault))
            .and_then(Snapshot::of)
            .map(|snapshot| match &self.target {
                Target::Account(account) => snapshot.named(&account.name).identified(&account.id),
                Target::Empty | Target::Demo(_) => snapshot,
            })
            .map(|snapshot| match self.engine.clone() {
                Some(engine) => match &self.target {
                    Target::Account(account) => snapshot.with_engine(engine.for_account(&account.id)),
                    Target::Empty | Target::Demo(_) => snapshot.with_engine(engine),
                },
                None => snapshot,
            })
            .map(|snapshot| cx.new(|cx| MainScreen::new(snapshot, window, cx)));
        match built {
            Ok(screen) => {
                screen.update(cx, |screen, cx| {
                    for id in self.holds.keys() { screen.include_unlocked(id, cx); }
                });
                self._main = Some(cx.subscribe_in(&screen, window, |this, _, event, window, cx| match event {
                    MainEvent::Signup => {
                        if !this.browser_busy() {
                            this.lock(window, cx);
                            this.change_form(Form::Signup, window, cx);
                        }
                    }
                    MainEvent::Lock => this.lock(window, cx),
                    MainEvent::AccountsChanged => {
                        this.choices = accounts::accounts();
                        this.holds.retain(|id, _| this.choices.iter().any(|a| &a.id == id));
                        this.refresh_menu(cx);
                    }
                    MainEvent::ShowAccount(account_id) => this.show_account(account_id, window, cx),
                }));
                self.approvals.browser_opened();
                if let Some(offer_import) = self.entry.welcome.take() {
                    screen.update(cx, |screen, cx| screen.start_welcome(offer_import, window, cx));
                }
                self.phase = Phase::Open(screen);
                #[cfg(target_os = "macos")]
                self.collect_pending_passkeys(cx);
                self.refresh_menu(cx);
                self.deliver_external(window, cx);
            }
            Err(message) => self.use_password(Some(message.into()), window, cx),
        }
        cx.notify();
    }

    #[cfg(target_os = "macos")]
    fn collect_pending_passkeys(&self, cx: &mut Context<Self>) {
        let (Phase::Open(_), Target::Account(account), Some(engine), [only]) =
            (&self.phase, &self.target, &self.engine, self.choices.as_slice())
        else {
            return;
        };
        if only.id != account.id {
            return;
        }
        let account_id = account.id.clone();
        let engine = engine.clone();
        cx.background_spawn(async move { engine.collect_pending_passkeys(&account_id) }).detach();
    }

    /// Present once a password is remembered for Touch ID, so nothing has to read the Keychain
    /// just to know it (the shipped app keeps the same kind of marker).
    fn touch_marker(&self) -> Option<PathBuf> {
        match &self.target {
            Target::Demo(path) => Some(path.with_file_name("touchid.enabled")),
            Target::Empty | Target::Account(_) => None,
        }
    }

    /// True once Touch ID can open what this window unlocks: a password is remembered for it
    /// and, for an account, this desktop's unlock settings allow it now.
    #[cfg(target_os = "macos")]
    fn touch_ready(&self) -> bool {
        if self.form_active() || self.email_needed() { return false }
        match &self.target {
            Target::Empty => false,
            Target::Demo(_) => self.touch_marker().is_some_and(|marker| marker.exists()),
            Target::Account(account) => {
                if !localvault_gpui::device::login_seen(&account.db_path) { return false }
                let policy = accounts::touch_policy(account, self.password_given);
                policy.allowed && policy.allow_biometrics
            }
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn touch_ready(&self) -> bool {
        false
    }

    /// Why Touch ID cannot open it now.
    #[cfg(target_os = "macos")]
    fn touch_refusal(&self) -> String {
        const NOTHING_REMEMBERED: &str =
            "Aucun mot de passe enregistré pour Touch ID. Déverrouillez une fois avec votre mot de passe.";
        match &self.target {
            Target::Empty | Target::Demo(_) => NOTHING_REMEMBERED.into(),
            Target::Account(account) => {
                let policy = accounts::touch_policy(account, self.password_given);
                match policy.reason {
                    Some(reason) => reason,
                    None if policy.allowed => "Touch ID est désactivé dans Sécurité.".into(),
                    None => NOTHING_REMEMBERED.into(),
                }
            }
        }
    }

    /// Every two seconds while an account is open: it closes here as soon as the shipped app
    /// starts (two programs never write one vault), and after the time without a gesture that
    /// the settings give, or when the computer sleeps or its screen locks unless the settings
    /// say otherwise.
    fn watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Looked at on every round, open or not, so the gap is always one round long.
        let now = SystemTime::now();
        let slept = accounts::slept_since(self.last_look.replace(now), now);
        if self.form_active() && accounts::locks_with_the_screen() && (slept || accounts::screen_locked()) {
            self.lock(window, cx);
            return;
        }
        self.expire_signup(window, cx);
        if self.engine.as_ref().is_some_and(Engine::agents_suspended)
            && (!self.holds.is_empty() || matches!(self.phase, Phase::Open(_)))
        {
            self.lock_saying(Some(tr("Agent read limit reached in five minutes. Unlock LocalVault to resume.")), window, cx);
            return;
        }
        if self.holds.is_empty() {
            return;
        }
        if matches!(self.phase, Phase::Open(_)) {
            self.poll_client(cx);
        }
        if accounts::shipped_app_running() {
            self.lock_saying(Some("LocalVault vient de s'ouvrir : ce compte a été refermé ici."), window, cx);
        } else if (accounts::locks_with_the_screen() && (slept || accounts::screen_locked()))
            || accounts::auto_lock_after().is_some_and(|limit| self.last_activity.get().elapsed() >= limit)
        {
            self.lock_saying(None, window, cx);
        }
    }

    fn reset_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.revealed = false;
        self.password.update(cx, |state, cx| {
            state.set_value("", window, cx);
            state.set_masked(true, window, cx);
        });
        self.code.update(cx, |state, cx| state.set_value("", window, cx));
    }

    fn lock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.lock_saying(None, window, cx);
    }

    fn lock_saying(&mut self, reason: Option<&'static str>, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_touch();
        self.stop_approvals(cx);
        self.unlock_generation = self.unlock_generation.wrapping_add(1);
        self.recovery = None;
        self.awaiting_code = None;
        self.entry.clear(window, cx);
        self.reset_inputs(window, cx);
        if let Some(engine) = &self.engine {
            engine.lock_all();
        }
        // Dropping the main screen closes the vault and forgets its keys.
        self._main = None;
        self.holds.clear();
        (self.choices, self.has_recovery_code) = accounts_to_choose(&self.target);
        self.phase = Phase::Locked { error: reason.map(SharedString::from) };
        self.refresh_menu(cx);
        self.focus_entry(window, cx);
        cx.notify();
    }

    // Wait for both the AppKit activation and the first layout. A new show request
    // replaces the pending wait. Never retry an authentication or a user cancellation.
    #[cfg(target_os = "macos")]
    fn schedule_touch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.wait_for_touch(window, cx, |window| {
            // An active app may still have no key window after launch. Do not disturb
            // another app, a dialog, or a window that was deliberately hidden.
            let Some((app, native)) = touch_window(window) else { return false };
            if !app.isActive() { return false }
            if app.keyWindow().is_none() {
                native.makeKeyWindow();
            }
            native.isKeyWindow()
        });
    }

    #[cfg(target_os = "macos")]
    fn wait_for_touch(&mut self, window: &mut Window, cx: &mut Context<Self>, ready: impl Fn(&Window) -> bool + 'static) {
        if !self.can_auto_touch(cx) {
            return;
        }
        self.pending_touch = Some(cx.spawn_in(window, async move |this, cx| {
            // AppKit activation can outlast the first second without another GPUI event.
            // Only wait for readiness. stop_touch cancels this task on blur or manual input.
            let initial = [16, 32, 48, 80, 120, 160, 240, 320];
            for delay in initial.into_iter().chain(std::iter::repeat(500)) {
                cx.background_executor().timer(Duration::from_millis(delay)).await;
                let waiting = this.update_in(cx, |this, window, cx| {
                    if !this.can_auto_touch(cx) {
                        return false;
                    }
                    let size = this.touch_slot.get().size;
                    if size.width <= px(0.) || size.height <= px(0.) || !ready(window) {
                        return true;
                    }
                    if this.touch_ready() {
                        this.start_touch(window, cx);
                    }
                    false
                });
                if !matches!(waiting, Ok(true)) {
                    break;
                }
            }
        }));
    }

    #[cfg(not(target_os = "macos"))]
    fn schedule_touch(&mut self, _: &mut Window, _: &mut Context<Self>) {}

    fn show_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        tray::show(window, cx);
        // Showing an already active window does not produce an activation event.
        self.touch_on_return(window, cx);
    }

    /// Switch views without retaining the old screen, its draft or any revealed password.
    fn show_account(&mut self, account_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.recovery.is_some() || self.browser_busy() {
            return;
        }
        let Some(account) = accounts::accounts().into_iter().find(|account| account.id == account_id) else {
            return;
        };
        if matches!(self.phase, Phase::Opening) || matches!(&self.target, Target::Account(shown) if shown.id == account.id) {
            return;
        }
        self.stop_touch();
        self.stop_approvals(cx);
        self.unlock_generation = self.unlock_generation.wrapping_add(1);
        let switching = match (&self.phase, &self.target) {
            (Phase::Open(_), Target::Account(from)) => Some((from.id.clone(), account.id.clone())),
            _ => None,
        };
        self._main = None;
        self.phase = Phase::Locked { error: None };
        self.entry.clear(window, cx);
        self.entry.switching = switching;
        self.reset_inputs(window, cx);
        self.awaiting_code = None;
        self.password_given = false;
        self.target = Target::Account(account);
        (self.choices, self.has_recovery_code) = accounts_to_choose(&self.target);
        self.refresh_menu(cx);
        if self.holds.contains_key(account_id) {
            if let Some(vault) = self.engine.as_ref().and_then(|engine| engine.opened_vault(account_id)) {
                self.last_activity.set(Instant::now());
                self.show_vault(Ok(vault), window, cx);
                if matches!(self.phase, Phase::Open(_)) {
                    return;
                }
                if let Some(engine) = &self.engine {
                    engine.lock(account_id);
                }
            }
            self.holds.remove(account_id);
            self.refresh_menu(cx);
        }
        self.focus_entry(window, cx);
        cx.notify();
    }

    /// Resolve the typed address before offering a recovery code. Keep the profile private.
    fn open_recovery(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let restore = matches!(self.target, Target::Empty);
        if !restore && !self.pick_login(cx) { return }
        if !restore && !self.has_recovery_code {
            return self.menu_error("Aucun code de récupération n’est configuré pour ce compte.".into(), cx);
        }
        if let Err(message) = self.start_engine(window, cx) {
            self.phase = Phase::Locked { error: Some(message.into()) };
            return cx.notify();
        }
        let Some(engine) = self.engine.clone() else {
            return;
        };
        let account = match &self.target {
            Target::Account(account) => Some((account.id.clone(), "mon compte".into())),
            Target::Empty => None,
            _ => return,
        };
        self.stop_touch();
        self.entry.cancel_setup();
        let modal = cx.new(|cx| RecoveryModal::new(engine, account, None, false, if restore { Way::File } else { Way::Code }, window, cx));
        modal.update(cx, |modal, cx| modal.focus(window, cx));
        let generation = self.unlock_generation;
        let watch = cx.subscribe_in(&modal, window, move |this, _, event, window, cx| {
            if this.unlock_generation != generation {
                return;
            }
            this.recovery = None;
            match event {
                RecoveryEvent::Close => this.focus_entry(window, cx),
                // The account is back under this password: it opens like any other.
                RecoveryEvent::Done { account_id, password } => {
                    if let Some(account) = accounts::accounts().into_iter().find(|account| &account.id == account_id) {
                        this.awaiting_code = None;
                        this.target = Target::Account(account.clone());
                        (this.choices, this.has_recovery_code) = accounts_to_choose(&this.target);
                        this.open_account(account, password.clone(), Proof::Password, None, window, cx);
                    }
                }
            }
            cx.notify();
        });
        self.recovery = Some((modal, watch));
        cx.notify();
    }

    /// The strip under the traffic lights: empty, so the window is one surface, and it drags the
    /// window as the title bar it replaces did.
    fn titlebar(&self) -> impl IntoElement {
        div()
            .id("titlebar")
            .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(36.))
    }

    /// `.gate-head`: the dark emblem, the title and the line under it.
    fn head(&self, title: &str, subtitle: &'static str) -> Div {
        div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .size(px(56.))
                    .mb(px(4.))
                    .rounded(px(16.))
                    .bg(linear_gradient(
                        155.,
                        linear_color_stop(rgb(0x1d1d1f), 0.),
                        linear_color_stop(rgb(0x3a3a3f), 1.),
                    ))
                    .shadow(vec![
                        BoxShadow {
                            color: rgba_hex(0x000000, 0.16),
                            offset: point(px(0.), px(10.)),
                            blur_radius: px(24.),
                            spread_radius: px(0.),
                            inset: false,
                        },
                        BoxShadow {
                            color: rgba_hex(0xffffff, 0.14),
                            offset: point(px(0.), px(1.)),
                            blur_radius: px(0.),
                            spread_radius: px(0.),
                            inset: true,
                        },
                    ])
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(paths::LOCK, 26., 0xf0dfb8)),
            )
            .child(
                div()
                    .text_size(px(24.))
                    .line_height(px(27.6))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(ink_color()))
                    .max_w_full().truncate()
                    .child(title.to_owned()),
            )
            .child(
                div()
                    .max_w(px(310.))
                    .text_size(px(13.5))
                    .text_color(rgb(secondary_color()))
                    .text_center()
                    .child(subtitle),
            )
    }

    /// `.gate-code-step`: the field for the two-factor code, what went wrong, Annuler and Ouvrir.
    fn code_step(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.code.focus_handle(cx).is_focused(window);
        let busy = matches!(self.phase, Phase::Opening);
        let mut field = div()
            .w_full()
            .h(px(44.))
            .rounded(px(11.))
            .border_1()
            .border_color(if focused { rgb(accent_color()).into() } else { rgba_hex(0x000000, 0.16) })
            .bg(rgb(surface_color()))
            .flex()
            .items_center()
            .px(px(11.))
            .text_size(px(13.5))
            .text_color(rgb(ink_color()))
            .child(Input::new(&self.code).appearance(false).w_full());
        if focused {
            field = field.shadow(vec![BoxShadow {
                color: rgba_hex(accent_color(), 0.2),
                offset: point(px(0.), px(0.)),
                blur_radius: px(0.),
                spread_radius: px(3.),
                inset: false,
            }]);
        }
        let button = |id: &'static str, text: &'static str| {
            div()
                .id(id)
                .h(px(34.))
                .rounded(px(9.))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .child(text)
        };
        let mut step = div().w_full().flex().flex_col().gap(px(14.)).child(field);
        if let Phase::Locked { error: Some(error) } = &self.phase {
            step = step.child(
                div()
                    .w_full()
                    .py(px(10.))
                    .px(px(12.))
                    .rounded(px(10.))
                    .bg(rgba_hex(danger_color(), 0.1))
                    .text_color(rgb(danger_color()))
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(error.clone()),
            );
        }
        step.child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .child(
                    button("code-cancel", "Annuler")
                        .px(px(10.))
                        .opacity(if busy { 0.65 } else { 1. })
                        .text_color(rgb(secondary_color()))
                        .hover(|style| style.bg(rgba_hex(0x000000, 0.048)))
                        .on_click(cx.listener(|this, _, window, cx| this.cancel_code(window, cx))),
                )
                .child(
                    button("code-open", "Ouvrir")
                        .px(px(13.))
                        .opacity(if busy { 0.65 } else { 1. })
                        .bg(rgb(accent_color()))
                        .text_color(rgb(0xffffff))
                        .hover(|style| style.bg(rgb(accent_hover_color())))
                        .on_click(cx.listener(|this, _, window, cx| this.submit_code(window, cx))),
                ),
        )
    }

    /// `.embedded-touch-panel`: the fingerprint and its caption, above the password.
    fn touch_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let slot = self.touch_slot.clone();
        #[cfg(target_os = "macos")]
        let active = self.touch_active;
        div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .pt(px(6.))
            .pb(px(4.))
            .child(
                div()
                    .id("touch-id")
                    .size(px(68.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .relative()
                    .child(
                        canvas(
                            move |bounds, _window, _| {
                                slot.set(bounds);
                                // The centered form moves when an error appears or the window resizes.
                                // Move the existing AppKit view without restarting authentication.
                                #[cfg(target_os = "macos")]
                                if active && let Some(ptr) = ns_window_ptr(_window) {
                                    macos_embedded_touch::update_rect_on_main_thread(ptr, touch_view_rect(bounds));
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    // Hidden while Apple's own view sits on top of it (`.is-mounted svg`).
                    .when(!self.touch_active, |slot| slot.child(icon(if cfg!(target_os = "macos") { paths::TOUCH } else { paths::LOCK }, 26., ink_color())))
                    .on_click(cx.listener(|this, _, window, cx| {
                        #[cfg(target_os = "macos")]
                        this.start_touch(window, cx);
                        #[cfg(not(target_os = "macos"))]
                        this.password.update(cx, |state, cx| state.focus(window, cx));
                    })),
            )
            .child(
                div()
                    .debug_selector(|| "touch-caption".into())
                    .text_size(px(12.))
                    .text_color(rgb(ink_color()))
                    .text_center()
                    .child(if self.touch_active {
                        tr("Rest your finger on Touch ID to unlock LocalVault.")
                    } else if self.entry.prompt == Prompt::Touch || self.touch_ready() {
                        tr("Unlock with Touch ID or your password")
                    } else {
                        tr("Unlock with your password")
                    }),
            )
    }

    /// `.gate-unlock-row`: the 44 px password box with the eye and the arrow inside it.
    fn unlock_row(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.password.focus_handle(cx).is_focused(window);
        let has_value = !self.password.read(cx).value().is_empty();
        let busy = matches!(self.phase, Phase::Opening);
        let mut field = div()
            .debug_selector(|| "entry-password".into())
            .relative()
            .w_full()
            .h(px(44.))
            .flex_none()
            .rounded(px(11.))
            .border_1()
            .border_color(if focused {
                rgb(accent_color()).into()
            } else {
                rgba_hex(0x000000, 0.16)
            })
            .bg(rgb(surface_color()))
            .flex()
            .items_center()
            .pl(px(11.))
            .pr(px(if self.entry.form == Form::Login { 76. } else { 42. }))
            .text_size(px(13.5))
            .text_color(rgb(ink_color()))
            .child(Input::new(&self.password).appearance(false).w_full());
        if focused {
            field = field.shadow(vec![BoxShadow {
                color: rgba_hex(accent_color(), 0.2),
                offset: point(px(0.), px(0.)),
                blur_radius: px(0.),
                spread_radius: px(3.),
                inset: false,
            }]);
        }
        let eye = div()
            .id("eye")
            .absolute()
            .right(px(if self.entry.form == Form::Login { 40. } else { 6. }))
            .size(px(30.))
            .rounded(px(8.))
            .flex()
            .items_center()
            .justify_center()
            .hover(|style| style.bg(rgba_hex(0x000000, 0.048)))
            .child(icon(if self.revealed { paths::EYE_OFF } else { paths::EYE }, 16., secondary_color()))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_reveal(window, cx)));
        let arrow = div()
            .id("submit")
            .absolute()
            .right(px(6.))
            .size(px(32.))
            .rounded(px(8.))
            .flex()
            .items_center()
            .justify_center()
            .opacity(if busy { 0.65 } else { 1. })
            .bg(rgb(if has_value { accent_color() } else { subtle_color() }))
            .hover(move |style| {
                if has_value {
                    style.bg(rgb(accent_hover_color()))
                } else {
                    style.bg(rgba_hex(0x000000, 0.075))
                }
            })
            .child(icon(
                paths::ARROW_RIGHT,
                16.,
                if has_value { 0xffffff } else { secondary_color() },
            ))
            .on_click(cx.listener(|this, _, window, cx| this.unlock(window, cx)));
        div().w_full().flex().items_center().gap(px(8.)).child(field.child(eye).when(self.entry.form == Form::Login, |field| field.child(arrow)))
    }
}

/// Serves one thing the backend asks of the window, on the window's thread.
impl UnlockScreen {
    /// Serves what the backend asks of the window, and follows what it did at the request of
    /// the browser extension: an account it opened shows, one it closed locks here too.
    fn serve(&mut self, request: Request, window: &mut Window, cx: &mut Context<Self>) {
        match request {
            Request::MenuBar { keep, menu } => self.configure_tray(keep, menu, cx),
            Request::Event(event, payload) => match event.as_str() {
                "refresh-app-menu" => self.refresh_menu(cx),
                "site-icon-cached" => {
                    if let Phase::Open(screen) = &self.phase
                        && let Some(host) = payload.as_str()
                    {
                        screen.update(cx, |screen, cx| screen.site_icon_cached(host, cx));
                    }
                }
                "browser-unlock-request" => self.browser_request(&payload, window, cx),
                "browser-unlock-request-ended" => {
                    if let Some(id) = payload.as_str() {
                        self.end_request(id, cx);
                    }
                }
                "vault-unlocked" => self.show_opened_by_engine(payload.as_str(), window, cx),
                "vault-locked" if matches!(self.target, Target::Account(_)) => {
                    self.lock(window, cx);
                }
                "focus-unlock-account" => {
                    if let Some(account_id) = payload.as_str() {
                        self.turn_to(account_id, window, cx);
                    }
                }
                // The entries reload from the vault's own changes.
                _ => {}
            },
            request => serve(self, request, window, cx),
        }
    }

    /// Shows the account of this window once the backend opened it by itself.
    fn show_opened_by_engine(&mut self, opened: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let Target::Account(current) = &self.target else { return };
        let Some(engine) = self.engine.clone() else { return };
        let id = opened.unwrap_or(&current.id);
        if self.form_active() && !self.holds.contains_key(id) {
            engine.lock(id);
            return;
        }
        if self.holds.contains_key(id) {
            return;
        }
        if engine.closing() {
            let id = id.to_owned();
            cx.spawn_in(window, async move |this, cx| {
                cx.background_spawn(async move { engine.wait_closed() }).await;
                this.update_in(cx, |this, window, cx| this.show_opened_by_engine(Some(&id), window, cx))
            }).detach();
            return;
        }
        let Some(vault) = engine.opened_vault(id) else { return };
        let Some(account) = accounts::accounts().into_iter().find(|account| account.id == id) else {
            return engine.lock(id);
        };
        let Ok(hold) = accounts::hold_opened(&account) else {
            return engine.lock(id);
        };
        let visible = current.id == id;
        self.holds.insert(account.id.clone(), hold);
        self.last_activity.set(Instant::now());
        self.refresh_menu(cx);
        if !visible {
            if let Phase::Open(screen) = &self.phase {
                screen.update(cx, |screen, cx| screen.include_unlocked(&account.id, cx));
            }
            return;
        }
        self.stop_touch();
        self.unlock_generation = self.unlock_generation.wrapping_add(1);
        self.awaiting_code = None;
        self.show_vault(Ok(vault), window, cx);
        if !matches!(self.phase, Phase::Open(_)) {
            self.holds.remove(&account.id);
            engine.lock(&account.id);
        }
    }

    /// Turns the locked window to the account the browser asks to open.
    fn turn_to(&mut self, account_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let on_it = matches!(&self.target, Target::Account(account) if account.id == account_id);
        if self.form_active() || on_it || !matches!(self.phase, Phase::Locked { .. }) || self.awaiting_code.is_some()
            || self.browser_busy() || self.recovery.is_some() || !self.password.read(cx).value().is_empty()
        {
            return;
        }
        self.show_account(account_id, window, cx);
    }
}

fn serve(screen: &mut UnlockScreen, request: Request, window: &mut Window, cx: &mut Context<UnlockScreen>) {
    // A panel answers later: its choice goes back to the backend off the window's thread.
    fn answer(chosen: PathChosen, picked: impl Future<Output = Option<PathBuf>> + 'static, cx: &mut App) {
        cx.spawn(async move |_| chosen(picked.await)).detach();
    }
    let open_panel = |files: bool, cx: &mut App| {
        let picked = cx.prompt_for_paths(PathPromptOptions { files, directories: !files, multiple: false, prompt: None });
        async move { picked.await.ok().and_then(Result::ok).flatten().and_then(|paths| paths.into_iter().next()) }
    };
    match request {
        // Events are followed by the screen that holds the account.
        Request::Event(..) | Request::MenuBar { .. } => {}
        Request::Task(task) => task(),
        Request::ShowWindow => screen.show_window(window, cx),
        Request::PickFile(_, chosen) => {
            let picked = open_panel(true, cx);
            answer(chosen, picked, cx);
        }
        Request::PickFolder(_, chosen) => {
            let picked = open_panel(false, cx);
            answer(chosen, picked, cx);
        }
        Request::SaveFile(dialog, chosen) => {
            // Where the panel opens when the backend names no folder: the person's own.
            let folder = dialog.directory.clone().or_else(|| std::env::var_os("HOME").map(PathBuf::from)).unwrap_or_default();
            let picked = cx.prompt_for_new_path(&folder, dialog.file_name.as_deref());
            answer(chosen, async move { picked.await.ok().and_then(Result::ok).flatten() }, cx);
        }
    }
}

impl Render for UnlockScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // `.gate-card` children: 400 px wide at most, 18 px apart, centred in the window.
        let mut card = div()
            .w_full()
            .max_w(px(400.))
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(if self.awaiting_code.is_some() {
                self.head("Confirmer la connexion", CONFIRM_LOGIN_INTRO)
            } else {
                match self.entry.form {
                    Form::Login => self.head("LocalVault", tr("Your universal vault."))
                        .when_some(self.switch_name(), |head, name| {
                            head.child(
                                div()
                                    .max_w_full()
                                    .truncate()
                                    .text_size(px(16.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(ink_color()))
                                    .child(name.to_owned()),
                            )
                        }),
                    Form::Signup => self.head(tr("Sign up"), "Choisissez un mot de passe unique d’au moins 12 caractères avec lettres, chiffres et symboles."),
                    Form::Verify if self.enrolling_existing() => self.head("Activer la double authentification", "Scannez ce code QR avec une autre application d’authentification, puis saisissez le code à six chiffres pour déverrouiller votre compte."),
                    Form::Verify => self.head("Double authentification", "Scannez ce QR avec une autre application d’authentification. Saisissez les six chiffres affichés. Ce code est personnel, même si vous êtes invité."),
                    Form::Pair => self.head(localvault_gpui::language::tr("I already have an account"), self.entry.link_hint()),
                }
            });
        if let Some(request) = self.gate_request(cx) {
            card = card.child(request);
        }
        match &self.phase {
            Phase::Locked { .. } | Phase::Opening if self.awaiting_code.is_some() => {
                card = card.child(self.code_step(window, cx));
            }
            Phase::Locked { error } => {
                card = card.child(self.entry_body(window, cx));
                if let Some(error) = error {
                    card = card.child(
                        div()
                            .w_full()
                            .py(px(10.))
                            .px(px(12.))
                            .rounded(px(10.))
                            .bg(rgba_hex(danger_color(), 0.1))
                            .text_color(rgb(danger_color()))
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(error.clone()),
                    );
                }
            }
            Phase::Opening => {
                card = card.child(div().text_center().child("Veuillez patienter…"));
            }
            Phase::Open(screen) => {
                let (moved, pressed, typed) = (self.last_activity.clone(), self.last_activity.clone(), self.last_activity.clone());
                return div()
                    .size_full()
                    .on_mouse_move(move |_, _, _| moved.set(Instant::now()))
                    .capture_any_mouse_down(move |_, _, _| pressed.set(Instant::now()))
                    .capture_key_down(move |_, _, _| typed.set(Instant::now()))
                    .child(screen.clone())
                    .when_some(self.permission_layer(cx), |body, layer| body.child(layer))
                    .into_any_element();
            }
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .font_family(FONT_SANS)
            .text_size(px(self.gate_text))
            .line_height(relative(1.45))
            .relative()
            .bg(rgb(window_color()))
            .text_color(rgb(ink_color()))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_center()
                    .px(px(24.))
                    .py(px(40.))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .right_0()
                            .flex()
                            .justify_center()
                            .child(img(self.background.clone()).w(px(1800.)).h(px(760.)).flex_none().opacity(if localvault_gpui::ui::is_dark() { 0.09 } else { 1. })),
                    )
                    .child(div().id("entry-scroll").size_full().overflow_y_scroll()
                        .child(div().w_full().min_h_full().flex().flex_col().items_center().justify_center().child(card.flex_none()))),
            )
            .child(self.titlebar())
            .when_some(self.recovery.as_ref(), |gate, (modal, _)| gate.child(modal.clone()))
            .into_any_element()
    }
}

/// The accounts the lock screen offers, and whether the one it unlocks has a recovery code. The
/// demo vault stands alone: nothing of the accounts of this computer is read for it.
fn accounts_to_choose(target: &Target) -> (Vec<Account>, bool) {
    match target {
        Target::Account(account) => (accounts::accounts(), Store::has_recovery_code_on_disk(&account.db_path)),
        Target::Empty | Target::Demo(_) => (Vec::new(), false),
    }
}

/// First launch of the pilot: makes the demo vault with a random password and remembers it for
/// Touch ID, so the lock screen can be tried with a finger straight away.
#[cfg(target_os = "macos")]
fn prepare_demo_vault(path: &Path) -> Result<(), String> {
    if path.exists() {
        return Ok(());
    }
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).map_err(|err| format!("Hasard indisponible : {err}"))?;
    let password = Zeroizing::new(hex::encode(bytes));
    drop(open_demo_vault(path, &password)?);
    keychain::store(&password)?;
    std::fs::write(path.with_file_name("touchid.enabled"), b"1").map_err(|err| err.to_string())
}

fn main() {
    if std::env::args_os().nth(1).is_some_and(|arg| arg == "--version") {
        println!("LocalVault GPUI {}", localvault_gpui::display_version());
        return;
    }
    if std::env::args_os().any(|arg| arg == localvault_gpui::login::HIDDEN) && accounts::shipped_app_running() {
        return;
    }
    localvault_gpui::language::apply(&localvault_gpui::settings::Settings::load().language);
    let demo = std::env::args_os().any(|arg| arg == "--demo");
    let account = if demo { None } else { accounts::accounts().into_iter().next() };
    let target = match account {
        Some(account) => Target::Account(account),
        None if !demo => Target::Empty,
        None => {
            #[cfg(target_os = "macos")]
            if let Err(message) = prepare_demo_vault(&demo_vault_path()) {
                eprintln!("[pilot] demo vault not prepared: {message}");
            }
            Target::Demo(demo_vault_path())
        }
    };
    let (sender, requests) = async_channel::bounded(8);
    incoming::send(&sender, std::env::args_os().skip(1).filter_map(|arg| arg.into_string().ok()));
    let app = gpui_kit::application().with_quit_mode(QuitMode::LastWindowClosed);
    let hidden = matches!(target, Target::Account(_)) && requests.is_empty()
        && std::env::args_os().any(|arg| arg == localvault_gpui::login::HIDDEN);
    app.on_open_urls(move |urls| incoming::send(&sender, urls));
    let gate = Rc::new(std::cell::OnceCell::<(WeakEntity<UnlockScreen>, AnyWindowHandle)>::new());
    let reopen = gate.clone();
    app.on_reopen(move |cx| {
        if let Some((screen, window)) = reopen.get() {
            window.update(cx, |_, window, cx| {
                screen.update(cx, |screen, cx| screen.show_window(window, cx)).ok();
            }).ok();
        }
    });
    app.run(move |cx| {
        gpui_kit::init(cx);
        cx.bind_keys(localvault_gpui::app_menu::key_bindings());
        // Same window as apps/desktop/src-tauri/tauri.conf.json: 1140 x 760, at least 900 wide,
        // its own title bar under the traffic lights.
        let bounds = Bounds::centered(None, size(px(1140.), px(760.)), cx);
        let options = WindowOptions {
            focus: !hidden,
            show: !hidden || !cfg!(target_os = "macos"),
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(900.), px(560.))),
            titlebar: Some(TitlebarOptions {
                title: Some("LocalVault".into()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| {
            let screen = cx.new(|cx| UnlockScreen::new(target, window, cx));
            gate.get_or_init(|| (screen.downgrade(), window.window_handle()));
            UnlockScreen::install_menu(&screen, window, cx);
            screen.update(cx, |screen, cx| {
                screen.install_tray(hidden, window, cx);
                screen.receive_external(requests, window, cx);
                // The initial activation can arrive before AppKit has presented the window.
                // Complete a visible launch once, after layout, just like reopening from the Dock.
                #[cfg(target_os = "macos")]
                if !hidden && screen.can_auto_touch(cx) {
                    let owner = cx.weak_entity();
                    window.on_next_frame(move |window, cx| {
                        owner.update(cx, |screen, cx| {
                            if !screen.can_auto_touch(cx) { return }
                            let Some((app, native)) = touch_window(window) else { return };
                            if !app.isActive() && (native.isKeyWindow() || app.keyWindow().is_none()) {
                                screen.show_window(window, cx);
                            } else {
                                screen.schedule_touch(window, cx);
                            }
                        }).ok();
                    });
                }
            });
            cx.new(|cx| Root::new(screen, window, cx))
        })
        .detach_and_log_err(cx);
    });
}

#[cfg(test)]
mod tests {
    #[cfg(not(target_os = "macos"))]
    #[gpui_kit::test]
    fn the_lock_on_other_systems_focuses_the_password(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::*;
        cx.update(gpui_kit::component::init);
        let path = std::env::temp_dir().join("localvault-gpui-click-test").join("vault.db");
        let slot_for_screen = std::rc::Rc::new(std::cell::RefCell::new(None));
        let capture = slot_for_screen.clone();
        let (_root, cx) = cx.add_window_view(move |window, cx| {
            let screen = cx.new(|cx| super::UnlockScreen::new(crate::Target::Demo(path), window, cx));
            *capture.borrow_mut() = Some(screen.clone());
            gpui_kit::component::Root::new(screen, window, cx)
        });
        let screen = slot_for_screen.borrow().clone().unwrap();
        cx.run_until_parked();
        let slot = screen.read_with(cx, |screen, _| screen.touch_slot.get());
        assert!(slot.size.width > px(0.));
        cx.simulate_click(slot.center(), Modifiers::none());
        cx.run_until_parked();
        cx.update(|window, cx| assert!(screen.read(cx).password.focus_handle(cx).is_focused(window)));
    }

    #[cfg(target_os = "macos")]
    #[gpui_kit::test]
    fn suspended_agents_do_not_prevent_owner_touch_id(cx: &mut gpui_kit::TestAppContext) {
        use super::{Engine, Target, UnlockScreen};
        // Engine::start reads the user's settings. Run only in a fresh child home.
        let dir = tempfile::tempdir().unwrap();
        if std::env::var_os("LV_TEST_SUSPENDED_HOME").is_none() {
            let home = dir.path();
            let config = home.join(".localvault");
            std::fs::create_dir(&config).unwrap();
            std::fs::write(config.join("agent-suspended.json"), b"true").unwrap();
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "tests::suspended_agents_do_not_prevent_owner_touch_id"])
                .env("HOME", home)
                .env("LV_TEST_SUSPENDED_HOME", home)
                .status().unwrap();
            assert!(child.success());
            assert!(config.join("agent-suspended.json").exists());
            assert!(config.join("host.key").exists());
            return;
        }
        assert_eq!(std::env::var_os("HOME"), std::env::var_os("LV_TEST_SUSPENDED_HOME"));
        cx.update(gpui_kit::component::init);
        let target = Target::Demo(dir.path().join("vault.db"));
        let (screen, cx) = cx.add_window_view(move |window, cx| UnlockScreen::new(target, window, cx));
        let engine = Engine::start("0.0.0-test").unwrap();
        screen.update_in(cx, |s, window, cx| {
            s.engine = Some(engine.clone());
            s.lock_saying(Some("Agent read limit"), window, cx);
            assert!(s.can_auto_touch(cx));
            assert!(s.pending_touch.is_some());
            s.stop_touch();
        });
        engine.wait_closed();
        assert!(engine.agents_suspended());
    }

    #[cfg(target_os = "macos")]
    #[gpui_kit::test]
    fn delayed_activation_waits_without_a_click_and_stops_on_manual_input(cx: &mut gpui_kit::TestAppContext) {
        use super::{Phase, Prompt, Target, UnlockScreen};
        use gpui_kit::*;
        use std::{cell::Cell, rc::Rc, time::Duration};

        cx.update(gpui_kit::component::init);
        let dir = tempfile::tempdir().unwrap();
        let target = Target::Demo(dir.path().join("vault.db"));
        let (screen, cx) = cx.add_window_view(move |window, cx| UnlockScreen::new(target, window, cx));
        cx.run_until_parked();
        let advance = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            cx.executor().advance_clock(Duration::from_millis(100));
            cx.run_until_parked();
        };
        // No Touch ID marker or real keychain in this fixture.
        let probes = Rc::new(Cell::new(0));
        let schedule = |cx: &mut VisualTestContext| {
            let count = probes.clone();
            screen.update_in(cx, |screen, window, cx| {
                screen.wait_for_touch(window, cx, move |_| {
                    count.set(count.get() + 1);
                    count.get() >= 3
                });
            });
        };
        schedule(cx);
        schedule(cx);
        for _ in 0..5 { advance(cx); }
        assert_eq!(probes.get(), 3);
        screen.read_with(cx, |s, _| {
            assert!(matches!(s.phase, Phase::Locked { error: None }));
            assert!(!s.touch_active);
        });
        // Launch Services can activate a just-replaced app after the initial layout burst.
        probes.set(0);
        let late = probes.clone();
        screen.update_in(cx, |screen, window, cx| {
            screen.wait_for_touch(window, cx, move |_| {
                late.set(late.get() + 1);
                late.get() == 10
            });
        });
        for _ in 0..40 { advance(cx); }
        assert_eq!(probes.get(), 10, "a late key window must not need a click");

        probes.set(0);
        schedule(cx);
        cx.run_until_parked();
        screen.update(cx, |s, _| s.stop_touch());
        advance(cx);
        assert_eq!(probes.get(), 0);

        schedule(cx);
        screen.update_in(cx, |s, window, cx| {
            s.entry.prompt = Prompt::Touch;
            s.password.update(cx, |input, cx| input.set_value("typing", window, cx));
        });
        advance(cx);
        assert_eq!(probes.get(), 0);
        screen.read_with(cx, |s, cx| {
            assert!(!s.can_auto_touch(cx));
            assert_eq!(s.password.read(cx).value().as_ref(), "typing");
        });
    }

    #[cfg(target_os = "macos")]
    #[gpui_kit::test]
    fn touch_id_follows_the_form_after_enter(cx: &mut gpui_kit::TestAppContext) {
        use super::{Phase, Target, UnlockScreen, touch_view_rect};
        cx.update(gpui_kit::component::init);
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("vault.db");
        let (screen, cx) = cx.add_window_view(move |window, cx| {
            let mut screen = UnlockScreen::new(Target::Demo(path), window, cx);
            screen.touch_active = true;
            screen
        });
        cx.run_until_parked();
        let before = screen.read_with(cx, |screen, _| screen.touch_slot.get());
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        let after = screen.read_with(cx, |screen, _| {
            assert!(matches!(screen.phase, Phase::Locked { error: Some(_) }));
            assert!(screen.touch_active);
            screen.touch_slot.get()
        });
        assert!(after.origin.y < before.origin.y);
        let rect = touch_view_rect(after);
        let caption = cx.debug_bounds("touch-caption").unwrap();
        assert!(rect.height >= 64.);
        assert!(rect.y + rect.height + 8. <= f64::from(f32::from(caption.origin.y)));
        assert!(caption.bottom() <= cx.debug_bounds("entry-password").unwrap().origin.y);
    }

    #[cfg(target_os = "macos")]
    #[gpui_kit::test]
    fn a_click_on_the_fingerprint_reaches_touch_id(cx: &mut gpui_kit::TestAppContext) {
        use super::{Phase, UnlockScreen};
        use gpui_kit::*;
        cx.update(gpui_kit::component::init);
        let path = std::env::temp_dir().join("localvault-gpui-click-test").join("vault.db");
        // Wrapped in the same Root as the real window, whose layers sit above the screen.
        let screen_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let slot_for_window = screen_slot.clone();
        let (_root, cx) = cx.add_window_view(move |window, cx| {
            let screen = cx.new(|cx| UnlockScreen::new(crate::Target::Demo(path), window, cx));
            *slot_for_window.borrow_mut() = Some(screen.clone());
            gpui_kit::component::Root::new(screen, window, cx)
        });
        let screen = screen_slot.borrow().clone().unwrap();
        cx.run_until_parked();
        let slot = screen.read_with(cx, |screen, _| screen.touch_slot.get());
        assert!(slot.size.width > px(0.));
        let password = cx.debug_bounds("entry-password").expect("visible password field");
        assert!(password.origin.y >= slot.origin.y + slot.size.height);
        assert!(password.size.height >= px(44.));
        cx.simulate_click(slot.center(), Modifiers::none());
        cx.run_until_parked();
        assert!(cx.debug_bounds("entry-password").is_some());
        let reached = screen.read_with(cx, |screen, _| {
            screen.touch_active || matches!(screen.phase, Phase::Locked { error: Some(_) })
        });
        assert!(reached, "the click on the fingerprint did nothing");
    }
}
