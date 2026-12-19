//! Entry to a local account. Only a verified invitation may supply an address.
use super::*;
use localvault_gpui::accounts_page::{create_problem, is_valid_email};
use localvault_gpui::settings::{AccountType, Settings};
use localvault_gpui::share_ui::{button, description, qr_box, svg_picture};
use localvault_gpui::ui::ButtonTone;
use vault_desktop_engine::Command;

#[derive(Default, PartialEq, Eq)]
pub(super) enum Form {
    #[default]
    Login,
    Signup,
    Verify,
    Pair,
}

/// Presentation only. Authorization is checked again for every biometric attempt.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Prompt {
    Password,
    Touch,
    Fallback,
    Setup,
    Required,
}

impl Prompt {
    fn for_account(known_login: bool, enabled: bool, allowed: bool, available: bool) -> Self {
        match (known_login, enabled, allowed, available) {
            (true, true, true, true) => Self::Touch,
            (true, false, true, true) => Self::Setup,
            (true, true, false, _) => Self::Required,
            _ => Self::Password,
        }
    }
}

use localvault_gpui::language::tr;

enum LinkStep {
    Waiting,
    Display(Arc<Image>, String),
    Expired,
    Manual,
    Received(Zeroizing<String>),
}

struct Enrollment {
    account_type: AccountType,
    existing: Option<Account>,
    email: String,
    password: Zeroizing<String>,
    secret: Zeroizing<String>,
    qr: Arc<Image>,
    started: Instant,
}

pub(super) struct Entry {
    pub form: Form,
    account_type: Option<AccountType>,
    pub prompt: Prompt,
    // Neither choice survives a lock or follows the user to another account.
    manual_for: Option<String>,
    setup_for: Option<String>,
    pub email: Entity<InputState>,
    confirm: Entity<InputState>,
    pairing: Entity<InputState>,
    link: LinkStep,
    link_cancel: Option<tokio::sync::oneshot::Sender<()>>,
    enrollment: Option<Enrollment>,
    invited: Option<String>,
    owner_invitation: bool,
    alternate: bool,
    // A choice from an unlocked window identifies the target, never authenticates it.
    pub(super) switching: Option<(String, String)>,
    pub welcome: Option<bool>,
    _watch: Vec<Subscription>,
}

fn address(account: &Account, settings: &Settings) -> String {
    settings.account_identity(&account.id).1.trim().to_owned()
}

fn matching<'a>(accounts: &'a [Account], settings: &Settings, email: &str) -> Vec<&'a Account> {
    accounts.iter().filter(|a| address(a, settings).eq_ignore_ascii_case(email.trim())).collect()
}

impl Entry {
    pub(super) fn link_hint(&self) -> &'static str {
        match self.link {
            LinkStep::Received(_) => tr("Approved. Choose a local password for this computer."),
            LinkStep::Manual => tr("Enter the pairing code and choose a local password."),
            _ => tr("On the same Wi-Fi, scan with LocalVault on your iPhone and compare the codes."),
        }
    }

    pub fn new(window: &mut Window, cx: &mut Context<UnlockScreen>) -> Self {
        let email = cx.new(|cx| InputState::new(window, cx).placeholder("Adresse e-mail"));
        let confirm = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("Confirmer le mot de passe"));
        let pairing = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("Code d’appairage"));
        let watch = [&email, &confirm, &pairing].into_iter().enumerate().map(|(index, input)| {
            cx.subscribe_in(input, window, move |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    if index == 0 {
                        this.password.update(cx, |state, cx| state.focus(window, cx));
                    } else {
                        this.unlock(window, cx);
                    }
                }
                cx.notify();
            })
        }).collect();
        Self { account_type: None, form: Form::Login, prompt: Prompt::Password, manual_for: None, setup_for: None, email, confirm, pairing, link: LinkStep::Manual, link_cancel: None, enrollment: None, invited: None, owner_invitation: false,
            alternate: false, switching: None, welcome: None, _watch: watch }
    }

    pub(super) fn cancel_setup(&mut self) {
        self.setup_for = None;
    }

    pub fn clear(&mut self, window: &mut Window, cx: &mut App) {
        for input in [&self.email, &self.confirm, &self.pairing] {
            input.update(cx, |state, cx| state.set_value("", window, cx));
        }
        self.account_type = None;
        self.link_cancel = None;
        self.link = LinkStep::Manual;
        self.form = Form::Login;
        self.prompt = Prompt::Password;
        self.manual_for = None;
        self.setup_for = None;
        self.enrollment = None;
        self.alternate = false;
        self.switching = None;
        self.invited = None;
        self.owner_invitation = false;
        self.welcome = None;
    }
}

impl UnlockScreen {
    fn switch_origin(&self) -> Option<&str> {
        let (origin, destination) = self.entry.switching.as_ref()?;
        match &self.target {
            Target::Account(account) if &account.id == destination && !self.form_active() => Some(origin),
            _ => None,
        }
    }

    // Only an explicit switch from a still-open session may reveal the destination.
    pub(super) fn switch_name(&self) -> Option<&str> {
        let origin = self.switch_origin()?;
        let Target::Account(account) = &self.target else { return None };
        let name = account.name.trim();
        (self.holds.contains_key(origin) && !name.is_empty()).then_some(name)
    }

    pub(super) fn email_needed(&self) -> bool {
        match &self.target {
            Target::Demo(_) => false,
            Target::Empty => true,
            Target::Account(a) => self.entry.alternate || self.entry.invited.is_some()
                || (!self.password_given
                    && !localvault_gpui::device::login_seen(&a.db_path) && !address(a, &Settings::load()).is_empty()),
        }
    }

    pub(super) fn form_active(&self) -> bool {
        self.entry.form != Form::Login || self.entry.invited.is_some() || self.entry.alternate
    }

    pub(super) fn prefer_password(&mut self) {
        if let Target::Account(account) = &self.target
            && matches!(self.entry.prompt, Prompt::Touch | Prompt::Fallback)
        {
            self.entry.manual_for = Some(account.id.clone());
            self.entry.prompt = if macos_embedded_touch::is_available() { Prompt::Fallback } else { Prompt::Password };
        }
    }

    pub(super) fn requested_touch(&self, id: &str, proof: Proof) -> bool {
        self.entry.prompt == Prompt::Setup && self.entry.setup_for.as_deref() == Some(id)
            && proof == Proof::Password && !self.form_active()
    }

    fn login_prompt(&self) -> Prompt {
        let Target::Account(account) = &self.target else { return Prompt::Password };
        // Selecting an account does not prove that its first login was completed.
        let known_login = cfg!(target_os = "macos") && !self.form_active()
            && localvault_gpui::device::login_seen(&account.db_path);
        if !known_login { return Prompt::Password }
        let enabled = vault_desktop_engine::touch::is_enabled_for(&account.id);
        let policy = accounts::touch_policy(account, self.password_given);
        let allowed = if enabled {
            policy.allowed && policy.allow_biometrics
        } else {
            let settings = Settings::load();
            settings.unlock_with_touch_id && settings.unlock_with_device != "never"
        };
        let prompt = Prompt::for_account(known_login, enabled, allowed, macos_embedded_touch::is_available());
        if prompt == Prompt::Touch && self.entry.manual_for.as_deref() == Some(&account.id) {
            return Prompt::Fallback;
        }
        prompt
    }

    // Only a new foreground visit may retry after a cancelled evaluation.
    // Leave an in-progress password, setup, recovery or second factor alone.
    pub(super) fn touch_on_return(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(target_os = "macos")]
        if !self.touch_active && matches!(self.phase, Phase::Locked { .. })
            && !self.form_active() && self.awaiting_code.is_none() && self.recovery.is_none()
            && self.password.read(cx).value().is_empty()
            && let Target::Account(account) = &self.target
            && self.entry.manual_for.as_deref() == Some(&account.id)
        {
            self.entry.manual_for = None;
            self.entry.prompt = self.login_prompt();
            cx.notify();
        }
        self.schedule_touch(window, cx);
    }

    pub(super) fn focus_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.entry.cancel_setup();
        self.entry.prompt = self.login_prompt();
        if self.entry.prompt == Prompt::Touch
            || (matches!(self.target, Target::Demo(_)) && self.entry.form == Form::Login)
        {
            self.schedule_touch(window, cx);
        }
        let field = if self.entry.form == Form::Verify { &self.code }
            else if self.entry.invited.is_none() && (self.email_needed() || self.entry.form != Form::Login) { &self.entry.email }
            else { &self.password };
        field.update(cx, |state, cx| state.focus(window, cx));
    }

    pub(super) fn change_form(&mut self, form: Form, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.phase, Phase::Locked { .. }) || self.browser_busy() { return }
        self.stop_touch();
        self.unlock_generation = self.unlock_generation.wrapping_add(1);
        self.reset_inputs(window, cx);
        self.entry.confirm.update(cx, |state, cx| state.set_value("", window, cx));
        self.entry.pairing.update(cx, |state, cx| state.set_value("", window, cx));
        self.entry.enrollment = None;
        if form != Form::Signup { self.entry.account_type = None; }
        self.entry.form = form;
        self.entry.link_cancel = None;
        self.entry.link = LinkStep::Manual;
        self.phase = Phase::Locked { error: None };
        if self.entry.form == Form::Pair {
            window.blur(cx);
            self.request_phone_link(window, cx);
        } else {
            self.focus_entry(window, cx);
        }
        cx.notify();
    }

    fn request_phone_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.entry.link = LinkStep::Expired;
        if let Err(message) = self.start_engine(window, cx) { return self.menu_error(message, cx) }
        let Some(engine) = self.engine.clone() else { return };
        let generation = self.unlock_generation;
        let (cancel, cancelled) = tokio::sync::oneshot::channel();
        self.entry.link_cancel = Some(cancel);
        self.entry.link = LinkStep::Waiting;
        let task = cx.background_spawn(async move {
            let runtime = localvault_gpui::vault::runtime()?;
            let listener = runtime.block_on(vault_sync::LinkListener::bind(localvault_gpui::device::device_name()))
                .map_err(|e| e.to_string())?;
            let (payload, code) = listener.display().map_err(|e| e.to_string())?;
            let answer = engine.run(Command::QrSvg { payload })?;
            let svg = answer["svg"].as_str().ok_or("QR")?.to_owned();
            Ok::<_, String>((runtime, listener, svg, code))
        });
        cx.spawn_in(window, async move |this, cx| {
            let prepared = task.await;
            let pending = this.update_in(cx, |this, _, cx| {
                if generation != this.unlock_generation || !matches!(this.entry.link, LinkStep::Waiting) { return None }
                cx.notify();
                let Ok((runtime, listener, svg, code)) = prepared else {
                    this.entry.link = LinkStep::Expired;
                    return None;
                };
                this.entry.link = LinkStep::Display(svg_picture(&svg), code);
                Some(runtime.spawn(async move {
                    tokio::select! {
                        _ = cancelled => None,
                        reply = listener.receive() => reply.ok().map(Zeroizing::new),
                    }
                }))
            }).ok().flatten();
            let Some(pending) = pending else { return };
            let reply = pending.await.ok().flatten();
            let _ = this.update_in(cx, |this, window, cx| {
                if generation != this.unlock_generation || !matches!(this.entry.link, LinkStep::Display(..)) { return }
                this.entry.link_cancel = None;
                this.entry.link = LinkStep::Expired;
                if let Some(payload) = reply
                    && let Ok(pairing) = vault_sync::parse_pairing_payload(&payload)
                {
                    let email = pairing.account_email.filter(|value| is_valid_email(value)).unwrap_or_default();
                    this.entry.email.update(cx, |state, cx| state.set_value(email.clone(), window, cx));
                    this.entry.link = LinkStep::Received(payload);
                    let field = if email.is_empty() { &this.entry.email } else { &this.password };
                    field.update(cx, |state, cx| state.focus(window, cx));
                }
                cx.notify();
            });
        }).detach();
    }

    fn cancel_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.entry.invited.take().is_some() && let Some(engine) = self.engine.clone() {
            cx.background_spawn(async move { engine.run(Command::DismissInvitationFile) }).detach();
        }
        let manual = self.entry.manual_for.take();
        self.entry.clear(window, cx);
        self.entry.manual_for = manual;
        self.change_form(Form::Login, window, cx);
    }

    pub(super) fn pick_login(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.email_needed() { return true }
        let email = self.entry.email.read(cx).value().trim().to_owned();
        if !is_valid_email(&email) {
            self.menu_error("Email incorrect".into(), cx);
            return false;
        }
        let matches = matching(&self.choices, &Settings::load(), &email);
        let selected = match matches.as_slice() {
            [one] if self.switch_origin().is_none() => Some(*one),
            _ => matches.into_iter().find(|a| matches!(&self.target, Target::Account(t) if t.id == a.id)),
        };
        let Some(account) = selected.cloned() else {
            self.menu_error("Email incorrect".into(), cx);
            return false;
        };
        if !matches!(&self.target, Target::Account(t) if t.id == account.id) {
            if self.browser_busy() {
                self.menu_error("Utilisez le compte demandé par le navigateur.".into(), cx);
                return false;
            }
            self.password_given = false;
            self.target = Target::Account(account);
            self.has_recovery_code = accounts_to_choose(&self.target).1;
        }
        true
    }

    pub(super) fn entry_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.entry.form == Form::Verify {
            return self.finish_signup(window, cx);
        }
        if self.entry.form == Form::Signup && self.entry.account_type.is_none() {
            return self.menu_error("Choisissez Personnel ou Organisation.".into(), cx);
        }
        let email = self.entry.email.read(cx).value().trim().to_owned();
        let password = Zeroizing::new(self.password.read(cx).value().to_string());
        let confirm = Zeroizing::new(self.entry.confirm.read(cx).value().to_string());
        let settings = Settings::load();
        if settings.disconnected_accounts.iter().any(|a| a.email.trim().eq_ignore_ascii_case(&email)
            && !email.is_empty() && std::path::Path::new(&a.db_path).is_file()) {
            return self.menu_error("Ce compte existe déjà sur cet ordinateur. Utilisez « Reconnecter ».".into(), cx);
        }
        if !matching(&self.choices, &settings, &email).is_empty() {
            return self.menu_error("Cette adresse est déjà utilisée sur cet appareil. Déverrouillez votre compte.".into(), cx);
        }
        if let Some(message) = create_problem("LocalVault", &email, &password, &confirm) {
            return self.menu_error(message.into(), cx);
        }
        if let Err(message) = self.start_engine(window, cx) { return self.menu_error(message, cx) }
        if self.entry.form == Form::Pair {
            let payload = match &self.entry.link {
                LinkStep::Manual => self.entry.pairing.read(cx).value().trim().to_string(),
                LinkStep::Received(payload) => payload.to_string(),
                _ => return,
            };
            if payload.is_empty() { return self.menu_error("Collez le code d’appairage de votre autre appareil.".into(), cx) }
            let name = email.split('@').next().unwrap_or_default().to_owned();
            let command = Command::JoinInitialAccount { name, email, password: password.to_string(), payload, remember_touch_id: false };
            return self.register(command, password, window, cx);
        }
        self.begin_enrollment(email, password, None, window, cx);
    }

    pub(super) fn enroll_existing(&mut self, account: Account, password: Zeroizing<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.awaiting_code = None;
        self.phase = Phase::Locked { error: None };
        if let Err(message) = self.start_engine(window, cx) { return self.menu_error(message, cx) }
        let email = address(&account, &Settings::load());
        let label = if email.is_empty() { "LocalVault".to_owned() } else { email };
        self.begin_enrollment(label, password, Some(account), window, cx);
    }

    fn begin_enrollment(&mut self, email: String, password: Zeroizing<String>, existing: Option<Account>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(engine) = self.engine.clone() else { return };
        self.phase = Phase::Opening;
        self.reset_inputs(window, cx);
        self.entry.confirm.update(cx, |s, cx| s.set_value("", window, cx));
        let generation = self.unlock_generation;
        let account_type = self.entry.account_type.unwrap_or_default();
        let task = cx.background_spawn(async move {
            let secret = vault_core::generate_totp_secret().map_err(|e| e.to_string())?;
            let payload = vault_core::build_totp_otpauth_uri("LocalVault", &email, &secret);
            let answer = engine.run(Command::QrSvg { payload })?;
            let svg = answer["svg"].as_str().ok_or("Code QR illisible.")?;
            Ok::<_, String>((email, password, secret, svg.to_owned()))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| {
                if generation != this.unlock_generation { return }
                this.phase = Phase::Locked { error: None };
                match result {
                    Ok((email, password, secret, svg)) => {
                        this.entry.enrollment = Some(Enrollment { account_type, existing, email, password, secret, qr: svg_picture(&svg), started: Instant::now() });
                        this.entry.form = Form::Verify;
                        this.focus_entry(window, cx);
                    }
                    Err(message) => this.menu_error(message, cx),
                }
                cx.notify();
            })
        }).detach();
        cx.notify();
    }

    pub(super) fn expire_signup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.entry.enrollment.as_ref().is_some_and(|e| e.started.elapsed() >= Duration::from_secs(600))
            && matches!(self.phase, Phase::Locked { .. }) {
            if self.enrolling_existing() {
                self.entry.enrollment = None;
                self.entry.form = Form::Login;
                self.reset_inputs(window, cx);
                self.use_password(Some("Code QR expiré. Saisissez de nouveau votre mot de passe.".into()), window, cx);
            } else {
                self.change_form(Form::Signup, window, cx);
                self.menu_error("Inscription expirée. Saisissez de nouveau votre mot de passe.".into(), cx);
            }
        }
    }

    pub(super) fn enrolling_existing(&self) -> bool {
        self.entry.enrollment.as_ref().is_some_and(|e| e.existing.is_some())
    }

    fn finish_signup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.expire_signup(window, cx);
        let Some(data) = self.entry.enrollment.as_ref() else { return };
        let code = self.code.read(cx).value().trim().to_owned();
        if code.len() != 6 || !code.bytes().all(|c| c.is_ascii_digit()) {
            return self.menu_error("Saisissez les six chiffres de votre application d’authentification.".into(), cx);
        }
        if let Some(account) = &data.existing {
            if !matches!(&self.target, Target::Account(target) if target == account) {
                return self.lock(window, cx);
            }
            let factor = SecondFactor::Enroll { secret: data.secret.clone(), code };
            self.code.update(cx, |s, cx| s.set_value("", window, cx));
            return self.open_account(account.clone(), data.password.clone(), Proof::Password, Some(factor), window, cx);
        }
        let command = Command::RegisterAccount {
            account_type: data.account_type,
            email: data.email.clone(), password: data.password.to_string(), secret: data.secret.to_string(), code,
        };
        self.register(command, data.password.clone(), window, cx);
    }

    fn register(&mut self, command: Command, password: Zeroizing<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(engine) = self.engine.clone() else { return };
        // A linked device or signed invitation never offers a bulk import.
        let offer_import = offer_first_import(self.entry.invited.as_deref(), &command);
        let generation = self.unlock_generation;
        self.phase = Phase::Opening;
        self.code.update(cx, |s, cx| s.set_value("", window, cx));
        let task = cx.background_spawn(async move {
            if accounts::shipped_app_running() { return Err("Quittez l’autre fenêtre LocalVault.".to_owned()) }
            let joining = matches!(command, Command::JoinInitialAccount { .. });
            let reply = engine.run(command)?;
            let id = if joining {
                engine.lock("primary");
                engine.wait_closed();
                "primary"
            } else {
                reply["created_account_id"].as_str().ok_or("Compte créé introuvable.")?
            };
            accounts::accounts().into_iter().find(|a| a.id == id).ok_or_else(|| "Compte créé introuvable.".to_owned())
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| {
                if this.unlock_generation != generation {
                    // A completed registration is durable, but a lock cancels auto-opening.
                    if matches!(this.phase, Phase::Locked { .. }) && let Ok(account) = result {
                        if matches!(this.target, Target::Empty) { this.target = Target::Account(account); }
                        (this.choices, this.has_recovery_code) = accounts_to_choose(&this.target);
                        this.focus_entry(window, cx);
                        cx.notify();
                    }
                    return;
                }
                match result {
                    Ok(account) => {
                        this.entry.clear(window, cx);
                        this.reset_inputs(window, cx);
                        this.entry.welcome = Some(offer_import);
                        this.target = Target::Account(account.clone());
                        (this.choices, this.has_recovery_code) = accounts_to_choose(&this.target);
                        this.open_account(account, password, Proof::Password, None, window, cx);
                    }
                    Err(message) => {
                        this.phase = Phase::Locked { error: Some(message.into()) };
                        this.focus_entry(window, cx);
                        cx.notify();
                    }
                }
            })
        }).detach();
        cx.notify();
    }

    pub(super) fn receive_invite(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.form_active() || self.browser_busy() || self.awaiting_code.is_some() || self.recovery.is_some()
            || !self.password.read(cx).value().is_empty() || !self.entry.email.read(cx).value().is_empty() {
            return self.menu_error("Terminez ou annulez la saisie en cours, puis rouvrez l’invitation.".into(), cx);
        }
        if let Err(message) = self.start_engine(window, cx) { return self.menu_error(message, cx) }
        let Some(engine) = self.engine.clone() else { return };
        self.stop_touch();
        self.entry.cancel_setup();
        self.phase = Phase::Opening;
        self.unlock_generation = self.unlock_generation.wrapping_add(1);
        let generation = self.unlock_generation;
        let task = cx.background_spawn(async move {
            engine.run(Command::ReceiveInvitationFile { path, replace_later: false })?;
            let pending = engine.run(Command::PendingInvitationFile)?;
            let email = pending["email"].as_str().unwrap_or_default().trim();
            if !is_valid_email(email) {
                engine.run(Command::DismissInvitationFile)?;
                return Err("L’adresse de l’invitation est invalide.".to_owned());
            }
            Ok((email.to_owned(), pending["role"] == "coowner"))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| {
                if this.unlock_generation != generation { return }
                this.phase = Phase::Locked { error: None };
                match result {
                    Ok((email, ownership)) => {
                        let found = matching(&this.choices, &Settings::load(), &email).first().copied().cloned();
                        this.entry.invited = Some(email.clone());
                        this.entry.owner_invitation = ownership;
                        this.entry.email.update(cx, |s, cx| s.set_value(email, window, cx));
                        if let Some(account) = found {
                            this.target = Target::Account(account);
                            this.password_given = false;
                            this.has_recovery_code = accounts_to_choose(&this.target).1;
                        } else {
                            this.entry.account_type = ownership.then_some(AccountType::Organization);
                            this.entry.form = Form::Signup;
                        }
                        this.focus_entry(window, cx);
                    }
                    Err(message) => this.menu_error(message, cx),
                }
                cx.notify();
            })
        }).detach();
        cx.notify();
    }

    fn line(&self, field: &Entity<InputState>, window: &Window, cx: &App) -> Div {
        let focused = field.focus_handle(cx).is_focused(window);
        div().w_full().h(px(44.)).flex_none().px(px(11.)).flex().items_center()
            .bg(rgb(surface_color())).rounded(px(11.)).border_1()
            .border_color(if focused { rgb(accent_color()).into() } else { rgba_hex(0x808080, 0.32) })
            .child(Input::new(field).appearance(false).w_full())
    }

    pub(super) fn entry_body(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let mut body = div().flex().flex_col().gap(px(12.)).w_full().text_center();
        let signup = self.entry.form == Form::Signup;
        let login = self.entry.form == Form::Login;
        let pairing = self.entry.form == Form::Pair;
        let verifying = self.entry.form == Form::Verify;
        let email = self.email_needed();
        let invited = self.entry.invited.is_some();
        let link = |id: &'static str, label: &'static str| button(id, label, ButtonTone::Ghost, false).text_color(rgb(accent_color())).self_center();
        let show_touch = login && !email
            && matches!(self.entry.prompt, Prompt::Touch | Prompt::Fallback)
            && self.touch_ready();
        if pairing && !matches!(self.entry.link, LinkStep::Manual | LinkStep::Received(_)) {
            body = match &self.entry.link {
                LinkStep::Display(picture, code) => body
                    .child(div().self_center().child(qr_box(picture, 192.)))
                    .child(description(tr("Verification code")))
                    .child(div().font_weight(FontWeight::SEMIBOLD).text_size(px(21.)).child(code.clone())),
                LinkStep::Expired => body.child(description(tr("QR code expired or unavailable.")))
                    .child(link("retry-link", tr("Try again")).on_click(cx.listener(|this, _, window, cx| this.change_form(Form::Pair, window, cx)))),
                _ => body.child(description(tr("Preparing QR code…"))),
            };
            return body.child(link("manual-link", tr("Use a text code")).debug_selector(|| "manual-link".into()).on_click(cx.listener(|this, _, window, cx| {
                this.entry.link_cancel = None;
                this.entry.link = LinkStep::Manual;
                this.focus_entry(window, cx);
                cx.notify();
            }))).child(link("cancel-link", tr("Cancel")).on_click(cx.listener(|this, _, window, cx| this.cancel_entry(window, cx))));
        }
        if signup && self.entry.owner_invitation {
            body = body.child(description("Cette invitation de propriétaire nécessite un compte Organisation."));
        } else if signup {
            let mut types = div().flex().gap(px(8.)).w_full();
            for (id, kind, label, subtitle) in [
                ("signup-personal", AccountType::Personal, "Personnel", "Pour moi"),
                ("signup-organization", AccountType::Organization, "Organisation", "Pour mon équipe"),
            ] {
                let selected = self.entry.account_type == Some(kind);
                types = types.child(div().id(id).debug_selector(move || id.into()).flex_1().min_w_0().cursor_pointer()
                    .flex().items_center().gap(px(9.)).p(px(10.)).rounded(px(11.))
                    .bg(rgb(surface_color())).border_2()
                    .border_color(if selected { rgba_hex(accent_color(), 1.) } else { rgba_hex(0x808080, 0.22) })
                    .child(localvault_gpui::accounts_page::signup_avatar(kind))
                    .child(div().flex().flex_col().items_start().gap(px(2.))
                        .child(div().font_weight(FontWeight::SEMIBOLD).text_size(px(14.)).child(label))
                        .child(div().text_size(px(12.)).text_color(rgb(secondary_color())).child(subtitle)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.entry.form == Form::Signup && matches!(this.phase, Phase::Locked { .. }) {
                            this.entry.account_type = Some(kind);
                            this.phase = Phase::Locked { error: None };
                            cx.notify();
                        }
                    })));
            }
            body = body.child(types).child(description("Ce choix est définitif. Vous pourrez partager des coffres dans les deux cas."));
        }
        if show_touch || (login && matches!(self.target, Target::Demo(_))) {
            body = body.child(self.touch_panel(cx));
        } else if login && matches!(self.target, Target::Empty) {
            body = body.child(description("Pour commencer, inscrivez-vous ou associez votre autre appareil."));
        } else if login && email && !self.entry.alternate {
            body = body.child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM)
                .child(tr("Enter your email and password, then complete two-factor authentication.")));
        } else if login && self.entry.prompt == Prompt::Required {
            body = body.child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM)
                .child(tr("Your security settings require your password.")));
        }
        if verifying {
            if let Some(data) = &self.entry.enrollment {
                body = body.child(div().self_center().child(qr_box(&data.qr, 184.)))
                    .child(self.line(&self.code, window, cx));
            }
        } else if !login || !matches!(self.target, Target::Empty) {
            if let Some(email) = &self.entry.invited {
                body = body.child(description("Invitation reçue pour")).child(div().font_weight(FontWeight::SEMIBOLD).child(email.clone()));
            } else if email || !login {
                body = body.child(self.line(&self.entry.email, window, cx));
            }
            if pairing && matches!(self.entry.link, LinkStep::Manual) { body = body.child(self.line(&self.entry.pairing, window, cx)) }
            body = body.child(self.unlock_row(window, cx));
            if login && !email && self.entry.prompt == Prompt::Setup {
                let checked = self.entry.setup_for.is_some();
                let mark = div().size(px(17.)).rounded(px(5.)).flex().items_center().justify_center()
                    .when(checked, |m| m.bg(rgb(accent_color())).child(icon(paths::CHECK, 12., 0xffffff)))
                    .when(!checked, |m| m.bg(rgb(surface_color())).border_1().border_color(rgba_hex(0x808080, 0.45)));
                body = body.child(div().id("enable-touch").self_center().flex().items_center().gap(px(8.))
                    .cursor_pointer().text_size(px(13.)).font_weight(FontWeight::MEDIUM)
                    .child(mark).child(icon(paths::TOUCH, 19., accent_color())).child("Activer Touch ID sur ce Mac")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Target::Account(account) = &this.target {
                            this.entry.setup_for = this.entry.setup_for.is_none().then(|| account.id.clone());
                            cx.notify();
                        }
                    })))
                    .child(description("Si vous cochez cette case, votre mot de passe sera enregistré dans le trousseau de ce Mac après vérification."));
            }
            if !login { body = body.child(self.line(&self.entry.confirm, window, cx)) }
            if signup {
                body = body.child(localvault_gpui::accounts_page::strength_block(
                    &self.password.read(cx).value(), &self.entry.confirm.read(cx).value(),
                ));
            }
        }
        if !login {
            let label = if self.enrolling_existing() { "Valider et déverrouiller" }
                else if verifying { "Valider et créer mon compte" } else if signup { "Continuer" } else { "Associer cet appareil" };
            body = body.child(button("continue", label, ButtonTone::Primary, false)
                .on_click(cx.listener(|this, _, window, cx| this.unlock(window, cx))));
        }
        if self.enrolling_existing() {
            return body.child(link("cancel-enrollment", "Annuler").on_click(cx.listener(|this, _, window, cx| {
                this.entry.enrollment = None;
                this.entry.form = Form::Login;
                this.reset_inputs(window, cx);
                this.use_password(None, window, cx);
            })));
        }
        if self.browser_busy() || matches!(self.target, Target::Demo(_)) { return body }
        if let Some(origin) = self.switch_origin().filter(|id| self.holds.contains_key(*id)) {
            let origin = origin.to_owned();
            if self.has_recovery_code {
                body = body.child(link("switch-recover", tr("Forgot your password?"))
                    .on_click(cx.listener(|this, _, window, cx| this.open_recovery(window, cx))));
            }
            return body.child(link("cancel-switch", "Annuler").on_click(cx.listener(move |this, _, window, cx| {
                if this.holds.contains_key(&origin) {
                    this.show_account(&origin, window, cx);
                }
            })));
        }
        if login && !invited {
            let signup = if matches!(self.target, Target::Empty) {
                button("signup", tr("Sign up"), ButtonTone::Primary, false)
            } else { link("signup", tr("Sign up")) };
            body = body.child(signup.on_click(cx.listener(|this, _, window, cx| this.change_form(Form::Signup, window, cx))));
            if matches!(self.target, Target::Empty) {
                body = body.child(link("restore-file", tr("Restore my vaults"))
                    .on_click(cx.listener(|this, _, window, cx| this.open_recovery(window, cx))));
                body = body.child(link("pair", tr("I already have an account"))
                    .on_click(cx.listener(|this, _, window, cx| this.change_form(Form::Pair, window, cx))));
            } else if self.choices.len() > 1 && !email {
                body = body.child(link("another", tr("Switch account")).on_click(cx.listener(|this, _, window, cx| {
                    this.entry.alternate = true;
                    this.change_form(Form::Login, window, cx);
                })));
            }
            if self.has_recovery_code || (email && !self.choices.is_empty()) {
                body = body.child(link("gate-recover", tr("Forgot your password?"))
                    .on_click(cx.listener(|this, _, window, cx| this.open_recovery(window, cx))));
            }
        }
        if login && !invited && self.choices.len() > 1 && email {
            let settings = Settings::load();
            let input = self.entry.email.read(cx).value();
            let duplicates = matching(&self.choices, &settings, &input);
            // Old profiles may share an address, or have none. Never show their names here.
            let mut options = div().flex().flex_wrap().justify_center().gap(px(6.));
            for (index, account) in self.choices.iter().enumerate() {
                let legacy = address(account, &settings).is_empty();
                if !(legacy || duplicates.len() > 1 && duplicates.contains(&account)) { continue }
                let id = account.id.clone();
                let label = if legacy { "Compte sans e-mail" } else { "Compte" };
                let selected = matches!(&self.target, Target::Account(t) if t.id == account.id);
                options = options.child(button(("legacy", index), format!("{label} {}", index + 1),
                    if selected { ButtonTone::Primary } else { ButtonTone::Secondary }, true)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.show_account(&id, window, cx);
                        this.entry.alternate = false;
                        this.focus_entry(window, cx);
                        cx.notify();
                    })));
            }
            body = body.child(options);
        }
        if self.form_active() {
            body = body.child(link("cancel-entry", "Annuler").on_click(cx.listener(|this, _, window, cx| this.cancel_entry(window, cx))));
        }
        body
    }
}

fn offer_first_import(invitation: Option<&str>, command: &Command) -> bool {
    invitation.is_none() && matches!(command, Command::RegisterAccount { .. })
}

#[cfg(test)]
mod tests {
    use super::{Command, Prompt, offer_first_import};

    #[test]
    fn only_a_known_account_with_its_own_enabled_and_allowed_sensor_starts_with_touch() {
        for enabled in [false, true] {
            for allowed in [false, true] {
                for available in [false, true] {
                    assert_eq!(Prompt::for_account(false, enabled, allowed, available), Prompt::Password);
                }
            }
        }
        assert_eq!(Prompt::for_account(true, true, true, true), Prompt::Touch);
        assert_eq!(Prompt::for_account(true, true, false, true), Prompt::Required);
        assert_eq!(Prompt::for_account(true, false, true, true), Prompt::Setup);
        assert_eq!(Prompt::for_account(true, false, false, true), Prompt::Password);
        assert_eq!(Prompt::for_account(true, false, true, false), Prompt::Password);
        assert_eq!(Prompt::for_account(true, true, true, false), Prompt::Password);
    }

    #[gpui_kit::test]
    fn text_fallback_and_cancellation_drop_the_pending_link(cx: &mut gpui_kit::TestAppContext) {
        use super::{Form, LinkStep, Target, UnlockScreen};
        use gpui_kit::*;
        cx.update(gpui_kit::component::init);
        let saved = std::rc::Rc::new(std::cell::RefCell::new(None));
        let capture = saved.clone();
        let (cancel, mut receiver) = tokio::sync::oneshot::channel();
        let (_, cx) = cx.add_window_view(move |window, cx| {
            let screen = cx.new(|cx| {
                let mut screen = UnlockScreen::new(Target::Empty, window, cx);
                screen.entry.form = Form::Pair;
                screen.entry.link = LinkStep::Waiting;
                screen.entry.link_cancel = Some(cancel);
                screen
            });
            *capture.borrow_mut() = Some(screen.clone());
            gpui_kit::component::Root::new(screen, window, cx)
        });
        let screen = saved.borrow().clone().unwrap();
        cx.run_until_parked();
        let bounds = cx.debug_bounds("manual-link").expect("text pairing fallback");
        cx.simulate_click(bounds.center(), Modifiers::none());
        cx.run_until_parked();
        assert!(receiver.try_recv().is_err_and(|e| e == tokio::sync::oneshot::error::TryRecvError::Closed));
        assert!(screen.read_with(cx, |s, _| matches!(s.entry.link, LinkStep::Manual)));
        screen.update_in(cx, |screen, window, cx| {
            screen.entry.link = LinkStep::Received(zeroize::Zeroizing::new("fixture".to_owned()));
            screen.cancel_entry(window, cx);
        });
        assert!(screen.read_with(cx, |s, _| s.entry.form == Form::Login && matches!(s.entry.link, LinkStep::Manual)));
    }

    #[gpui_kit::test]
    fn signup_requires_an_explicit_choice_that_clears_on_cancel(cx: &mut gpui_kit::TestAppContext) {
        use super::{AccountType, Form, Target, UnlockScreen};
        use gpui_kit::*;
        cx.update(gpui_kit::component::init);
        let saved = std::rc::Rc::new(std::cell::RefCell::new(None));
        let capture = saved.clone();
        let (_, cx) = cx.add_window_view(move |window, cx| {
            let screen = cx.new(|cx| UnlockScreen::new(Target::Empty, window, cx));
            *capture.borrow_mut() = Some(screen.clone());
            gpui_kit::component::Root::new(screen, window, cx)
        });
        let screen = saved.borrow().clone().unwrap();
        screen.update_in(cx, |screen, window, cx| screen.change_form(Form::Signup, window, cx));
        cx.run_until_parked();
        assert_eq!(screen.read_with(cx, |s, _| s.entry.account_type), None);
        for (id, kind) in [("signup-personal", AccountType::Personal), ("signup-organization", AccountType::Organization)] {
            let bounds = cx.debug_bounds(id).expect("account type option");
            cx.simulate_click(bounds.center(), Modifiers::none());
            cx.run_until_parked();
            assert_eq!(screen.read_with(cx, |s, _| s.entry.account_type), Some(kind));
        }
        screen.update_in(cx, |screen, window, cx| screen.cancel_entry(window, cx));
        assert_eq!(screen.read_with(cx, |s, _| s.entry.account_type), None);
    }

    #[gpui_kit::test]
    fn touch_setup_needs_explicit_consent_for_the_verified_account(cx: &mut gpui_kit::TestAppContext) {
        use super::{Form, Proof, Target, UnlockScreen};
        use gpui_kit::*;
        cx.update(gpui_kit::component::init);
        let path = std::env::temp_dir().join("localvault-gpui-consent-test").join("vault.db");
        let saved = std::rc::Rc::new(std::cell::RefCell::new(None));
        let capture = saved.clone();
        let (_, cx) = cx.add_window_view(move |window, cx| {
            let screen = cx.new(|cx| UnlockScreen::new(Target::Demo(path), window, cx));
            *capture.borrow_mut() = Some(screen.clone());
            gpui_kit::component::Root::new(screen, window, cx)
        });
        let screen = saved.borrow().clone().unwrap();
        screen.update_in(cx, |screen, window, cx| {
            screen.entry.prompt = super::Prompt::Setup;
            assert!(!screen.requested_touch("one", Proof::Password));
            screen.entry.setup_for = Some("one".into());
            assert!(screen.requested_touch("one", Proof::Password));
            assert!(!screen.requested_touch("two", Proof::Password));
            assert!(!screen.requested_touch("one", Proof::TouchId));
            screen.entry.form = Form::Signup;
            assert!(!screen.requested_touch("one", Proof::Password));
            screen.entry.form = Form::Login;
            screen.entry.cancel_setup();
            assert!(!screen.requested_touch("one", Proof::Password));
            screen.entry.setup_for = Some("one".into());
            screen.entry.manual_for = Some("one".into());
            screen.entry.clear(window, cx);
            assert!(screen.entry.setup_for.is_none() && screen.entry.manual_for.is_none());
        });
    }

    #[gpui_kit::test]
    fn selected_account_uses_password_and_explicit_address_changes_are_checked(cx: &mut gpui_kit::TestAppContext) {
        use super::{Account, Phase, Target, UnlockScreen};
        use gpui_kit::*;
        use localvault_gpui::settings::{AccountRecord, Settings};
        // A returning user with biometrics disabled, independent of the developer's profile.
        const CHILD: &str = "LOCALVAULT_PASSWORD_SWITCH_TEST";
        let Some(home) = std::env::var_os(CHILD) else {
            let folder = tempfile::tempdir().unwrap();
            let root = folder.path().join(".localvault");
            std::fs::create_dir(&root).unwrap();
            let db = root.join("vault.db");
            let settings = Settings {
                unlock_with_touch_id: false,
                accounts: vec![AccountRecord {
                    id: "team".into(), name: "Team".into(), email: "team@example.invalid".into(),
                    db_path: db.display().to_string(), ..Default::default()
                }],
                ..Default::default()
            };
            std::fs::write(root.join("settings.json"), serde_json::to_vec(&settings).unwrap()).unwrap();
            localvault_gpui::device::remember_login(&db);
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "entry::tests::selected_account_uses_password_and_explicit_address_changes_are_checked"])
                .env(CHILD, folder.path()).env("HOME", folder.path()).status().unwrap();
            assert!(status.success());
            return;
        };
        cx.update(gpui_kit::component::init);
        let db_path = std::path::PathBuf::from(home).join(".localvault").join("vault.db");
        assert_eq!(localvault_gpui::settings::primary_db_path(), db_path);
        let saved = std::rc::Rc::new(std::cell::RefCell::new(None));
        let capture = saved.clone();
        let (_, cx) = cx.add_window_view(move |window, cx| {
            let screen = cx.new(|cx| UnlockScreen::new(Target::Demo(db_path.clone()), window, cx));
            screen.update(cx, |screen, _| {
                screen.target = Target::Account(Account { id: "team".into(), name: "Team".into(), db_path });
                screen.entry.switching = Some(("first".into(), "team".into()));
            });
            *capture.borrow_mut() = Some(screen.clone());
            gpui_kit::component::Root::new(screen, window, cx)
        });
        let screen = saved.borrow().clone().unwrap();
        screen.update_in(cx, |screen, window, cx| {
            assert!(!screen.email_needed());
            assert_eq!(screen.switch_origin(), Some("first"));
            assert_eq!(screen.login_prompt(), super::Prompt::Password);
            assert!(screen.pick_login(cx));
            assert!(!screen.password_given);
            screen.unlock(window, cx);
            assert!(matches!(&screen.phase, Phase::Locked { error: Some(e) } if e.as_str() == "Mot de passe incorrect"));
            screen.entry.alternate = true;
            assert!(screen.email_needed());
            for input in ["invalid", "unknown@example.invalid"] {
                screen.entry.email.update(cx, |state, cx| state.set_value(input, window, cx));
                assert!(!screen.pick_login(cx));
                assert!(matches!(&screen.phase, Phase::Locked { error: Some(e) } if e.as_str() == "Email incorrect"));
            }
            screen.entry.clear(window, cx);
            assert!(screen.switch_origin().is_none());
        });
    }

    #[cfg(target_os = "macos")]
    #[gpui_kit::test]
    fn remembered_account_shows_password_below_touch_id(cx: &mut gpui_kit::TestAppContext) {
        use super::{Account, Target, UnlockScreen};
        use gpui_kit::*;
        // Render without a running sync engine or a real Keychain entry.
        const CHILD: &str = "LOCALVAULT_LOCK_LAYOUT_HOME";
        let Some(home) = std::env::var_os(CHILD) else {
            let folder = tempfile::tempdir().unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "entry::tests::remembered_account_shows_password_below_touch_id"])
                .env(CHILD, folder.path()).env("HOME", folder.path()).status().unwrap();
            assert!(status.success());
            return;
        };
        let db_path = std::path::PathBuf::from(home).join(".localvault").join("vault.db");
        assert_eq!(localvault_gpui::settings::primary_db_path(), db_path);
        localvault_gpui::settings::Settings::default().save().unwrap();
        let markers = db_path.with_file_name("gpui-touch");
        std::fs::create_dir_all(&markers).unwrap();
        std::fs::write(markers.join(format!("{}.enabled", hex::encode("team"))), b"1").unwrap();
        localvault_gpui::device::remember_login(&db_path);
        cx.update(gpui_kit::component::init);
        let saved = std::rc::Rc::new(std::cell::RefCell::new(None));
        let capture = saved.clone();
        let (_, cx) = cx.add_window_view(move |window, cx| {
            let screen = cx.new(|cx| UnlockScreen::new(Target::Demo(db_path.clone()), window, cx));
            screen.update(cx, |screen, _| {
                screen.target = Target::Account(Account { id: "team".into(), name: "Team".into(), db_path });
                screen.entry.prompt = super::Prompt::Touch;
                assert!(screen.touch_ready());
            });
            *capture.borrow_mut() = Some(screen.clone());
            gpui_kit::component::Root::new(screen, window, cx)
        });
        let screen = saved.borrow().clone().unwrap();
        cx.run_until_parked();
        let password = cx.debug_bounds("entry-password").expect("password on a remembered account");
        let slot = screen.read_with(cx, |screen, _| screen.touch_slot.get());
        assert!(slot.size.width > px(0.));
        assert!(password.origin.y >= slot.origin.y + slot.size.height);
        screen.update_in(cx, |screen, window, cx| screen.use_password(None, window, cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("entry-password").is_some());
        screen.update_in(cx, |screen, window, cx| {
            assert!(screen.pending_touch.is_none());
            screen.password.update(cx, |field, cx| field.set_value("typing", window, cx));
            screen.touch_on_return(window, cx);
            assert!(screen.pending_touch.is_none());
            assert_eq!(screen.password.read(cx).value().as_ref(), "typing");
            assert_eq!(screen.entry.manual_for.as_deref(), Some("team"));
            screen.password.update(cx, |field, cx| field.set_value("", window, cx));
            screen.touch_on_return(window, cx);
            assert!(screen.entry.manual_for.is_none());
            assert_eq!(screen.pending_touch.is_some(), macos_embedded_touch::is_available());
            screen.stop_touch();
            assert!(screen.pending_touch.is_none());
        });
    }

    #[cfg(target_os = "macos")]
    #[gpui_kit::test]
    fn cancelling_a_switch_resumes_the_held_session(cx: &mut gpui_kit::TestAppContext) {
        use super::{Phase, Target, UnlockScreen, accounts};
        use gpui_kit::*;
        use localvault_gpui::{demo::open_demo_vault, settings::{AccountRecord, Settings}, vault::Vault};
        // Isolate the global account registry without changing HOME for parallel tests.
        const CHILD: &str = "LOCALVAULT_SWITCH_TEST_HOME";
        let Some(home) = std::env::var_os(CHILD) else {
            let folder = tempfile::tempdir().unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "entry::tests::cancelling_a_switch_resumes_the_held_session"])
                .env(CHILD, folder.path()).env("HOME", folder.path()).status().unwrap();
            assert!(status.success());
            return;
        };
        let mut settings = Settings { remote_relay_sync: false, labs_lan_auto_sync: false, ..Default::default() };
        let first = std::path::PathBuf::from(home).join(".localvault").join("vault.db");
        assert_eq!(localvault_gpui::settings::primary_db_path(), first);
        let other = first.with_file_name("other").join("vault.db");
        settings.profile_email = "first@example.invalid".into();
        let store = open_demo_vault(&first, "snapshot").unwrap();
        drop(open_demo_vault(&other, "different").unwrap());
        settings.accounts.push(AccountRecord {
            id: "team".into(), name: "Team".into(), email: "team@example.invalid".into(),
            db_path: other.display().to_string(), ..Default::default()
        });
        settings.save().unwrap();
        let account = accounts::accounts().into_iter().find(|a| a.db_path == first).unwrap();
        let hold = accounts::hold_opened(&account).unwrap();
        let mut vault = Vault::synced(&account, store).unwrap();
        cx.update(gpui_kit::component::init);
        let saved = std::rc::Rc::new(std::cell::RefCell::new(None));
        let capture = saved.clone();
        let (_, cx) = cx.add_window_view(|window, cx| {
            // The test scheduler cannot receive callbacks from the sync runtime. Supply
            // the isolated backend directly, without subscribing to its native menu events.
            let screen = cx.new(|cx| UnlockScreen::new(Target::Demo(first.clone()), window, cx));
            *capture.borrow_mut() = Some(screen.clone());
            gpui_kit::component::Root::new(screen, window, cx)
        });
        let screen = saved.borrow().clone().unwrap();
        screen.update_in(cx, |screen, window, cx| {
            screen.target = Target::Account(account.clone());
            screen.engine = Some(localvault_gpui::engine::Engine::start("0.0.0-test").unwrap());
            screen.hand_to_engine(&account, &vault, true, window, cx).unwrap();
            vault.managed_by_engine();
            screen.holds.insert(account.id.clone(), hold);
            screen.show_vault(Ok(vault), window, cx);
            assert!(matches!(screen.phase, Phase::Open(_)));
            screen.show_account("team", window, cx);
            assert_eq!(screen.switch_name(), Some("Team"));
            assert!(screen.email_needed());
            assert_eq!(screen.entry.prompt, super::Prompt::Password);
            screen.entry.email.update(cx, |state, cx| state.set_value("first@example.invalid", window, cx));
            assert!(!screen.pick_login(cx));
            assert_eq!(screen.switch_name(), Some("Team"));
            screen.entry.email.update(cx, |state, cx| state.set_value("team@example.invalid", window, cx));
            assert!(screen.pick_login(cx));
            screen.show_account(&account.id, window, cx);
            assert!(matches!(screen.phase, Phase::Open(_)));

            // Fake only the on-disk flags in this test's private HOME. Never touch the Keychain.
            localvault_gpui::device::remember_login(&other);
            let markers = first.with_file_name("gpui-touch");
            std::fs::create_dir_all(&markers).unwrap();
            std::fs::write(markers.join("primary.enabled"), b"1").unwrap();
            screen.show_account("team", window, cx);
            assert_eq!(screen.switch_name(), Some("Team"));
            assert!(!screen.email_needed());
            let available = macos_embedded_touch::is_available();
            assert_eq!(screen.entry.prompt, if available { super::Prompt::Setup } else { super::Prompt::Password });
            assert!(!screen.touch_ready());
            screen.show_account(&account.id, window, cx);
            std::fs::write(markers.join(format!("{}.enabled", hex::encode("team"))), b"1").unwrap();
            screen.show_account("team", window, cx);
            assert_eq!(screen.entry.prompt, if available { super::Prompt::Touch } else { super::Prompt::Password });
            assert!(screen.touch_ready());
            assert!(!screen.email_needed());
            screen.use_password(None, window, cx);
            assert_eq!(screen.switch_name(), Some("Team"));
            assert_eq!(screen.entry.prompt, if available { super::Prompt::Fallback } else { super::Prompt::Password });
            assert!(!screen.email_needed());
            assert!(matches!(screen.phase, Phase::Locked { .. }));
            assert!(screen.engine.as_ref().unwrap().opened_vault("team").is_none());
            let origin = screen.switch_origin().unwrap().to_owned();
            assert!(screen.holds.contains_key(&origin));
            screen.show_account(&origin, window, cx);
            assert!(matches!(screen.phase, Phase::Open(_)));
            assert!(matches!(&screen.target, Target::Account(a) if a.id == account.id));
            screen.lock(window, cx);
            assert!(screen.holds.is_empty());
            assert!(screen.switch_name().is_none());
            assert!(screen.switch_origin().is_none());
            screen.engine.as_ref().unwrap().wait_closed();
        });
    }

    #[test]
    fn import_is_only_offered_on_independent_signup() {
        let registration = Command::RegisterAccount {
            account_type: Default::default(),
            email: "camille@exemple.fr".into(), password: String::new(), code: String::new(), secret: String::new(),
        };
        assert!(offer_first_import(None, &registration));
        assert!(!offer_first_import(Some("camille@exemple.fr"), &registration));
        assert!(!offer_first_import(None, &Command::JoinInitialAccount {
            name: String::new(), email: String::new(), password: String::new(), payload: String::new(), remember_touch_id: false,
        }));
    }
}
