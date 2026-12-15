//! Entry to a local account. Only a verified invitation may supply an address.
use super::*;
use localvault_gpui::accounts_page::{create_problem, is_valid_email};
use localvault_gpui::settings::Settings;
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

struct Enrollment {
    email: String,
    password: Zeroizing<String>,
    secret: Zeroizing<String>,
    qr: Arc<Image>,
    started: Instant,
}

pub(super) struct Entry {
    pub form: Form,
    pub email: Entity<InputState>,
    confirm: Entity<InputState>,
    pairing: Entity<InputState>,
    enrollment: Option<Enrollment>,
    invited: Option<String>,
    alternate: bool,
    pub welcome: Option<bool>,
    _watch: Vec<Subscription>,
}

fn address(account: &Account, settings: &Settings) -> String {
    settings.account_identity(&account.id).1.trim().to_owned()
}

fn matching<'a>(accounts: &'a [Account], settings: &Settings, email: &str) -> Vec<&'a Account> {
    accounts.iter().filter(|a| address(a, settings).eq_ignore_ascii_case(email.trim())).collect()
}

fn known(account: &Account) -> bool {
    account.db_path.with_file_name("gpui-password-confirmed").is_file()
}

pub(super) fn remember(account: &Account) {
    // A display preference only. Touch ID always checks the device unlock policy separately.
    let _ = std::fs::OpenOptions::new().create_new(true).write(true)
        .open(account.db_path.with_file_name("gpui-password-confirmed"));
}

impl Entry {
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
        Self { form: Form::Login, email, confirm, pairing, enrollment: None, invited: None,
            alternate: false, welcome: None, _watch: watch }
    }

    pub fn clear(&mut self, window: &mut Window, cx: &mut App) {
        for input in [&self.email, &self.confirm, &self.pairing] {
            input.update(cx, |state, cx| state.set_value("", window, cx));
        }
        self.form = Form::Login;
        self.enrollment = None;
        self.alternate = false;
        self.invited = None;
        self.welcome = None;
    }
}

impl UnlockScreen {
    pub(super) fn email_needed(&self) -> bool {
        match &self.target {
            Target::Demo(_) => false,
            Target::Empty => true,
            Target::Account(a) => self.entry.alternate || self.entry.invited.is_some()
                || (!self.password_given && !known(a) && !address(a, &Settings::load()).is_empty()),
        }
    }

    pub(super) fn form_active(&self) -> bool {
        self.entry.form != Form::Login || self.entry.invited.is_some() || self.entry.alternate
    }

    pub(super) fn focus_entry(&self, window: &mut Window, cx: &mut App) {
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
        self.entry.form = form;
        self.phase = Phase::Locked { error: None };
        self.focus_entry(window, cx);
        cx.notify();
    }

    fn cancel_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.entry.invited.take().is_some() && let Some(engine) = self.engine.clone() {
            cx.background_spawn(async move { engine.run(Command::DismissInvitationFile) }).detach();
        }
        self.entry.clear(window, cx);
        self.change_form(Form::Login, window, cx);
    }

    pub(super) fn pick_login(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.email_needed() { return true }
        let email = self.entry.email.read(cx).value().trim().to_owned();
        if !is_valid_email(&email) {
            self.menu_error("Saisissez une adresse e-mail valide.".into(), cx);
            return false;
        }
        let matches = matching(&self.choices, &Settings::load(), &email);
        let selected = match matches.as_slice() {
            [one] => Some(*one),
            _ => matches.into_iter().find(|a| matches!(&self.target, Target::Account(t) if t.id == a.id)),
        };
        let Some(account) = selected.cloned() else {
            self.menu_error("Aucun compte correspondant sur cet appareil. Associez un appareil existant ou inscrivez-vous.".into(), cx);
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
        let email = self.entry.email.read(cx).value().trim().to_owned();
        let password = Zeroizing::new(self.password.read(cx).value().to_string());
        let confirm = Zeroizing::new(self.entry.confirm.read(cx).value().to_string());
        if !matching(&self.choices, &Settings::load(), &email).is_empty() {
            return self.menu_error("Cette adresse est déjà utilisée sur cet appareil. Déverrouillez votre compte.".into(), cx);
        }
        if let Some(message) = create_problem("LocalVault", &email, &password, &confirm) {
            return self.menu_error(message.into(), cx);
        }
        if let Err(message) = self.start_engine(window, cx) { return self.menu_error(message, cx) }
        let Some(engine) = self.engine.clone() else { return };
        if self.entry.form == Form::Pair {
            let payload = self.entry.pairing.read(cx).value().trim().to_string();
            if payload.is_empty() { return self.menu_error("Collez le code d’appairage de votre autre appareil.".into(), cx) }
            let name = email.split('@').next().unwrap_or_default().to_owned();
            let command = Command::JoinInitialAccount { name, email, password: password.to_string(), payload, remember_touch_id: false };
            return self.register(command, password, window, cx);
        }
        self.phase = Phase::Opening;
        self.reset_inputs(window, cx);
        self.entry.confirm.update(cx, |s, cx| s.set_value("", window, cx));
        let generation = self.unlock_generation;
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
                        this.entry.enrollment = Some(Enrollment { email, password, secret, qr: svg_picture(&svg), started: Instant::now() });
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
            self.change_form(Form::Signup, window, cx);
            self.menu_error("Inscription expirée. Saisissez de nouveau votre mot de passe.".into(), cx);
        }
    }

    fn finish_signup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.expire_signup(window, cx);
        let Some(data) = self.entry.enrollment.as_ref() else { return };
        let code = self.code.read(cx).value().trim().to_owned();
        if code.len() != 6 || !code.bytes().all(|c| c.is_ascii_digit()) {
            return self.menu_error("Saisissez les six chiffres de votre application d’authentification.".into(), cx);
        }
        let command = Command::RegisterAccount {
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
            Ok(email.to_owned())
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| {
                if this.unlock_generation != generation { return }
                this.phase = Phase::Locked { error: None };
                match result {
                    Ok(email) => {
                        let found = matching(&this.choices, &Settings::load(), &email).first().copied().cloned();
                        this.entry.invited = Some(email.clone());
                        this.entry.email.update(cx, |s, cx| s.set_value(email, window, cx));
                        if let Some(account) = found {
                            this.target = Target::Account(account);
                            this.password_given = false;
                            this.has_recovery_code = accounts_to_choose(&this.target).1;
                        } else {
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
        if login && (matches!(self.target, Target::Demo(_)) || self.touch_ready()) {
            body = body.child(self.touch_panel(cx));
        } else if login && matches!(self.target, Target::Empty) {
            body = body.child(description("Pour commencer, inscrivez-vous ou associez votre autre appareil."));
        } else if login {
            body = body.child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM)
                .child(if email && !self.entry.alternate {
                    "Pour la première connexion, déverrouillez avec votre mot de passe."
                } else { "Déverrouiller avec le mot de passe" }));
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
            if pairing { body = body.child(self.line(&self.entry.pairing, window, cx)) }
            body = body.child(self.unlock_row(window, cx));
            if !login { body = body.child(self.line(&self.entry.confirm, window, cx)) }
            if signup {
                body = body.child(localvault_gpui::accounts_page::strength_block(
                    &self.password.read(cx).value(), &self.entry.confirm.read(cx).value(),
                ));
            }
        }
        if !login {
            let label = if verifying { "Valider et créer mon compte" } else if signup { "Continuer" } else { "Associer cet appareil" };
            body = body.child(button("continue", label, ButtonTone::Primary, false)
                .on_click(cx.listener(|this, _, window, cx| this.unlock(window, cx))));
        }
        if self.browser_busy() || matches!(self.target, Target::Demo(_)) { return body }
        if login && !invited {
            let signup = if matches!(self.target, Target::Empty) {
                button("signup", "S’inscrire", ButtonTone::Primary, false)
            } else { link("signup", "S’inscrire") };
            body = body.child(signup.on_click(cx.listener(|this, _, window, cx| this.change_form(Form::Signup, window, cx))));
            if matches!(self.target, Target::Empty) {
                body = body.child(link("restore-file", "Restaurer mon coffre depuis une sauvegarde")
                    .on_click(cx.listener(|this, _, window, cx| this.open_recovery(window, cx))));
                body = body.child(link("pair", "J’ai déjà LocalVault sur un autre appareil")
                    .on_click(cx.listener(|this, _, window, cx| this.change_form(Form::Pair, window, cx))));
            } else if self.choices.len() > 1 && !email {
                body = body.child(link("another", "Changer de compte").on_click(cx.listener(|this, _, window, cx| {
                    this.entry.alternate = true;
                    this.change_form(Form::Login, window, cx);
                })));
            }
            if self.has_recovery_code || (email && !self.choices.is_empty()) {
                body = body.child(link("gate-recover", "Mot de passe oublié ?")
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
mod import_tests {
    use super::{Command, offer_first_import};

    #[test]
    fn import_is_only_offered_on_independent_signup() {
        let registration = Command::RegisterAccount {
            email: "camille@exemple.fr".into(), password: String::new(), code: String::new(), secret: String::new(),
        };
        assert!(offer_first_import(None, &registration));
        assert!(!offer_first_import(Some("camille@exemple.fr"), &registration));
        assert!(!offer_first_import(None, &Command::JoinInitialAccount {
            name: String::new(), email: String::new(), password: String::new(), payload: String::new(), remember_touch_id: false,
        }));
    }
}
