//! Pilot of the LocalVault desktop interface in Rust with GPUI: the unlock screen only.
//!
//! It opens a demo vault of its own (created at first use with the password typed), never the
//! accounts of the installed app, so trying it cannot touch real data.

use std::path::{Path, PathBuf};

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use macos_embedded_touch::{TouchOutcome, ViewRect};

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::Root;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use vault_core::{KdfParams, Store};
use zeroize::Zeroizing;

// The lock screen's colours and icons, copied from apps/desktop/ui (app.css, atoms/dom.js).
const BG_WINDOW: u32 = 0xf5f5f7;
const BG_SURFACE: u32 = 0xffffff;
const BG_SURFACE_SUBTLE: u32 = 0xf2f2f7;
const INK: u32 = 0x1d1d1f;
const INK_SECONDARY: u32 = 0x6e6e73;
const ACCENT: u32 = 0x0071e3;
const ACCENT_HOVER: u32 = 0x0077ed;
const DANGER: u32 = 0xd93025;

const LOCK: &str = "M7 11V7a5 5 0 0 1 10 0v4M5 11h14a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-7a2 2 0 0 1 2-2Z";
const TOUCH: &str = "M12 11a2 2 0 0 1 2 2c0 2.5-.6 4.8-1.8 6.8M8.5 13a3.5 3.5 0 0 1 7 0c0 1.8-.3 3.4-.9 4.9M6 12a6 6 0 0 1 12 0c0 2.6-.5 5-1.5 7M12 3a9 9 0 0 1 9 9M3 12a9 9 0 0 1 5-8";
const EYE: &str = "M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7-10-7-10-7Zm10 3a3 3 0 1 0 0-6 3 3 0 0 0 0 6Z";
const EYE_OFF: &str = "M17.9 17.9A10.1 10.1 0 0 1 12 19c-6.4 0-10-7-10-7a18.5 18.5 0 0 1 5.1-5.9M9.9 4.2A9.1 9.1 0 0 1 12 5c6.4 0 10 7 10 7a18.5 18.5 0 0 1-2.2 3.2M1 1l22 22";
const ARROW_RIGHT: &str = "M5 12h14m-6-6 6 6-6 6";

/// The web build's `icon()`: a 24-unit stroked path, drawn here at the same size and colour.
fn icon(path: &str, size: f32, stroke_width: f32, color: u32) -> impl IntoElement {
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" viewBox="0 0 24 24" fill="none" stroke="#{color:06x}" stroke-width="{stroke_width}" stroke-linecap="round" stroke-linejoin="round"><path d="{path}"/></svg>"##
    );
    img(Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes())))
        .size(px(size))
        .flex_none()
}

fn rgba_hex(color: u32, alpha: f32) -> Hsla {
    let mut value: Hsla = rgb(color).into();
    value.a = alpha;
    value
}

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

/// The NSWindow behind a GPUI window, as `macos_embedded_touch` expects it.
#[cfg(target_os = "macos")]
fn ns_window_ptr(window: &Window) -> Option<*mut std::ffi::c_void> {
    use objc2_app_kit::NSView;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let RawWindowHandle::AppKit(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw() else {
        return None;
    };
    // SAFETY: GPUI hands out the live NSView of this window, and this runs on the main thread.
    let view: &NSView = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    let ns_window = view.window()?;
    Some(objc2::rc::Retained::as_ptr(&ns_window) as *mut std::ffi::c_void)
}

/// What the unlock screen shows once the vault is open.
struct OpenedVault {
    vault_names: Vec<String>,
    item_count: usize,
    created: bool,
}

enum Phase {
    Locked { error: Option<SharedString> },
    Opening,
    Open(OpenedVault),
}

struct UnlockScreen {
    password: Entity<InputState>,
    revealed: bool,
    phase: Phase,
    vault_path: PathBuf,
    background: Arc<Image>,
    /// Where the fingerprint sits in the window, measured at each paint: the native Touch ID view
    /// is laid exactly over it.
    touch_slot: Rc<Cell<Bounds<Pixels>>>,
    /// True while the native Touch ID view is mounted and waiting for a finger (it shows red).
    touch_active: bool,
    _subscription: Subscription,
    _activation: Subscription,
}

impl UnlockScreen {
    fn new(vault_path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let password = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("Mot de passe"));
        let subscription = cx.subscribe_in(&password, window, |this, _, event: &InputEvent, window, cx| {
            match event {
                InputEvent::PressEnter { .. } => this.unlock(window, cx),
                _ => cx.notify(),
            }
        });
        password.update(cx, |state, cx| state.focus(window, cx));
        // Like the shipped app: Touch ID listens as soon as the window comes to the front, without
        // a click, and stops when another window takes the focus.
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.auto_touch(window, cx);
            } else {
                this.stop_touch();
                cx.notify();
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            // After the first paint, once the fingerprint has a place on screen.
            cx.background_executor()
                .timer(std::time::Duration::from_millis(150))
                .await;
            this.update_in(cx, |this, window, cx| this.auto_touch(window, cx))
        })
        .detach();
        Self {
            password,
            revealed: false,
            phase: Phase::Locked { error: None },
            vault_path,
            background: Arc::new(Image::from_bytes(
                ImageFormat::Png,
                include_bytes!("../assets/gate-background.png").to_vec(),
            )),
            touch_slot: Rc::new(Cell::new(Bounds::default())),
            touch_active: false,
            _subscription: subscription,
            _activation: activation,
        }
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
        let password = Zeroizing::new(self.password.read(cx).value().to_string());
        if password.is_empty() {
            self.phase = Phase::Locked {
                error: Some("Saisissez votre mot de passe.".into()),
            };
            cx.notify();
            return;
        }
        self.password
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.phase = Phase::Opening;
        cx.notify();
        self.stop_touch();
        let path = self.vault_path.clone();
        let marker = self.touch_marker();
        // Deriving the key takes about a second: it runs off the interface thread. Once it opens,
        // the password is remembered for Touch ID, as the shipped app does on this screen.
        let opening = cx.background_spawn(async move {
            let opened: OpenedVault = open_demo_vault(&path, &password)?;
            #[cfg(target_os = "macos")]
            {
                keychain::store(&password)
                    .map_err(|err| format!("Touch ID n'a pas pu être enregistré : {err}"))?;
                std::fs::write(&marker, b"1")
                    .map_err(|err| format!("Touch ID n'a pas pu être enregistré : {err}"))?;
            }
            #[cfg(not(target_os = "macos"))]
            let _ = marker;
            Ok::<_, String>(opened)
        });
        cx.spawn_in(window, async move |this, cx| {
            let outcome = opening.await;
            this.update_in(cx, |this, window, cx| {
                this.phase = match outcome {
                    Ok(opened) => Phase::Open(opened),
                    Err(message) => {
                        this.password.update(cx, |state, cx| state.focus(window, cx));
                        Phase::Locked {
                            error: Some(message.into()),
                        }
                    }
                };
                cx.notify();
            })
        })
        .detach();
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
        if !self.touch_marker().exists() {
            self.phase = Phase::Locked {
                error: Some(
                    "Aucun mot de passe enregistré pour Touch ID. Déverrouillez une fois avec votre mot de passe."
                        .into(),
                ),
            };
            cx.notify();
            return;
        }
        let Some(ns_window) = ns_window_ptr(window) else {
            self.phase = Phase::Locked {
                error: Some("Fenêtre macOS introuvable pour Touch ID.".into()),
            };
            cx.notify();
            return;
        };
        let slot = self.touch_slot.get();
        let rect = ViewRect {
            x: f64::from(f32::from(slot.origin.x)),
            y: f64::from(f32::from(slot.origin.y)),
            width: f64::from(f32::from(slot.size.width)),
            height: f64::from(f32::from(slot.size.height)),
        };
        let generation = macos_embedded_touch::next_generation();
        if !macos_embedded_touch::mount_on_main_thread(ns_window, generation, rect) {
            self.phase = Phase::Locked {
                error: Some("Touch ID indisponible sur ce Mac.".into()),
            };
            cx.notify();
            return;
        }
        self.touch_active = true;
        self.phase = Phase::Locked { error: None };
        cx.notify();
        let (sender, receiver) = async_channel::bounded::<TouchOutcome>(1);
        cx.spawn_in(window, async move |this, cx| {
            // One layout pass first, so Touch ID starts listening without a second click.
            cx.background_executor()
                .timer(std::time::Duration::from_millis(40))
                .await;
            eprintln!("[touch] timer done");
            this.update_in(cx, |_, window, _| {
                let ns_window = ns_window_ptr(window);
                eprintln!(
                    "[touch] evaluating: window={} generation ok={}",
                    ns_window.is_some(),
                    macos_embedded_touch::current_generation() == generation
                );
                if let Some(ns_window) = ns_window {
                    macos_embedded_touch::evaluate_on_main_thread(
                        ns_window,
                        generation,
                        "déverrouiller LocalVault",
                        move |_, outcome| {
                            eprintln!("[touch] reply {outcome:?}");
                            let _ = sender.try_send(outcome);
                        },
                    );
                }
            })?;
            let outcome = receiver.recv().await.ok();
            eprintln!("[touch] outcome {outcome:?}");
            this.update_in(cx, |this, window, cx| {
                if macos_embedded_touch::current_generation() != generation {
                    return;
                }
                this.stop_touch();
                match outcome {
                    Some(TouchOutcome::Success) => this.open_remembered(window, cx),
                    Some(TouchOutcome::Failed { canceled: true, .. }) | None => {}
                    Some(TouchOutcome::Failed { message, .. }) => {
                        this.phase = Phase::Locked { error: Some(message.into()) };
                    }
                    Some(TouchOutcome::Unavailable) => {
                        this.phase = Phase::Locked {
                            error: Some("Touch ID indisponible sur ce Mac.".into()),
                        };
                    }
                }
                cx.notify();
            })
        })
        .detach();
    }

    /// Starts Touch ID on its own when the window is in front and a password is remembered for it.
    fn auto_touch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(target_os = "macos")]
        if window.is_window_active()
            && matches!(self.phase, Phase::Locked { .. })
            && self.touch_marker().exists()
        {
            self.start_touch(window, cx);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (window, cx);
    }

    fn stop_touch(&mut self) {
        if self.touch_active {
            self.touch_active = false;
            macos_embedded_touch::next_generation();
            macos_embedded_touch::unmount_on_main_thread(None);
        }
    }

    /// Opens the vault with the password remembered in the Keychain, once Touch ID said yes.
    #[cfg(target_os = "macos")]
    fn open_remembered(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.phase = Phase::Opening;
        cx.notify();
        let path = self.vault_path.clone();
        let opening = cx.background_spawn(async move {
            let password = keychain::read()?;
            open_demo_vault(&path, &password)
        });
        cx.spawn_in(window, async move |this, cx| {
            let outcome = opening.await;
            this.update(cx, |this, cx| {
                this.phase = match outcome {
                    Ok(opened) => Phase::Open(opened),
                    Err(message) => Phase::Locked { error: Some(message.into()) },
                };
                cx.notify();
            })
        })
        .detach();
    }

    /// Present once a password is remembered for Touch ID, so nothing has to read the Keychain
    /// just to know it (the shipped app keeps the same kind of marker).
    fn touch_marker(&self) -> PathBuf {
        self.vault_path.with_file_name("touchid.enabled")
    }

    fn lock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.phase = Phase::Locked { error: None };
        self.password.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(150))
                .await;
            this.update_in(cx, |this, window, cx| this.auto_touch(window, cx))
        })
        .detach();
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
    fn head(&self) -> impl IntoElement {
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
                    .child(icon(LOCK, 26., 1.9, 0xf0dfb8)),
            )
            .child(
                div()
                    .text_size(px(24.))
                    .line_height(px(27.6))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(INK))
                    .child("LocalVault"),
            )
            .child(
                div()
                    .max_w(px(310.))
                    .text_size(px(13.5))
                    .text_color(rgb(INK_SECONDARY))
                    .text_center()
                    .child("Votre coffre-fort universel local."),
            )
    }

    /// `.embedded-touch-panel`: the fingerprint and its caption, above the password.
    fn touch_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let slot = self.touch_slot.clone();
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
                        canvas(move |bounds, _, _| slot.set(bounds), |_, _, _, _| {})
                            .absolute()
                            .size_full(),
                    )
                    // Hidden while Apple's own view sits on top of it (`.is-mounted svg`).
                    .when(!self.touch_active, |slot| slot.child(icon(TOUCH, 26., 1.9, INK)))
                    .on_mouse_down(MouseButton::Left, |_, _, _| eprintln!("[touch] mouse down on the fingerprint"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        #[cfg(target_os = "macos")]
                        this.start_touch(window, cx);
                        #[cfg(not(target_os = "macos"))]
                        this.password.update(cx, |state, cx| state.focus(window, cx));
                    })),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(INK))
                    .text_center()
                    .child("Déverrouiller avec Touch ID ou le mot de passe"),
            )
    }

    /// `.gate-unlock-row`: the 44 px password box with the eye and the arrow inside it.
    fn unlock_row(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.password.focus_handle(cx).is_focused(window);
        let has_value = !self.password.read(cx).value().is_empty();
        let busy = matches!(self.phase, Phase::Opening);
        let mut field = div()
            .relative()
            .w_full()
            .h(px(44.))
            .rounded(px(11.))
            .border_1()
            .border_color(if focused {
                rgb(ACCENT).into()
            } else {
                rgba_hex(0x000000, 0.16)
            })
            .bg(rgb(BG_SURFACE))
            .flex()
            .items_center()
            .pl(px(11.))
            .pr(px(76.))
            .text_size(px(13.5))
            .text_color(rgb(INK))
            .child(Input::new(&self.password).appearance(false).w_full());
        if focused {
            field = field.shadow(vec![BoxShadow {
                color: rgba_hex(ACCENT, 0.2),
                offset: point(px(0.), px(0.)),
                blur_radius: px(0.),
                spread_radius: px(3.),
                inset: false,
            }]);
        }
        let eye = div()
            .id("eye")
            .absolute()
            .right(px(40.))
            .size(px(30.))
            .rounded(px(8.))
            .flex()
            .items_center()
            .justify_center()
            .hover(|style| style.bg(rgba_hex(0x000000, 0.048)))
            .child(icon(if self.revealed { EYE_OFF } else { EYE }, 16., 1.9, INK_SECONDARY))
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
            .bg(rgb(if has_value { ACCENT } else { BG_SURFACE_SUBTLE }))
            .hover(move |style| {
                if has_value {
                    style.bg(rgb(ACCENT_HOVER))
                } else {
                    style.bg(rgba_hex(0x000000, 0.075))
                }
            })
            .child(icon(
                ARROW_RIGHT,
                16.,
                1.9,
                if has_value { 0xffffff } else { INK_SECONDARY },
            ))
            .on_click(cx.listener(|this, _, window, cx| this.unlock(window, cx)));
        div().w_full().flex().items_center().gap(px(8.)).child(field.child(eye).child(arrow))
    }
}

fn open_demo_vault(path: &Path, password: &str) -> Result<OpenedVault, String> {
    let created = !path.exists();
    let mut store = if created {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|err| format!("Dossier de démonstration impossible à créer : {err}"))?;
        }
        Store::create(path, password, &KdfParams::default())
            .map_err(|err| format!("Coffre de démonstration impossible à créer : {err}"))?
    } else {
        Store::open(path, password).map_err(|_| "Mot de passe incorrect.".to_string())?
    };
    store
        .ensure_personal_vault()
        .map_err(|err| format!("Coffre Personnel indisponible : {err}"))?;
    let vaults = store
        .member_vaults()
        .map_err(|err| format!("Coffres illisibles : {err}"))?;
    let mut item_count = 0;
    for vault in &vaults {
        item_count += store
            .list_items(vault.id)
            .map_err(|err| format!("Éléments illisibles : {err}"))?
            .len();
    }
    Ok(OpenedVault {
        vault_names: vaults.into_iter().map(|vault| vault.name).collect(),
        item_count,
        created,
    })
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
            .child(self.head());
        match &self.phase {
            Phase::Locked { error } => {
                card = card.child(self.touch_panel(cx)).child(self.unlock_row(window, cx));
                if let Some(error) = error {
                    card = card.child(
                        div()
                            .w_full()
                            .py(px(10.))
                            .px(px(12.))
                            .rounded(px(10.))
                            .bg(rgba_hex(DANGER, 0.1))
                            .text_color(rgb(DANGER))
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(error.clone()),
                    );
                }
            }
            Phase::Opening => {
                card = card.child(self.touch_panel(cx)).child(self.unlock_row(window, cx));
            }
            Phase::Open(opened) => {
                card = card.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(8.))
                        .text_size(px(13.5))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(INK))
                                .child(if opened.created {
                                    "Coffre de démonstration créé et ouvert"
                                } else {
                                    "Coffre de démonstration ouvert"
                                }),
                        )
                        .child(div().text_color(rgb(INK_SECONDARY)).child(format!(
                            "{} : {} élément(s)",
                            opened.vault_names.join(", "),
                            opened.item_count
                        )))
                        .child(
                            div()
                                .id("lock")
                                .mt(px(6.))
                                .px(px(14.))
                                .h(px(32.))
                                .rounded(px(8.))
                                .flex()
                                .items_center()
                                .bg(rgb(BG_SURFACE_SUBTLE))
                                .text_color(rgb(INK))
                                .hover(|style| style.bg(rgba_hex(0x000000, 0.075)))
                                .child("Verrouiller")
                                .on_click(cx.listener(|this, _, window, cx| this.lock(window, cx))),
                        ),
                );
            }
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .font_family(".SystemUIFont")
            .text_size(px(14.))
            .line_height(relative(1.45))
            .relative()
            .on_mouse_down(MouseButton::Left, |event, window, _| {
                eprintln!(
                    "[touch] mouse down at {:?}, window active={}",
                    event.position,
                    window.is_window_active()
                )
            })
            .bg(rgb(BG_WINDOW))
            .text_color(rgb(INK))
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
                            .child(img(self.background.clone()).w(px(1800.)).h(px(760.)).flex_none()),
                    )
                    .child(card),
            )
            .child(self.titlebar())
    }
}

fn demo_vault_path() -> PathBuf {
    std::env::temp_dir()
        .join("localvault-gpui-pilot")
        .join("vault.db")
}

fn main() {
    eprintln!("[pilot] started");
    gpui_kit::application().run(|cx| {
        gpui_kit::init(cx);
        // Same window as apps/desktop/src-tauri/tauri.conf.json: 1140 x 760, at least 900 wide,
        // its own title bar under the traffic lights.
        let bounds = Bounds::centered(None, size(px(1140.), px(760.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(900.), px(560.))),
            titlebar: Some(TitlebarOptions {
                title: Some("LocalVault".into()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            let screen = cx.new(|cx| UnlockScreen::new(demo_vault_path(), window, cx));
            cx.new(|cx| Root::new(screen, window, cx))
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::open_demo_vault;

    #[test]
    fn the_demo_vault_is_created_once_then_opens_only_with_its_password() {
        let dir = std::env::temp_dir().join(format!("localvault-gpui-test-{}", std::process::id()));
        let path = dir.join("vault.db");
        let first = open_demo_vault(&path, "correct horse").unwrap();
        assert!(first.created);
        assert_eq!(first.item_count, 0);
        assert_eq!(first.vault_names.len(), 1);
        let again = open_demo_vault(&path, "correct horse").unwrap();
        assert!(!again.created);
        assert_eq!(
            open_demo_vault(&path, "wrong").err().as_deref(),
            Some("Mot de passe incorrect.")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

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
            let screen = cx.new(|cx| UnlockScreen::new(path, window, cx));
            *slot_for_window.borrow_mut() = Some(screen.clone());
            gpui_kit::component::Root::new(screen, window, cx)
        });
        let screen = screen_slot.borrow().clone().unwrap();
        cx.run_until_parked();
        let slot = screen.read_with(cx, |screen, _| screen.touch_slot.get());
        eprintln!("slot measured: {slot:?}");
        assert!(slot.size.width > px(0.));
        cx.simulate_click(slot.center(), Modifiers::none());
        cx.run_until_parked();
        let reached = screen.read_with(cx, |screen, _| {
            screen.touch_active || matches!(screen.phase, Phase::Locked { error: Some(_) })
        });
        assert!(reached, "the click on the fingerprint did nothing");
    }
}
