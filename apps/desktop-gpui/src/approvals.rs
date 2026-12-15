//! A request can end or be superseded while a dialog or a native prompt is open.
//! Keep the complete identifier with every action and every background reply.
use super::*;
use localvault_gpui::share_ui::{actions_row, backdrop, button, compact_modal, description, input_box, modal_title, problem};
use localvault_gpui::ui::ButtonTone;
use vault_desktop_engine::Command;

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
        let password = verify.then(|| cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("Mot de passe")));
        let submit = password.as_ref().map(|field| {
            field.update(cx, |state, cx| state.focus(window, cx));
            cx.subscribe_in(field, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.allow_browser(false, window, cx);
                }
            })
        });
        self.approvals.browser = Some(Browser {
            id: id.into(), name, password, error: None, busy: false, _submit: submit,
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
                request.error = Some("Saisissez votre mot de passe.".into());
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
                            screen.update(cx, |screen, cx| screen.say("Navigateur autorisé.", cx));
                        }
                    }
                    Err(message) => {
                        request.busy = false;
                        request.error = Some(message);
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
        let job = cx.background_spawn(async move { engine.run(Command::PendingHost) });
        cx.spawn(async move |this, cx| {
            let reply = job.await;
            this.update(cx, |this, cx| {
                if this.approvals.generation != generation { return }
                this.approvals.polling = false;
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
                    Ok(_) if accept => "Client autorisé.".to_string(),
                    Ok(_) => "Demande refusée.".to_string(),
                    Err(message) => message,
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
            .child(description(format!("Votre navigateur demande à ouvrir le compte « {} ». Confirmez que c'est bien vous.", request.name)))
            .child(button("deny-unlock", "Refuser", ButtonTone::Secondary, true)
                .on_click(cx.listener(|this, _, _, cx| this.refuse_browser(cx)))))
    }

    pub(super) fn permission_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(request) = &self.approvals.browser {
            let field = request.password.as_ref()?;
            let body = compact_modal(440.)
                .child(modal_title("Autoriser le navigateur"))
                .child(description(format!("Votre navigateur demande à ouvrir le compte « {} ». Confirmez que c'est bien vous.", request.name)))
                .when_some(request.error.clone(), |body, error| body.child(problem(error)))
                .when(!request.busy && cfg!(target_os = "macos") && self.touch_ready(), |body| body.child(
                    button("browser-touch", "Autoriser avec Touch ID", ButtonTone::Primary, false)
                        .on_click(cx.listener(|this, _, window, cx| this.allow_browser(true, window, cx)))))
                .when(!request.busy, |body| body.child(input_box("browser-password", field, false)))
                .child(actions_row().justify_end()
                    .child(button("browser-deny", "Refuser", ButtonTone::Ghost, false)
                        .on_click(cx.listener(|this, _, _, cx| this.refuse_browser(cx))))
                    .when(!request.busy, |row| row.child(
                        button("browser-allow", "Autoriser", ButtonTone::Secondary, false)
                            .on_click(cx.listener(|this, _, window, cx| this.allow_browser(false, window, cx))))));
            return Some(backdrop("browser-request").child(body).into_any_element());
        }
        let allow = self.approvals.client.clone()?;
        let deny = allow.clone();
        Some(div().absolute().bottom(px(18.)).left(px(18.)).occlude()
            .child(compact_modal(425.)
                .child(modal_title("Extension navigateur ou client local en attente d'autorisation"))
                .child(description(format!("Clé locale : {}…", allow.chars().take(18).collect::<String>())))
                .when(!self.approvals.deciding, |body| body.child(actions_row().justify_end()
                    .child(button("client-deny", "Refuser", ButtonTone::Ghost, true)
                        .on_click(cx.listener(move |this, _, _, cx| this.decide_client(deny.clone(), false, cx))))
                    .child(button("client-allow", "Autoriser", ButtonTone::Primary, true)
                        .on_click(cx.listener(move |this, _, _, cx| this.decide_client(allow.clone(), true, cx)))))))
            .into_any_element())
    }
}
