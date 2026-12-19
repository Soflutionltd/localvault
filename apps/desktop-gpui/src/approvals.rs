//! A request can end or be superseded while a dialog or a native prompt is open.
//! Keep the complete identifier with every action and every background reply.
use super::*;
use localvault_gpui::language::tr;
const FINGERPRINT: &str = "M2 12a10 10 0 0 1 20 0M2 15v1M5 14v-2a7 7 0 1 1 14 0q0 6 2 7M5 17l-1 2M8 12a4 4 0 0 1 8 0q0 6 2 9M8 15q0 3-2 6M11 11q2-1 2 2 0 5 2 9M11 15q0 4-2 7";

fn connection_icons(browser: bool) -> Div {
    static BROWSER: std::sync::LazyLock<Arc<Image>> = std::sync::LazyLock::new(|| {
        Arc::new(Image::from_bytes(ImageFormat::Svg, include_bytes!("../assets/request-browser.svg").to_vec()))
    });
    static APP: std::sync::LazyLock<Arc<Image>> = std::sync::LazyLock::new(|| {
        Arc::new(Image::from_bytes(ImageFormat::Png, include_bytes!("../../desktop/src-tauri/icons/icon.png").to_vec()))
    });
    div().flex().justify_center().items_center().gap(px(10.))
        .child(if browser {
            img(BROWSER.clone()).size(px(58.)).into_any_element()
        } else {
            div().size(px(58.)).rounded(px(14.)).bg(rgb(subtle_color()))
                .flex().justify_center().items_center().child(icon(paths::CODE, 36., accent_color())).into_any_element()
        })
        .child(icon(paths::ARROW_RIGHT, 32., secondary_color()))
        .child(img(APP.clone()).size(px(68.)))
}

use localvault_gpui::share_ui::{backdrop, button, compact_modal, description, input_box, problem};
use localvault_gpui::ui::{ButtonTone, FONT_MONO};
use vault_desktop_engine::Command;

fn request_card(browser: bool, message: &'static str) -> Div {
    compact_modal(440.).rounded(px(22.)).px(px(26.)).pt(px(26.)).pb(px(15.)).gap(px(14.))
            .child(connection_icons(browser))
            .child(div().text_center().flex().flex_col().gap(px(4.))
                .child(div().text_size(px(20.)).font_weight(FontWeight::BOLD).child(tr("LocalVault access request")))
                .child(div().text_color(rgb(secondary_color())).child(message)))
}

#[derive(Default)]
pub(super) struct Approvals {
    browser: Option<Browser>,
    client: Option<String>,
    deciding: bool,
    polling: bool,
    generation: u64,
}

impl Approvals {
    pub(super) fn browser_opened(&mut self) {
        self.browser = None;
    }
}

struct Browser {
    id: String,
    name: String,
    email: String,
    avatar: accounts::AccountPicture,
    use_password: bool,
    focus: FocusHandle,
    password: Option<Entity<InputState>>,
    error: Option<String>,
    busy: bool,
    _submit: Option<Subscription>,
}

impl UnlockScreen {
    pub(super) fn browser_busy(&self) -> bool {
        self.approvals.browser.is_some()
    }

    fn deny_request(&self, id: String, cx: &mut Context<Self>) {
        if let Some(engine) = self.engine.clone() {
            cx.background_spawn(async move {
                // A dismissed request may already have expired.
                let _ = engine.run(Command::BrowserUnlockDeny { request_id: id });
            }).detach();
        }
    }

    pub(super) fn stop_approvals(&mut self, cx: &mut Context<Self>) {
        if let Some(request) = self.approvals.browser.take() {
            self.deny_request(request.id, cx);
        }
        self.approvals.generation = self.approvals.generation.wrapping_add(1);
        self.approvals.client = None;
        self.approvals.deciding = false;
        self.approvals.polling = false;
    }

    pub(super) fn end_request(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.approvals.browser.as_ref().is_some_and(|request| request.id == id) {
            self.approvals.browser = None;
            cx.notify();
        }
    }

    pub(super) fn browser_request(&mut self, payload: &serde_json::Value, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(id), Some(account), Some(verify)) = (payload["request_id"].as_str(), payload["account_id"].as_str(), payload["needs_verify"].as_bool()) else { return };
        if id.is_empty() || account.is_empty() {
            return;
        }
        if self.form_active() || self.browser_busy() || self.recovery.is_some() || self.awaiting_code.is_some() {
            self.deny_request(id.to_owned(), cx);
            return;
        }
        if !verify && matches!(self.phase, Phase::Locked { .. }) {
            self.turn_to(account, window, cx);
        }
        let Target::Account(target) = &self.target else { return };
        // Never redirect a confirmation to another account, or replace a prompt under a click.
        if target.id != account
            || !matches!((&self.phase, verify), (Phase::Open(_), true) | (Phase::Locked { .. }, false))
        {
            self.deny_request(id.to_owned(), cx);
            return;
        }
        let name = target.name.clone();
        let settings = localvault_gpui::settings::Settings::load();
        let email = if account == "primary" {
            settings.profile_email
        } else {
            settings.accounts.into_iter().find(|row| row.id == account).map(|row| row.email).unwrap_or_default()
        };
        let avatar = accounts::AccountPicture::load(account);
        let use_password = !self.touch_ready();
        let focus = cx.focus_handle();
        let password = verify.then(|| cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(tr("LocalVault password"))));
        let submit = password.as_ref().map(|field| {
            if use_password {
                field.update(cx, |state, cx| state.focus(window, cx));
            } else {
                focus.focus(window, cx);
            }
            let submit_id = id.to_owned();
            cx.subscribe_in(field, window, move |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. })
                    && this.approvals.browser.as_ref().is_some_and(|r| r.id == submit_id && (r.use_password || !this.touch_ready()))
                {
                    this.allow_browser(false, window, cx);
                }
            })
        });
        self.approvals.browser = Some(Browser {
            id: id.into(), name, email, avatar, use_password, focus, password, error: None, busy: false, _submit: submit,
        });
        let token = id.to_owned();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(120)).await;
            this.update(cx, |this, cx| this.end_request(&token, cx)).ok();
        }).detach();
        cx.notify();
    }

    fn refuse_browser(&mut self, cx: &mut Context<Self>) {
        if let Some(request) = self.approvals.browser.take() {
            self.deny_request(request.id, cx);
            cx.notify();
        }
    }

    fn allow_browser(&mut self, biometric: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.phase, Phase::Open(_)) || (biometric && !self.touch_ready()) {
            return;
        }
        let Some(engine) = self.engine.clone() else { return };
        let Some(request) = &mut self.approvals.browser else { return };
        if request.busy {
            return;
        }
        let Some(field) = &request.password else { return };
        let password = if biometric {
            None
        } else {
            let text = field.read(cx).value().to_string();
            if text.is_empty() {
                request.error = Some(tr("Enter your LocalVault password.").into());
                return cx.notify();
            }
            Some(text)
        };
        field.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        request.busy = true;
        request.error = None;
        let token = request.id.clone();
        let request_id = token.clone();
        let job = cx.background_spawn(async move { engine.run(Command::BrowserUnlockApprove { request_id, password }) });
        cx.spawn(async move |this, cx| {
            let outcome = job.await;
            this.update(cx, |this, cx| {
                let Some(request) = this.approvals.browser.as_mut().filter(|r| r.id == token) else { return };
                match outcome {
                    Ok(_) => {
                        this.approvals.browser = None;
                        if let Phase::Open(screen) = &this.phase {
                            screen.update(cx, |screen, cx| screen.say(tr("Browser authorized."), cx));
                        }
                    }
                    Err(message) => {
                        request.busy = false;
                        request.error = Some(match message.as_str() {
                            "Mot de passe incorrect." => tr("Incorrect password."),
                            "Trop de tentatives. Réessayez dans quelques minutes." => tr("Too many attempts. Try again in a few minutes."),
                            "Cette demande du navigateur a expiré." => tr("This request has expired."),
                            _ => tr("Verification failed. Try again."),
                        }.to_owned());
                    }
                }
                cx.notify();
            }).ok();
        }).detach();
        cx.notify();
    }

    pub(super) fn poll_client(&mut self, cx: &mut Context<Self>) {
        if self.approvals.polling || self.approvals.deciding {
            return;
        }
        let Some(engine) = self.engine.clone() else { return };
        self.approvals.polling = true;
        let generation = self.approvals.generation;
        let job = cx.background_spawn(async move { engine.run(Command::PollApprovals) });
        cx.spawn(async move |this, cx| {
            let reply = job.await;
            this.update(cx, |this, cx| {
                if this.approvals.generation != generation { return }
                this.approvals.polling = false;
                if reply.as_ref().is_ok_and(|v| v["agent_alert"] == true)
                    && let Phase::Open(screen) = &this.phase
                {
                    screen.update(cx, |screen, cx| screen.say(tr("Agent read threshold reached. See Settings → Security."), cx));
                }
                let key = reply.ok().and_then(|v| v["public_key"].as_str().map(str::to_owned));
                if this.approvals.client != key {
                    this.approvals.client = key;
                    cx.notify();
                }
            }).ok();
        }).detach();
    }

    fn decide_client(&mut self, key: String, accept: bool, cx: &mut Context<Self>) {
        if self.approvals.client.as_ref() != Some(&key) || self.approvals.deciding {
            return;
        }
        let Some(engine) = self.engine.clone() else { return };
        self.approvals.deciding = true;
        self.approvals.polling = false;
        self.approvals.generation = self.approvals.generation.wrapping_add(1);
        let token = self.approvals.generation;
        let job = cx.background_spawn(async move { engine.run(Command::ApproveHost { accept, expected_key: Some(key) }) });
        cx.spawn(async move |this, cx| {
            let reply = job.await;
            this.update(cx, |this, cx| {
                if this.approvals.generation != token { return }
                this.approvals.deciding = false;
                this.approvals.client = None;
                let message = match reply {
                    Ok(_) if accept => tr("Client authorized.").to_owned(),
                    Ok(_) => tr("Request denied.").to_owned(),
                    Err(message) if message == "Cette demande d’autorisation a expiré." => tr("This request has expired.").to_owned(),
                    Err(_) => tr("Could not save your decision.").to_owned(),
                };
                if let Phase::Open(screen) = &this.phase {
                    screen.update(cx, |screen, cx| screen.say(message, cx));
                }
                cx.notify();
            }).ok();
        }).detach();
        cx.notify();
    }

    pub(super) fn gate_request(&self, cx: &mut Context<Self>) -> Option<Div> {
        let request = self.approvals.browser.as_ref()?;
        Some(div().flex().flex_col().gap(px(8.))
            .child(description(format!("{} · {}", tr("Your browser is requesting access to this account."), request.name)))
            .child(button("deny-unlock", tr("Deny"), ButtonTone::Secondary, true)
                .on_click(cx.listener(|this, _, _, cx| this.refuse_browser(cx)))))
    }

    fn switch_proof(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(request) = self.approvals.browser.as_mut().filter(|r| r.id == id && !r.busy) else { return };
        let Some(field) = &request.password else { return };
        request.use_password = !request.use_password;
        request.error = None;
        field.update(cx, |state, cx| {
            state.set_value(String::new(), window, cx);
            if request.use_password { state.focus(window, cx); }
        });
        if !request.use_password { request.focus.focus(window, cx); }
        cx.notify();
    }

    fn browser_dialog(&self, request: &Browser, field: &Entity<InputState>, touch: bool, cx: &mut Context<Self>) -> AnyElement {
        let using_password = !touch || request.use_password;
        let account = div().flex().items_center().gap(px(13.)).p(px(14.)).rounded(px(13.))
            .bg(rgb(subtle_color()))
            .child(request.avatar.draw(38.))
            .child(div().min_w_0().flex_1().flex().flex_col().gap(px(2.))
                .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(request.name.clone()))
                .when(!request.email.is_empty() && request.email != request.name, |profile| profile.child(
                    div().text_size(px(13.)).text_color(rgb(secondary_color())).child(request.email.clone())
                )));
        let mode_id = request.id.clone();
        let approve_id = request.id.clone();
        let deny_id = request.id.clone();
        let mut body = request_card(true, tr("Your browser is requesting access to this account."))
            .child(account)
            .when_some(request.error.clone(), |body, error| body.child(problem(error)))
            .when(using_password && !request.busy, |body| body.child(input_box("browser-password", field, false)));
        let mut actions = div().flex().gap(px(10.)).items_center()
            .child(button("browser-deny", tr("Deny"), ButtonTone::Secondary, false).w(px(108.)).h(px(38.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.approvals.browser.as_ref().is_some_and(|r| r.id == deny_id) { this.refuse_browser(cx); }
                })));
        if request.busy {
            actions = actions.child(div().flex_1().text_center().child(tr("Verifying…")));
        } else {
            let primary = div().id(if using_password { "browser-allow" } else { "browser-touch" })
                .flex_1().min_h(px(38.)).rounded(px(10.)).flex().items_center().justify_center()
                .text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).gap(px(7.)).text_center()
                .bg(rgb(accent_color())).text_color(rgb(0xffffff))
                .hover(|style| style.bg(rgb(accent_hover_color())))
                .when(!using_password, |b| b.child(icon(FINGERPRINT, 21., 0xffffff)))
                .child(if using_password { tr("Allow") } else { tr("Allow with Touch ID") })
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.approvals.browser.as_ref().is_some_and(|r| r.id == approve_id) {
                        this.allow_browser(!using_password, window, cx);
                    }
                }));
            actions = actions.child(primary);
        }
        body = body.child(actions);
        if touch && !request.busy {
            body = body.child(div().id("browser-switch-proof").text_center().text_color(rgb(accent_color()))
                .text_size(px(13.)).py(px(2.)).hover(|style| style.underline())
                .child(if using_password { tr("Use Touch ID") } else { tr("Use LocalVault password") })
                .on_click(cx.listener(move |this, _, window, cx| this.switch_proof(&mode_id, window, cx))));
        }
        backdrop("browser-request").track_focus(&request.focus)
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.refuse_browser(cx);
                }
            }))
            .child(body.id("browser-modal").overflow_y_scroll()).into_any_element()
    }

    pub(super) fn permission_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(request) = &self.approvals.browser {
            let field = request.password.as_ref()?;
            return Some(self.browser_dialog(request, field, self.touch_ready(), cx));
        }
        let allow = self.approvals.client.clone()?;
        let deny = allow.clone();
        // A pending host supplies a public key only. Do not imply a verified brand or account.
        let public_key = allow.chars().collect::<Vec<_>>().chunks(24).map(|line| line.iter().collect::<String>()).collect::<Vec<_>>().join("\n");
        let body = request_card(false, tr("Only allow this extension or local app if you started the connection."))
            .child(div().flex().flex_col().gap(px(4.)).p(px(14.)).rounded(px(13.)).bg(rgb(subtle_color()))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(tr("Client public key")))
                .child(div().font_family(FONT_MONO).text_size(px(13.)).child(public_key)))
            .when(self.approvals.deciding, |body| body.child(description(tr("Verifying…"))))
            .when(!self.approvals.deciding, |body| body.child(div().flex().items_center().gap(px(10.))
                .child(button("client-deny", tr("Deny"), ButtonTone::Secondary, false).w(px(108.)).h(px(38.))
                    .on_click(cx.listener(move |this, _, _, cx| this.decide_client(deny.clone(), false, cx))))
                .child(button("client-allow", tr("Allow"), ButtonTone::Primary, false).flex_1().h(px(38.))
                    .on_click(cx.listener(move |this, _, _, cx| this.decide_client(allow.clone(), true, cx))))));
        Some(backdrop("client-request").child(body.id("client-modal").overflow_y_scroll()).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{Browser, InputState, Rc, Root, Target, UnlockScreen, accounts};
    use gpui_kit::AppContext as _;

    #[gpui_kit::test]
    fn approval_switch_clears_the_password_and_ignores_stale_requests(cx: &mut gpui_kit::TestAppContext) {
        cx.update(gpui_kit::component::init);
        let path = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string()).join("vault.db");
        let slot = Rc::new(std::cell::RefCell::new(None));
        let copy = slot.clone();
        let (_root, cx) = cx.add_window_view(move |window, cx| {
            let screen = cx.new(|cx| UnlockScreen::new(Target::Demo(path), window, cx));
            *copy.borrow_mut() = Some(screen.clone());
            Root::new(screen, window, cx)
        });
        let screen = slot.borrow().clone().unwrap();
        screen.update_in(cx, |this, window, cx| {
            let field = cx.new(|cx| InputState::new(window, cx).masked(true));
            this.approvals.browser = Some(Browser {
                id: "current".into(), name: "Example".into(), email: String::new(),
                avatar: accounts::AccountPicture::load("fixture"), use_password: false,
                focus: cx.focus_handle(), password: Some(field.clone()), busy: false, error: None, _submit: None,
            });
            this.end_request("old", cx);
            this.switch_proof("old", window, cx);
            assert!(!this.approvals.browser.as_ref().unwrap().use_password);
            this.switch_proof("current", window, cx);
            assert!(this.approvals.browser.as_ref().unwrap().use_password);
            field.update(cx, |input, cx| input.set_value("sample", window, cx));
            this.switch_proof("current", window, cx);
            assert!(field.read(cx).value().is_empty());
            this.end_request("current", cx);
            assert!(!this.browser_busy());
        });
    }
}
