//! Who has access to what, over the whole window: the page of a vault (`drawVaultPage()`), the
//! sharing of vaults (`drawShareView()`) and the people of every vault (`drawPeopleSettings()`),
//! as the shipped app draws them. Every change goes through the backend, which keeps the rules:
//! owners above administrators, and the proof required before a member change.

use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::component::input::{Escape, InputState, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::Value;
use vault_desktop_engine::Command;

use crate::language::tr;
use crate::share_data::{
    Backend, CHROME_WEB_STORE_URL, DOWNLOAD_PAGE, InviteTarget, Joined, Member, MemberActions, MemberList, SentInvitation, Status, Transfer,
    VaultInfo, invitation_roles, invitation_sent_toast, invitations_of, invite_targets,
    invited_vault, is_valid_email, joined_of, joined_text, let_in_detail, local_day, local_moment, member_actions, member_name, members_of,
    people, role_label, sent_invitation_line, several_accounts, status_of, transfer_text, transfers_of, vault_label, vaults_of,
    visible_members,
};
use crate::share_ui::{
    actions_row, area_box, button, card_title, description, field_label, in_background, input_box, member_info, member_row, note, page,
    page_header, problem, qr_box, read_only_text, section_card, segment, segmented, select_face, select_list, select_option, svg_picture,
    switch_row,
};
use crate::ui::{icon, paths, rgba_hex, BORDER_ALPHA, ButtonTone, secondary_color, neutral_tint};
use crate::vault_dialogs::{Proof, ProofDialog, ProofEvent, ProofRequest, vault_picture};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    People,
    Integrations,
    Apps,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// The page of one vault, on one of its tabs.
    Vault(Tab),
    /// "Partage de coffre": one's identity card, inviting, accepting, the members.
    Share,
    /// "Organisation": inviting to a vault or to the app, and the people of every vault.
    Organisation,
}

pub enum SharingEvent {
    Close,
    Toast(String),
    /// Vaults or their members changed: the lists of the window are out of date.
    Changed,
    /// "Modifier": the window that renames the vault.
    EditVault(VaultInfo),
    /// "Afficher les éléments" of that vault.
    ShowVault(String),
}

/// The links of tr("Share LocalVault"): title, detail, address, and what is said until the
/// store has published the app.
const SHARE_LINKS: [(&str, &str, &str, &str); 4] = [
    ("Ordinateur", "Mac, Windows et Linux", DOWNLOAD_PAGE, ""),
    ("Extension Chrome", "Chrome, Brave et Edge", CHROME_WEB_STORE_URL, ""),
    ("iPhone", "App Store", crate::share_data::IPHONE_URL, ""),
    ("Android", "Google Play", "https://play.google.com/store/apps/details?id=com.soflution.localvault", "En cours de publication sur Google Play."),
];

/// Everything the page draws, as the backend told it at the last reading.
#[derive(Default)]
struct Loaded {
    status: Status,
    vaults: Vec<VaultInfo>,
    /// The members of the vault the page is about.
    members: MemberList,
    invitations: Vec<SentInvitation>,
    invitations_loaded: bool,
    transfers: Vec<Transfer>,
    joined: Vec<Joined>,
    /// For "Organisation": the members of every vault that is not Personal.
    all_members: Vec<(String, Vec<Member>)>,
    /// The QR codes of the links that are live, as SVG.
    link_codes: Vec<Option<String>>,
}

/// The vault "Partage de coffre" is about: the one asked for when it can be shared, else the
/// first that can.
fn share_target<'a>(vaults: &'a [VaultInfo], wanted: &str) -> Option<&'a VaultInfo> {
    let mut shareable = vaults.iter().filter(|vault| !vault.personal);
    shareable.clone().find(|vault| vault.id == wanted).or_else(|| shareable.next())
}

fn load(backend: &Backend, mode: Mode, wanted: &str) -> Result<Loaded, String> {
    let status = status_of(&backend(Command::Status)?);
    let mut vaults = vaults_of(&backend(Command::ListVaults)?);
    if mode == Mode::Organisation {
        if !status.organization(&status.active_account_id) {
            return Err("Choisissez un compte d’organisation.".into());
        }
        let id = if status.active_account_id.is_empty() { "primary" } else { &status.active_account_id };
        vaults.retain(|vault| vault.account_id == id);
    }
    let target = match mode {
        Mode::Vault(_) => vaults.iter().find(|vault| vault.id == wanted),
        Mode::Share | Mode::Organisation => share_target(&vaults, wanted),
    };
    let members = match target {
        Some(vault) if !vault.personal => members_of(&backend(Command::ListMembers { vault_id: vault.id.clone() })?),
        _ => MemberList::default(),
    };
    // Invitations, hand-overs and waiting requests are reminders: the page works without them.
    let list = backend(Command::ListEmailInvitations).ok().filter(|answer| answer["invitations"].is_array());
    let invitations_loaded = list.is_some();
    let invitations = list.as_ref().map(invitations_of).unwrap_or_default();
    let transfers = backend(Command::ListVaultTransfers).map(|answer| transfers_of(&answer)).unwrap_or_default();
    let joined = backend(Command::JoinedInvitations).map(|answer| joined_of(&answer)).unwrap_or_default();
    let (mut all_members, mut link_codes) = (Vec::new(), Vec::new());
    if mode == Mode::Organisation {
        for vault in vaults.iter().filter(|vault| !vault.personal) {
            let list = backend(Command::ListMembers { vault_id: vault.id.clone() }).map(|answer| members_of(&answer).members).unwrap_or_default();
            all_members.push((vault.id.clone(), list));
        }
        for (.., url, soon) in SHARE_LINKS {
            let code = soon.is_empty().then(|| backend(Command::QrSvg { payload: url.to_string() }).ok()).flatten();
            link_codes.push(code.and_then(|answer| answer["svg"].as_str().map(str::to_string)));
        }
    }
    Ok(Loaded { status, vaults, members, invitations, invitations_loaded, transfers, joined, all_members, link_codes })
}

#[derive(Clone, PartialEq, Eq)]
enum Select {
    /// The vault "Partage de coffre" is about.
    Vault,
    /// "Coffre" of the Organisation page.
    Target,
    /// The role of the member with that key.
    Role(String),
}

/// What a confirmed proof sets off.
struct Pending {
    command: Box<dyn FnOnce(Proof) -> Command + Send>,
    completion: Completion,
    /// The account's 2FA code is asked with the proof: every change but accepting a vault.
    needs_totp: bool,
}

enum Completion {
    Toast(String),
    NewInvitation,
    ReopenedInvitation,
    CopyInvitation,
}

impl Pending {
    fn new(command: impl FnOnce(Proof) -> Command + Send + 'static, done: impl Into<String>) -> Self {
        Self { command: Box::new(command), completion: Completion::Toast(done.into()), needs_totp: true }
    }
}

/// Only the page that obtained the proof can present this signed invitation.
struct PreparedInvitation {
    email: String,
    detail: String,
    file: Option<PreparedFile>,
    subject: String,
    body: String,
}

struct PreparedFile {
    name: String,
    token: String,
    contents: String,
}

impl PreparedInvitation {
    fn from_answer(answer: &Value) -> Result<Self, String> {
        let missing = || "Impossible de relire l’invitation. Vérifiez les invitations en attente.".to_string();
        let field = |key: &str| answer[key].as_str().ok_or_else(missing);
        let role = field("role")?;
        let scope = match (answer["all_vaults"].as_bool().ok_or_else(missing)?, role) {
            (true, "manager" | "coowner") => "Tous les coffres partagés actuels et futurs",
            (true, _) => "Tous les coffres partagés actuels",
            _ => field("vault_name")?,
        };
        let expiry = answer["expires_unix"].as_i64().and_then(|v| v.checked_mul(1000)).ok_or_else(missing)?;
        Ok(Self {
            email: field("email")?.into(),
            detail: format!("{scope} · {} · Valable jusqu’au {}", role_label(role), local_moment(expiry)),
            file: Some(PreparedFile {
                name: field("file_name")?.into(), token: field("token")?.into(), contents: field("contents")?.into(),
            }),
            subject: field("subject")?.into(),
            body: field("body")?.into(),
        })
    }

    fn action(&self, mail: bool) -> Option<Command> {
        if let Some(file) = &self.file {
            Some(Command::PresentPreparedInvitation {
                contents: file.contents.clone(),
                draft: mail.then(|| (self.subject.clone(), self.body.clone())),
            })
        } else {
            mail.then(|| Command::ComposeAppInvitation {
                email: self.email.clone(), subject: self.subject.clone(), body: self.body.clone(),
            })
        }
    }
}

pub struct SharingPage {
    backend: Option<Backend>,
    mode: Mode,
    /// The vault the page is about; empty until one is known.
    vault_id: String,
    data: Option<Loaded>,
    return_opacity: f32,
    in_settings: bool,
    load_error: Option<SharedString>,
    reload_id: u64,
    pictures: HashMap<String, Option<Arc<Image>>>,
    link_codes: Vec<Option<Arc<Image>>>,
    email: Entity<InputState>,
    incoming_card: Entity<TextareaState>,
    received: Entity<TextareaState>,
    quick_name: Entity<InputState>,
    role: String,
    target: InviteTarget,
    /// One's identity card once asked for: its text and its QR code.
    card: Option<(SharedString, Arc<Image>)>,
    invitation: Option<SharedString>,
    invite_error: Option<SharedString>,
    prepared: Option<PreparedInvitation>,
    delivery_note: Option<SharedString>,
    accept_error: Option<SharedString>,
    card_way: bool,
    select: Option<Select>,
    proof: Option<(Entity<ProofDialog>, Subscription)>,
    pending: Option<Pending>,
    composing: bool,
    saving_invitation: bool,
    focus: FocusHandle,
}

impl EventEmitter<SharingEvent> for SharingPage {}

impl SharingPage {
    pub fn new(backend: Option<Backend>, mode: Mode, vault_id: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let line = |placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let area = |placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| TextareaState::new(window, cx).rows(3).placeholder(placeholder))
        };
        let mut page = Self {
            backend,
            mode,
            vault_id,
            data: None,
            return_opacity: 1.,
            in_settings: false,
            load_error: None,
            reload_id: 0,
            pictures: HashMap::new(),
            link_codes: Vec::new(),
            email: line("name@example.com", window, cx),
            incoming_card: area("Coller la carte reçue…", window, cx),
            received: area("Coller l'invitation reçue…", window, cx),
            quick_name: line("Ex. Projet, Équipe, Partenaire…", window, cx),
            role: "editor".into(),
            target: InviteTarget::AppOnly,
            card: None,
            invitation: None,
            invite_error: None,
            prepared: None,
            delivery_note: None,
            accept_error: None,
            card_way: false,
            select: None,
            proof: None,
            pending: None,
            composing: false,
            saving_invitation: false,
            focus: cx.focus_handle(),
        };
        page.reload(window, cx);
        page
    }

    /// Gives the keyboard to the page.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }

    pub(crate) fn use_settings_sidebar(&mut self) {
        self.in_settings = true;
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Reads everything again: after a change made here, or one the window was told of.
    pub fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reload_id += 1;
        let reload_id = self.reload_id;
        let (mode, wanted) = (self.mode, self.vault_id.clone());
        in_background(self.backend.clone(), window, cx, move |backend| load(backend, mode, &wanted), move |this, loaded, _, cx| {
            // The page moved on while the backend answered: that answer is for another page.
            if this.mode != mode || this.reload_id != reload_id {
                return;
            }
            match loaded {
                Ok(loaded) => this.show(loaded, cx),
                Err(message) => this.load_error = Some(message.into()),
            }
        });
    }

    fn show(&mut self, loaded: Loaded, cx: &mut Context<Self>) {
        self.load_error = None;
        match self.mode {
            // A vault that is gone has no page left.
            Mode::Vault(_) if !loaded.vaults.iter().any(|vault| vault.id == self.vault_id) => {
                cx.emit(SharingEvent::Close);
                return;
            }
            Mode::Vault(_) => {}
            Mode::Share | Mode::Organisation => {
                self.vault_id = share_target(&loaded.vaults, &self.vault_id).map(|vault| vault.id.clone()).unwrap_or_default();
            }
        }
        // A disappearing selection never grants a different vault.
        if !invite_targets(&loaded.vaults).iter().any(|(target, _)| *target == self.target) {
            self.target = InviteTarget::AppOnly;
        }
        // A missing list on a transient failure is not proof of cancellation.
        if loaded.invitations_loaded
            && let Some(file) = self.prepared.as_ref().and_then(|invite| invite.file.as_ref())
            && !loaded.invitations.iter().any(|invite| invite.token == file.token && invite.requested.is_none())
        {
            self.reset_invitation();
        }
        self.pictures = loaded.vaults.iter().map(|vault| (vault.id.clone(), vault_picture(&vault.icon, &vault.id, vault.personal))).collect();
        self.link_codes = loaded.link_codes.iter().map(|code| code.as_deref().map(svg_picture)).collect();
        self.data = Some(loaded);
        self.keep_role_offered();
    }

    fn vault(&self) -> Option<&VaultInfo> {
        self.data.as_ref()?.vaults.iter().find(|vault| vault.id == self.vault_id)
    }

    /// The roles the invitation form offers for the vault it is about.
    fn offered_roles(&self) -> &'static [&'static str] {
        let Some(data) = &self.data else {
            return invitation_roles(false);
        };
        match self.mode {
            Mode::Organisation => crate::share_data::organisation_roles(&data.vaults, &self.target),
            // Only the owner of a protected vault names an administrator.
            _ => invitation_roles(data.members.protected && self.vault().is_some_and(|v|
                v.is_owner() && data.status.organization(&v.account_id))),
        }
    }

    fn keep_role_offered(&mut self) {
        if !self.offered_roles().contains(&self.role.as_str()) {
            self.role = "editor".into();
        }
    }

    fn toast(&self, text: impl Into<String>, cx: &mut Context<Self>) {
        cx.emit(SharingEvent::Toast(text.into()));
    }

    fn return_to_organisation(&mut self, cx: &mut Context<Self>) {
        if self.mode != Mode::Organisation { return; }
        self.select = None;
        if self.prepared.is_some() { self.reset_invitation(); }
        self.invite_error = None;
        self.return_opacity = 0.72;
        cx.spawn(async move |this, cx| {
            for frame in 1..=8 {
                cx.background_executor().timer(std::time::Duration::from_millis(16)).await;
                if this.update(cx, |page, cx| {
                    page.return_opacity = 0.72 + 0.28 * frame as f32 / 8.;
                    cx.notify();
                }).is_err() { break; }
            }
        }).detach();
    }

    fn switch_to(&mut self, mode: Mode, vault_id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = mode;
        if let Some(vault_id) = vault_id {
            self.vault_id = vault_id;
        }
        self.select = None;
        if self.prepared.is_some() { self.reset_invitation(); }
        self.invite_error = None;
        self.reload(window, cx);
        cx.notify();
    }

    /// One command, then what the person reads, then everything read again.
    fn act(&mut self, command: Command, done: impl Into<String>, window: &mut Window, cx: &mut Context<Self>) {
        let done = done.into();
        let cancelled = matches!(&command, Command::CancelEmailInvitation { .. });
        in_background(self.backend.clone(), window, cx, move |backend| backend(command), move |this, answer, window, cx| {
            match answer {
                Ok(_) => {
                    this.toast(done, cx);
                    if cancelled { this.return_to_organisation(cx); }
                }
                Err(message) => this.toast(message, cx),
            }
            cx.emit(SharingEvent::Changed);
            this.reload(window, cx);
        });
    }

    fn copy(&mut self, text: String, done: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        in_background(self.backend.clone(), window, cx, move |backend| backend(Command::Copy { text }), move |this, copied, _, cx| {
            match copied {
                Ok(_) => this.toast(done, cx),
                Err(message) => this.toast(message, cx),
            }
        });
    }

    // ---- The proof before a member change --------------------------------------------------

    /// `askMemberChange()` then the change itself, once confirmed.
    fn ask(&mut self, title: String, detail: String, account_id: &str, pending: Pending, window: &mut Window, cx: &mut Context<Self>) {
        let Some(data) = &self.data else {
            return;
        };
        let request = ProofRequest {
            title,
            detail,
            needs_totp: pending.needs_totp,
            has_totp: data.status.account(account_id).is_some_and(|account| account.has_totp),
            biometric: data.status.biometric && data.status.account(account_id).is_some_and(|a| a.touch_id),
            biometric_label: data.status.biometric_label.clone(),
        };
        let dialog = cx.new(|cx| ProofDialog::new(request, window, cx));
        let watch = cx.subscribe_in(&dialog, window, |this, _, event: &ProofEvent, window, cx| {
            this.proof = None;
            window.focus(&this.focus, cx);
            match (event, this.pending.take()) {
                (ProofEvent::Confirmed(proof), Some(pending)) => this.run(pending, proof.clone(), window, cx),
                (_, Some(pending)) if matches!(pending.completion, Completion::NewInvitation) => {
                    this.return_to_organisation(cx);
                    this.reload(window, cx);
                }
                _ => this.reload(window, cx),
            }
            cx.notify();
        });
        self.proof = Some((dialog, watch));
        self.pending = Some(pending);
        cx.notify();
    }

    fn run(&mut self, pending: Pending, proof: Proof, window: &mut Window, cx: &mut Context<Self>) {
        let Pending { command, completion, .. } = pending;
        let mail = matches!(completion, Completion::NewInvitation | Completion::ReopenedInvitation);
        let shows_invitation = matches!(completion, Completion::CopyInvitation);
        // A failed proof for another invitation must never offer to retry the previous draft.
        if matches!(completion, Completion::ReopenedInvitation) && self.prepared.is_some() {
            self.reset_invitation();
            self.email.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        }
        if mail { self.composing = true; }
        in_background(
            self.backend.clone(),
            window,
            cx,
            move |backend| {
                let answer = backend(command(proof))?;
                if shows_invitation && let Some(payload) = answer["payload"].as_str() {
                    backend(Command::Copy { text: payload.to_string() })?;
                }
                Ok(answer)
            },
            move |this, outcome, window, cx| {
                if mail { this.composing = false; }
                match outcome {
                    Ok(answer) => match completion {
                        Completion::NewInvitation | Completion::ReopenedInvitation => {
                            match PreparedInvitation::from_answer(&answer) {
                                Ok(prepared) => {
                                    this.prepared = Some(prepared);
                                    this.select = None;
                                    this.present_prepared(true, window, cx);
                                }
                                Err(message) => this.invite_error = Some(message.into()),
                            }
                        }
                        Completion::Toast(done) => this.toast(done, cx),
                        Completion::CopyInvitation => {
                            this.invitation = answer["payload"].as_str().map(|payload| payload.to_string().into());
                            this.toast("Invitation copiée. Envoyez-la par message, e-mail ou AirDrop.", cx);
                        }
                    },
                    Err(message) if mail || shows_invitation => this.invite_error = Some(message.into()),
                    Err(message) => this.toast(message, cx),
                }
                cx.emit(SharingEvent::Changed);
                this.reload(window, cx);
            },
        );
    }

    #[cfg(test)]
    pub(crate) fn proof_dialog(&self) -> Option<Entity<ProofDialog>> {
        self.proof.as_ref().map(|(dialog, _)| dialog.clone())
    }

    // ---- Inviting --------------------------------------------------------------------------

    pub fn type_email(&mut self, address: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.email.update(cx, |state, cx| state.set_value(address.to_string(), window, cx));
    }

    #[cfg(test)]
    pub(crate) fn shown_invite_error(&self) -> Option<SharedString> {
        self.invite_error.clone()
    }

    /// Open a draft after preparation. Sending remains a separate action in the mail client.
    pub fn invite_by_email(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.composing || self.proof.is_some() || self.prepared.is_some() { return; }
        self.invite_error = None;
        cx.notify();
        let address = self.email.read(cx).value().trim().to_string();
        if !is_valid_email(&address) {
            self.invite_error = Some("Saisissez l'adresse e-mail de la personne à inviter.".into());
            self.email.update(cx, |state, cx| state.focus(window, cx));
            return;
        }
        let Some(data) = &self.data else {
            return;
        };
        let organisation = self.mode == Mode::Organisation;
        let all_vaults = organisation && matches!(self.target, InviteTarget::AllVaults(_));
        let vault = if self.role == "coowner" {
            if !all_vaults || !self.offered_roles().contains(&"coowner") { return; }
            invited_vault(&data.vaults, &self.target).cloned()
        } else if organisation && let InviteTarget::AllVaults(account) = &self.target {
            let Some(anchor) = crate::share_data::shared_invitation_anchor(&data.vaults, &data.all_members, account, &address) else {
                self.invite_error = Some("Aucun nouveau coffre à partager avec cette adresse. Vérifiez les accès dans Personnes de vos coffres.".into());
                return;
            };
            Some(anchor.clone())
        } else if organisation { invited_vault(&data.vaults, &self.target).cloned() } else { self.vault().cloned() };
        if vault.is_none() && (!organisation || self.target != InviteTarget::AppOnly) {
            self.invite_error = Some("Choisissez à nouveau le coffre à partager.".into());
            return;
        }
        let Some(inviter) = data.status.invitation_sender(vault.as_ref(), &data.vaults) else {
            self.invite_error = Some("Ajoutez votre adresse e-mail dans Réglages > Mon compte avant d'inviter.".into());
            return;
        };
        let Some(vault) = vault else {
            // Only the app: a message to send, with no vault and so no proof.
            let text = inviter.localized_email(crate::language::code(), None);
            self.prepared = Some(PreparedInvitation {
                email: address, subject: text.subject, body: text.body,
                detail: "Application uniquement · Aucun coffre partagé".into(), file: None,
            });
            return self.present_prepared(true, window, cx);
        };
        let scope = match (all_vaults, self.role.as_str()) {
            (true, "manager" | "coowner") => tr("Current and future shared vaults").to_owned(),
            (true, _) => tr("Existing shared vaults only").to_owned(),
            _ => format!("{} « {} »", tr("Vault"), vault.name),
        };
        let mut detail = format!(
            "{address} · {scope} · {}. {} {}",
            tr(role_label(&self.role)),
            tr("The invitation expires seven days after creation."),
            tr("You can send the invitation using a draft or attach it yourself."),
        );
        if self.role == "coowner" {
            detail.push(' ');
            detail.push_str(tr("Each owner uses their own 2FA. Once approved, this owner cannot be removed or have their access reduced."));
        }
        let text = inviter.localized_email(crate::language::code(), Some((&vault.name, all_vaults, &self.role)));
        let (vault_id, role) = (vault.id.clone(), self.role.clone());
        let pending = Pending {
            command: Box::new(move |proof| Command::CreateEmailInvitation {
                prepare_only: true,
                vault_id,
                retry_token: None,
                email: address,
                role,
                subject: text.subject,
                body: text.body,
                all_vaults,
                totp_code: proof.totp_code,
                current_password: proof.current_password,
            }),
            completion: Completion::NewInvitation,
            needs_totp: true,
        };
        self.ask(tr("Prepare invitation").into(), detail, &vault.account_id, pending, window, cx);
    }

    pub(crate) fn reopen_mail(&mut self, invite: &SentInvitation, window: &mut Window, cx: &mut Context<Self>) {
        if self.composing || self.saving_invitation || self.proof.is_some() { return; }
        let Some(data) = self.data.as_ref() else { return };
        let Some(vault) = data.vaults.iter().find(|v| v.id == invite.vault_id) else { return };
        let account = vault.account_id.clone();
        let Some(inviter) = data.status.invitation_sender(Some(vault), &data.vaults) else {
            self.invite_error = Some("Ajoutez votre adresse e-mail dans Réglages > Mon compte avant d'inviter.".into());
            return;
        };
        let text = inviter.localized_email(crate::language::code(), Some((&vault.name, invite.full_access, &invite.role)));
        let detail = format!("{} · {} {}", invite.email, tr("The invitation expiry date stays the same."), tr("You can send the invitation using a draft or attach it yourself."));
        let invite = invite.clone();
        self.invite_error = None;
        let pending = Pending {
            command: Box::new(move |proof| Command::CreateEmailInvitation {
                prepare_only: true,
                vault_id: invite.vault_id,
                retry_token: Some(invite.token),
                email: invite.email,
                role: invite.role,
                subject: text.subject,
                body: text.body,
                all_vaults: invite.full_access,
                totp_code: proof.totp_code,
                current_password: proof.current_password,
            }),
            completion: Completion::ReopenedInvitation,
            needs_totp: true,
        };
        self.ask(tr("Reopen invitation").into(), detail, &account, pending, window, cx);
    }

    /// "Préparer l'invitation": for someone who already has LocalVault and sent their card.
    fn prepare_invitation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.invite_error = None;
        let Some(vault) = self.vault().cloned() else {
            return;
        };
        let label = self.email.read(cx).value().trim().to_string();
        let card = self.incoming_card.read(cx).value().trim().to_string();
        let detail = format!("Inviter {} dans « {} ».", if label.is_empty() { "cette personne" } else { &label }, vault.name);
        let (vault_id, role) = (vault.id.clone(), self.role.clone());
        let pending = Pending {
            command: Box::new(move |proof| Command::ShareInvite {
                vault_id,
                card,
                label,
                role,
                totp_code: proof.totp_code,
                current_password: proof.current_password,
            }),
            completion: Completion::CopyInvitation,
            needs_totp: true,
        };
        self.ask("Confirmer l'invitation".into(), detail, &vault.account_id, pending, window, cx);
    }

    fn accept_invitation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.accept_error = None;
        let payload = self.received.read(cx).value().trim().to_string();
        in_background(
            self.backend.clone(),
            window,
            cx,
            move |backend| backend(Command::AcceptShare { account_id: None, payload }),
            |this, accepted, window, cx| match accepted {
                Ok(_) => {
                    this.received.update(cx, |state, cx| state.set_value(String::new(), window, cx));
                    this.toast("Invitation acceptée et synchronisation lancée.", cx);
                    cx.emit(SharingEvent::Changed);
                    this.reload(window, cx);
                }
                Err(message) => this.accept_error = Some(message.into()),
            },
        );
    }

    fn create_first_vault(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.quick_name.read(cx).value().trim().to_string();
        if name.is_empty() {
            return;
        }
        in_background(
            self.backend.clone(),
            window,
            cx,
            move |backend| backend(Command::CreateVault { account_id: None, name, kind: "shared".into() }),
            |this, created, window, cx| {
                match created {
                    Ok(created) => {
                        this.vault_id = created["id"].as_str().unwrap_or_default().to_string();
                        this.quick_name.update(cx, |state, cx| state.set_value(String::new(), window, cx));
                        this.toast("Coffre créé.", cx);
                    }
                    Err(message) => this.toast(message, cx),
                }
                cx.emit(SharingEvent::Changed);
                this.reload(window, cx);
            },
        );
    }

    fn show_card(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        in_background(self.backend.clone(), window, cx, |backend| backend(Command::IdentityCard { account_id: None }), |this, card, _, cx| match card {
            Ok(card) => {
                let (payload, svg) = (card["payload"].as_str().unwrap_or_default(), card["svg"].as_str().unwrap_or_default());
                this.card = Some((payload.to_string().into(), svg_picture(svg)));
            }
            Err(message) => this.toast(message, cx),
        });
    }

    // ---- Members ---------------------------------------------------------------------------

    /// A change to one member of the page's vault, once the person proved who they are.
    fn change_member(&mut self, title: &str, detail: String, command: impl FnOnce(Proof) -> Command + Send + 'static, done: impl Into<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.select = None;
        let Some(account) = self.vault().map(|vault| vault.account_id.clone()) else {
            return;
        };
        self.ask(title.to_string(), detail, &account, Pending::new(command, done), window, cx);
    }

    fn set_role(&mut self, member: &Member, role: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(vault) = self.vault().cloned() else {
            return;
        };
        if role == member.role {
            self.select = None;
            cx.notify();
            return;
        }
        let detail = format!("{} passe à « {} » dans « {} ».", member_name(member), role_label(&role), vault.name);
        let (vault_id, ed25519) = (vault.id, member.ed25519.clone());
        self.change_member(
            "Changer le rôle",
            detail,
            move |proof| Command::SetMemberRole { vault_id, ed25519, role, totp_code: proof.totp_code, current_password: proof.current_password },
            "Rôle modifié.",
            window,
            cx,
        );
    }

    /// "Retirer l'accès" of someone, or "Retirer cet appareil" for another device of the owner.
    fn revoke(&mut self, member: &Member, device: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(vault) = self.vault().cloned() else {
            return;
        };
        let detail = format!("{} ne recevra plus rien de « {} » et la clé du coffre sera renouvelée.", member_name(member), vault.name);
        let (vault_id, ed25519) = (vault.id, member.ed25519.clone());
        self.change_member(
            if device { "Retirer cet appareil" } else { "Retirer l'accès" },
            detail,
            move |proof| Command::RevokeMember { vault_id, ed25519, totp_code: proof.totp_code, current_password: proof.current_password },
            if device {
                "Appareil retiré et clé du coffre renouvelée."
            } else {
                "Accès retiré et clé du coffre renouvelée. Synchronisation de la révocation en cours."
            },
            window,
            cx,
        );
    }

    fn offer_transfer(&mut self, member: &Member, window: &mut Window, cx: &mut Context<Self>) {
        let Some(vault) = self.vault().cloned() else {
            return;
        };
        let detail = format!(
            "{} deviendra propriétaire de « {} » après son accord, puis vos appareils sortiront du coffre 24 heures après cette demande. Vous pourrez annuler d'ici là.",
            member_name(member),
            vault.name
        );
        let (vault_id, ed25519) = (vault.id, member.ed25519.clone());
        self.change_member(
            "Transférer le coffre",
            detail,
            move |proof| Command::OfferVaultTransfer { vault_id, ed25519, totp_code: proof.totp_code, current_password: proof.current_password },
            "Transfert proposé. Il attend l'accord de la personne.",
            window,
            cx,
        );
    }

    fn let_in(&mut self, invite: &SentInvitation, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.data.as_ref().and_then(|d| d.vaults.iter().find(|v| v.id == invite.vault_id)).cloned();
        let (Some(vault), Some(request)) = (target, invite.requested.clone()) else {
            return;
        };
        let done = if invite.full_access {
            format!("Accès accordé à {}. {}", invite.email, crate::share_data::invitation_gives(invite))
        } else {
            format!("{} a maintenant accès à « {} ».", invite.email, vault.name)
        };
        let (vault_id, token) = (vault.id.clone(), invite.token.clone());
        let pending = Pending::new(
            move |proof| Command::AcceptEmailInvitation { vault_id, token, totp_code: proof.totp_code, current_password: proof.current_password },
            done,
        );
        self.ask(format!("Laisser entrer {}", invite.email), let_in_detail(invite, &request, &vault.name),
            &vault.account_id, pending, window, cx);
    }

    fn accept_transfer(&mut self, transfer: &Transfer, window: &mut Window, cx: &mut Context<Self>) {
        let (vault_id, transfer_id) = (transfer.vault_id.clone(), transfer.transfer_id.clone());
        let mut pending = Pending::new(
            move |proof| Command::AnswerVaultTransfer { vault_id, transfer_id, accept: true, current_password: proof.current_password },
            "Transfert accepté.",
        );
        pending.needs_totp = false;
        let detail = format!("Vous deviendrez responsable de « {} » et de ses membres.", transfer.vault_name);
        self.ask("Accepter le coffre".into(), detail, &transfer.account_id, pending, window, cx);
    }

    // ---- Access of a vault -----------------------------------------------------------------

    /// `saveAccess()`: the apps the vault opens in and what agents may do, with one of them changed.
    fn save_access(&mut self, change: impl FnOnce(&mut crate::share_data::Access), window: &mut Window, cx: &mut Context<Self>) {
        let Some(vault) = self.vault().cloned() else {
            return;
        };
        let mut access = vault.access;
        change(&mut access);
        let command = Command::SetVaultAccess {
            vault_id: vault.id,
            desktop: access.desktop,
            mobile: access.mobile,
            browser: access.browser,
            cli: access.cli,
            agents: access.agents,
        };
        self.act(command, "Accès du coffre mis à jour.", window, cx);
    }

    // ---- Drawing ---------------------------------------------------------------------------

    fn close_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        button("page-close", "Fermer", ButtonTone::Secondary, true).on_click(cx.listener(|_, _, _, cx| cx.emit(SharingEvent::Close)))
    }

    fn transfers_card(&self, data: &Loaded, cx: &mut Context<Self>) -> Option<Div> {
        if data.transfers.is_empty() {
            return None;
        }
        let mut card = section_card().child(card_title("Transferts de coffre en cours"));
        for (index, transfer) in data.transfers.iter().enumerate() {
            let mut actions = actions_row().flex_none();
            if transfer.direction == "incoming" && transfer.state == "offered" {
                let (accepted, declined) = (transfer.clone(), transfer.clone());
                actions = actions
                    .child(
                        button(("transfer-accept", index), "Accepter", ButtonTone::Primary, true)
                            .on_click(cx.listener(move |this, _, window, cx| this.accept_transfer(&accepted, window, cx))),
                    )
                    .child(button(("transfer-decline", index), "Refuser", ButtonTone::Ghost, true).on_click(cx.listener(move |this, _, window, cx| {
                        let command = Command::AnswerVaultTransfer {
                            vault_id: declined.vault_id.clone(),
                            transfer_id: declined.transfer_id.clone(),
                            accept: false,
                            current_password: None,
                        };
                        this.act(command, "Transfert refusé.", window, cx);
                    })));
            }
            if transfer.direction == "outgoing" {
                let cancelled = transfer.clone();
                actions = actions.child(button(("transfer-cancel", index), "Annuler le transfert", ButtonTone::Danger, true).on_click(cx.listener(
                    move |this, _, window, cx| {
                        let command = Command::CancelVaultTransfer { vault_id: cancelled.vault_id.clone(), transfer_id: cancelled.transfer_id.clone() };
                        this.act(command, "Transfert annulé.", window, cx);
                    },
                )));
            }
            card = card.child(
                member_row(index == 0)
                    .child(div().flex_1().min_w_0().text_size(px(13.5)).child(transfer_text(transfer, &local_moment(transfer.due_at))))
                    .child(actions),
            );
        }
        Some(card)
    }

    fn my_card(&self, cx: &mut Context<Self>) -> Div {
        let mut actions = actions_row().child(
            button("card-show", "Afficher ma carte", ButtonTone::Secondary, false).on_click(cx.listener(|this, _, window, cx| this.show_card(window, cx))),
        );
        if let Some((payload, _)) = &self.card {
            let payload = payload.to_string();
            actions = actions.child(
                button("card-copy", "Copier ma carte", ButtonTone::Primary, false)
                    .on_click(cx.listener(move |this, _, window, cx| this.copy(payload.clone(), "Carte copiée.", window, cx))),
            );
        }
        section_card()
            .child(card_title("1. Ma carte d'identité"))
            .child(description("À envoyer à la personne qui vous partage un coffre. Elle ne contient aucun secret."))
            .child(actions)
            .when_some(self.card.as_ref(), |card, (payload, code)| card.child(qr_box(code, 200.).self_start()).child(read_only_text(payload.clone())))
    }

    fn role_buttons(&self, cx: &mut Context<Self>) -> Div {
        let mut roles = segmented().self_start().flex_wrap();
        for (index, role) in self.offered_roles().iter().enumerate() {
            roles = roles.child(segment(("invite-role", index), tr(role_label(role)), self.role == *role).on_click(cx.listener(move |this, _, _, cx| {
                this.role = role.to_string();
                cx.notify();
            })));
        }
        roles
    }

    #[cfg(test)]
    pub(crate) fn prepared_summary(&self) -> Option<(&str, &str)> {
        self.prepared.as_ref().map(|p| (p.email.as_str(), p.detail.as_str()))
    }

    pub(crate) fn present_prepared(&mut self, mail: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.composing || self.saving_invitation || self.proof.is_some() { return; }
        let Some(command) = self.prepared.as_ref().and_then(|invite| invite.action(mail)) else { return };
        let app_only = matches!(&command, Command::ComposeAppInvitation { .. });
        self.composing = true;
        self.invite_error = None;
        self.delivery_note = None;
        cx.notify();
        in_background(self.backend.clone(), window, cx, move |backend| backend(command), move |this, result, _, _| {
            this.composing = false;
            let Some(prepared) = this.prepared.as_mut() else { return };
            // A slow mail client must not replace the outcome of a manual save.
            if this.saving_invitation || this.delivery_note.is_some() || this.invite_error.is_some() { return; }
            match result {
                Err(message) => this.invite_error = Some(message.into()),
                Ok(answer) if !mail => {
                    if let Some(file) = &mut prepared.file && let Some(name) = answer["file_name"].as_str() {
                        file.name = name.to_owned();
                    }
                    this.delivery_note = Some(tr("File shown. Send it privately to the invited person.").into());
                }
                Ok(_) if app_only => this.delivery_note = Some("Vérifiez le brouillon dans votre messagerie avant de l’envoyer.".into()),
                Ok(answer) if answer["composed"] == true => this.delivery_note = Some(invitation_sent_toast(&answer).into()),
                Ok(answer) => this.invite_error = Some(invitation_sent_toast(&answer).into()),
            }
        });
    }

    pub(crate) fn copy_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(invite) = &self.prepared else { return };
        let body = match &invite.file {
            Some(file) => invite.body.replace("{file}", &file.name),
            None => invite.body.clone(),
        };
        self.copy(body, "Message copié.", window, cx);
    }

    pub(crate) fn save_invitation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving_invitation || self.proof.is_some() { return; }
        let Some(file) = self.prepared.as_ref().and_then(|invite| invite.file.as_ref()) else { return };
        let token = file.token.clone();
        let command = Command::SavePreparedInvitation {
            contents: file.contents.clone(),
            title: tr("Save invitation…").into(),
        };
        self.saving_invitation = true;
        cx.notify();
        in_background(self.backend.clone(), window, cx, move |backend| backend(command), move |this, outcome, _, _| {
            this.saving_invitation = false;
            let Some(file) = this.prepared.as_mut().and_then(|invite| invite.file.as_mut()) else { return };
            if file.token != token { return; }
            if matches!(&outcome, Ok(answer) if answer["cancelled"] == true) { return; }
            this.delivery_note = None;
            match outcome {
                Ok(answer) if answer["exists"] == true => {
                    this.invite_error = Some(tr("This file already exists. Choose a different name.").into());
                }
                response => {
                    if let Ok(answer) = response && let Some(name) = answer["file_name"].as_str() {
                        file.name = name.to_owned();
                        this.invite_error = None;
                        this.delivery_note = Some(tr("Invitation saved. Attach the file to your email and send it to the address above.").into());
                    } else {
                        this.invite_error = Some(tr("Could not save the invitation. Check the pending invitation and choose a writable folder.").into());
                    }
                }
            }
        });
    }

    fn reset_invitation(&mut self) {
        self.prepared = None;
        self.invite_error = None;
        self.delivery_note = None;
        self.target = InviteTarget::AppOnly;
        self.role = "editor".into();
    }

    pub(crate) fn invite_another(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.composing || self.saving_invitation { return; }
        self.reset_invitation();
        self.email.update(cx, |state, cx| {
            state.set_value(String::new(), window, cx);
            state.focus(window, cx);
        });
        cx.notify();
    }

    fn prepared_card(&self, prepared: &PreparedInvitation, cx: &mut Context<Self>) -> Div {
        let green = 0x22a65a;
        let has_file = prepared.file.is_some();
        let badge = div().size(px(34.)).flex_none().rounded_full().flex().items_center().justify_center()
            .bg(rgba_hex(green, 0.13)).child(icon(paths::CHECK, 20., green));
        let header = div().flex().items_center().gap(px(12.)).child(badge)
            .child(div().flex().flex_col().gap(px(3.)).min_w_0()
                .child(card_title(tr("Invitation ready")))
                .child(div().text_size(px(14.)).child(prepared.email.clone())));
        let actions = actions_row()
            .when(has_file && !self.saving_invitation, |row| row.child(
                button("invite-save-file", tr("Save invitation…"), ButtonTone::Primary, true)
                    .on_click(cx.listener(|this, _, window, cx| this.save_invitation(window, cx))),
            ))
            .child(button("invite-copy-email", tr("Copy address"), ButtonTone::Secondary, true)
                .on_click(cx.listener(|this, _, window, cx| {
                    if let Some(invite) = &this.prepared { this.copy(invite.email.clone(), "Adresse copiée.", window, cx); }
                })))
            .child(button("invite-copy-subject", tr("Copy subject"), ButtonTone::Secondary, true)
                .on_click(cx.listener(|this, _, window, cx| {
                    if let Some(invite) = &this.prepared { this.copy(invite.subject.clone(), "Objet copié.", window, cx); }
                })))
            .child(button("invite-copy-body", tr("Copy message"), ButtonTone::Secondary, true)
                .on_click(cx.listener(|this, _, window, cx| this.copy_message(window, cx))))
            .when(has_file && !self.composing && !self.saving_invitation, |row| row.child(
                button("invite-show-file", tr("Show file"), ButtonTone::Secondary, true)
                    .on_click(cx.listener(|this, _, window, cx| this.present_prepared(false, window, cx))),
            ));
        let card = if self.mode == Mode::Organisation { Self::organisation_card() } else { section_card() };
        card.child(header)
            .child(description(prepared.detail.clone()))
            .when(self.composing, |card| card.child(note("Ouverture en cours…")))
            .when_some(self.delivery_note.clone(), |card, message| card.child(note(message)))
            .when_some(self.invite_error.clone(), |card, message| card.child(problem(message)))
            .child(note(if has_file {
                tr("If no draft opens, save the invitation and attach it to a new email. You can copy the address, subject and message below.")
            } else {
                tr("If no draft opens, copy these details into a new email.")
            }))
            .child(actions)
            .when(!self.composing && !self.saving_invitation, |card| card.child(actions_row()
                .when(self.invite_error.is_some(), |row| row.child(
                    button("invite-retry", tr("Try opening draft again"), ButtonTone::Secondary, true)
                        .on_click(cx.listener(|this, _, window, cx| this.present_prepared(true, window, cx))),
                ))
                .child(button("invite-next", tr("Invite someone else"), ButtonTone::Ghost, true)
                    .on_click(cx.listener(|this, _, window, cx| this.invite_another(window, cx))))))
    }

    /// "Inviter une personne": on the page of a vault (`embedded`) the vault is not asked.
    fn invite_card(&self, data: &Loaded, embedded: bool, cx: &mut Context<Self>) -> Div {
        if let Some(prepared) = &self.prepared {
            return self.prepared_card(prepared, cx);
        }
        let mut card = section_card()
            .child(card_title(if embedded { "Inviter une personne" } else { "2. Inviter une personne sur un coffre" }))
            .child(description(if embedded {
                tr("Enter the email address and choose the access level.")
            } else {
                tr("Choose a vault, an email address and an access level.")
            }));
        let shareable: Vec<&VaultInfo> = data.vaults.iter().filter(|vault| !vault.personal).collect();
        if shareable.is_empty() {
            return card
                .child(note("Vous n'avez pas encore de coffre à partager. Créez-en un maintenant pour y copier des mots de passe depuis votre coffre Personnel."))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(input_box("quick-vault-name", &self.quick_name, false).flex_1().min_w_0())
                        .child(
                            button("quick-vault-create", "Créer un coffre", ButtonTone::Primary, true)
                                .on_click(cx.listener(|this, _, window, cx| this.create_first_vault(window, cx))),
                        ),
                );
        }
        if !embedded {
            let several = several_accounts(&data.vaults);
            let open = self.select == Some(Select::Vault);
            let shown = self.vault().map(|vault| vault_label(vault, several)).unwrap_or_default();
            card = card.child(select_face("share-vault", shown, open).on_click(cx.listener(|this, _, _, cx| {
                this.select = if this.select == Some(Select::Vault) { None } else { Some(Select::Vault) };
                cx.notify();
            })));
            if open {
                let mut list = select_list();
                for (index, vault) in shareable.iter().enumerate() {
                    let id = vault.id.clone();
                    list = list.child(select_option(("share-vault-option", index), vault_label(vault, several), vault.id == self.vault_id).on_click(
                        cx.listener(move |this, _, window, cx| this.switch_to(Mode::Share, Some(id.clone()), window, cx)),
                    ));
                }
                card = card.child(list);
            }
        }
        if !data.members.can_manage {
            return card.child(note(
                "Seuls le propriétaire et les administrateurs de ce coffre peuvent inviter, retirer ou changer le rôle d'une personne.",
            ));
        }
        card = card
            .child(input_box("invite-email", &self.email, false))
            .child(self.role_buttons(cx))
            .child(actions_row().child(
                button("invite-mail", if self.composing { "Préparation…" } else { "Préparer l’invitation" }, ButtonTone::Primary, false).on_click(cx.listener(|this, _, window, cx| this.invite_by_email(window, cx))),
            ))
            .when_some(self.invite_error.clone(), |card, message| card.child(problem(message)))
            .child(
                div()
                    .id("card-way")
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(secondary_color()))
                    .child(if self.card_way { "▾ Inviter avec la carte d'identité de la personne" } else { "▸ Inviter avec la carte d'identité de la personne" })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.card_way = !this.card_way;
                        cx.notify();
                    })),
            );
        if self.card_way {
            let mut actions = actions_row().child(
                button("invite-prepare", "Préparer l'invitation", ButtonTone::Secondary, false)
                    .on_click(cx.listener(|this, _, window, cx| this.prepare_invitation(window, cx))),
            );
            if let Some(invitation) = &self.invitation {
                let invitation = invitation.to_string();
                actions = actions.child(
                    button("invite-copy", "Copier l'invitation", ButtonTone::Secondary, false)
                        .on_click(cx.listener(move |this, _, window, cx| this.copy(invitation.clone(), "Invitation copiée.", window, cx))),
                );
            }
            card = card
                .child(description(
                    "Si elle a déjà LocalVault, collez la carte qu'elle vous a envoyée : l'invitation à lui renvoyer est copiée aussitôt.",
                ))
                .child(area_box(&self.incoming_card, true))
                .child(actions)
                .when_some(self.invitation.clone(), |card, invitation| card.child(read_only_text(invitation)));
        }
        card
    }

    fn accept_card(&self, data: &Loaded, cx: &mut Context<Self>) -> Div {
        let mut card = section_card()
            .child(card_title("3. Accepter une invitation reçue"))
            .child(description(
                "Les éléments (mots de passe, 2FA, notes) se synchronisent automatiquement en chiffré de bout en bout, en Wi-Fi ou à distance.",
            ))
            .child(area_box(&self.received, true))
            .when_some(self.accept_error.clone(), |card, message| card.child(problem(message)))
            .child(actions_row().child(
                button("accept-invitation", "Accepter l'invitation", ButtonTone::Primary, false)
                    .on_click(cx.listener(|this, _, window, cx| this.accept_invitation(window, cx))),
            ));
        for (index, joined) in data.joined.iter().enumerate() {
            let (vault_id, name) = (joined.vault_id.clone(), joined.vault_name.clone());
            card = card.child(note(joined_text(joined))).child(actions_row().child(
                button(("give-up", index), "Abandonner", ButtonTone::Secondary, true).on_click(cx.listener(move |this, _, window, cx| {
                    let done = format!("Vous ne demandez plus à rejoindre « {name} ».");
                    this.act(Command::GiveUpInvitation { vault_id: vault_id.clone() }, done, window, cx);
                })),
            ));
        }
        card
    }

    fn members_card(&self, data: &Loaded, cx: &mut Context<Self>) -> Div {
        let mut card = section_card().child(card_title("Membres, rôles et transfert"));
        if data.members.protected {
            card = card.child(description(
                "Personne ne peut retirer un propriétaire ni réduire ses droits. Les propriétaires gèrent les administrateurs et les membres. Les administrateurs gèrent uniquement les membres. Chaque propriétaire utilise son propre 2FA.",
            ));
        }
        let Some(vault) = self.vault() else {
            return card.child(description("Aucun coffre sélectionné."));
        };
        let members = visible_members(&data.members);
        if members.is_empty() {
            card = card.child(description("Aucun membre invité."));
        }
        let mut list = div().flex().flex_col();
        for (index, member) in members.into_iter().enumerate() {
            let mut row = member_row(index == 0).child(member_info(member_name(member), [role_label(&member.role).into()]));
            let mut unfolded = None;
            match member_actions(&data.members, vault.is_owner(), member) {
                MemberActions::None => {}
                MemberActions::DropDevice => {
                    let dropped = member.clone();
                    row = row.child(
                        button(("member-drop", index), "Retirer cet appareil", ButtonTone::Danger, true)
                            .on_click(cx.listener(move |this, _, window, cx| this.revoke(&dropped, true, window, cx))),
                    );
                }
                MemberActions::Manage { roles, transfer } => {
                    let select = Select::Role(member.ed25519.clone());
                    let open = self.select.as_ref() == Some(&select);
                    let toggled = select.clone();
                    row = row.child(select_face(("member-role", index), role_label(&member.role), open).w(px(170.)).flex_none().on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.select = if this.select.as_ref() == Some(&toggled) { None } else { Some(toggled.clone()) };
                            cx.notify();
                        },
                    )));
                    let removed = member.clone();
                    row = row.child(
                        button(("member-remove", index), "Retirer l'accès", ButtonTone::Danger, true)
                            .on_click(cx.listener(move |this, _, window, cx| this.revoke(&removed, false, window, cx))),
                    );
                    if transfer && data.status.organization(&vault.account_id) {
                        let heir = member.clone();
                        row = row.child(
                            button(("member-transfer", index), "Transférer le coffre", ButtonTone::Secondary, true)
                                .on_click(cx.listener(move |this, _, window, cx| this.offer_transfer(&heir, window, cx))),
                        );
                    }
                    if open {
                        let mut options = select_list().mb(px(8.));
                        for (choice, role) in roles.into_iter().enumerate() {
                            if !data.status.organization(&vault.account_id) && !invitation_roles(false).contains(&role.as_str()) {
                                continue;
                            }
                            let changed = member.clone();
                            let chosen = role == member.role;
                            options = options.child(select_option(("member-role-option", index * 8 + choice), role_label(&role), chosen).on_click(
                                cx.listener(move |this, _, window, cx| this.set_role(&changed, role.clone(), window, cx)),
                            ));
                        }
                        unfolded = Some(options);
                    }
                }
            }
            list = list.child(row).children(unfolded);
        }
        card = card.child(list);

        // The invitations sent by e-mail for this vault: who opened one waits for an answer.
        let sent: Vec<&SentInvitation> =
            if data.members.can_manage { data.invitations.iter().filter(|invite| !invite.full_access && invite.vault_id == vault.id).collect() } else { Vec::new() };
        self.pending_rows(card, sent, data, cx)
    }

    fn pending_rows(&self, mut card: Div, sent: Vec<&SentInvitation>, data: &Loaded, cx: &mut Context<Self>) -> Div {
        if !sent.is_empty() {
            let mut invitations = div()
                .mt(px(1.))
                .pt(px(12.))
                .border_t_1()
                .border_color(neutral_tint(BORDER_ALPHA))
                .flex()
                .flex_col()
                .child(div().mb(px(4.)).text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(secondary_color())).child(tr("Pending invitations")));
            for (index, invite) in sent.into_iter().enumerate() {
                let mut line = sent_invitation_line(invite, &local_day(invite.expires_unix));
                if !invite.full_access && self.mode == Mode::Organisation
                    && let Some(v) = data.vaults.iter().find(|v| v.id == invite.vault_id) {
                    line = format!("{} · {line}", v.name);
                }
                let mut row = member_row(index == 0).child(member_info(invite.email.clone(), [line.into()]));
                if invite.requested.is_some() {
                    let let_in = invite.clone();
                    row = row.child(
                        button(("invite-accept", index), "Accepter", ButtonTone::Primary, true)
                            .on_click(cx.listener(move |this, _, window, cx| this.let_in(&let_in, window, cx))),
                    );
                } else if data.vaults.iter().any(|v| v.id == invite.vault_id && v.can_manage) {
                    let reopen = invite.clone();
                    row = row.child(button(("invite-reopen", index), "Rouvrir", ButtonTone::Secondary, true)
                        .on_click(cx.listener(move |this, _, window, cx| this.reopen_mail(&reopen, window, cx))));
                }
                let (vault_id, token, asked) = (invite.vault_id.clone(), invite.token.clone(), invite.requested.is_some());
                row = row.child(button(("invite-drop", index), if asked { "Refuser" } else { "Annuler" }, ButtonTone::Ghost, true).on_click(cx.listener(
                    move |this, _, window, cx| {
                        let done = if asked { "Demande refusée : l'invitation n'est plus valable." } else { "Invitation annulée." };
                        this.act(Command::CancelEmailInvitation { vault_id: vault_id.clone(), token: token.clone() }, done, window, cx);
                    },
                )));
                invitations = invitations.child(row);
            }
            card = card.child(invitations);
        }
        card
    }

    fn vault_head(&self, vault: &VaultInfo, cx: &mut Context<Self>) -> Div {
        let shown = vault.id.clone();
        let mut actions = actions_row().flex_none();
        if vault.can_manage {
            let edited = vault.clone();
            actions = actions.child(
                button("vault-edit", "Modifier", ButtonTone::Secondary, true)
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(SharingEvent::EditVault(edited.clone())))),
            );
        }
        actions = actions
            .child(
                button("vault-items", "Afficher les éléments", ButtonTone::Secondary, true)
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(SharingEvent::ShowVault(shown.clone())))),
            )
            .child(self.close_button(cx));
        let about = if !vault.description.is_empty() {
            vault.description.clone()
        } else if vault.personal {
            "Votre coffre privé.".to_string()
        } else {
            "Aucune description.".to_string()
        };
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(16.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .when_some(self.pictures.get(&vault.id).cloned().flatten(), |head, picture| head.child(img(picture).size(px(56.)).flex_none()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_size(px(22.)).font_weight(FontWeight::BOLD).line_height(relative(1.2)).truncate().child(vault.name.clone()))
                            .child(div().mt(px(2.)).text_size(px(13.)).text_color(rgb(secondary_color())).child(about)),
                    ),
            )
            .child(actions)
    }

    fn tabs(&self, tab: Tab, cx: &mut Context<Self>) -> Div {
        let mut tabs = segmented().self_start();
        for (index, (key, label)) in [(Tab::People, "Personnes"), (Tab::Integrations, "Intégrations"), (Tab::Apps, "Accès à l'application")].into_iter().enumerate() {
            tabs = tabs.child(
                segment(("vault-tab", index), label, tab == key).on_click(cx.listener(move |this, _, window, cx| this.switch_to(Mode::Vault(key), None, window, cx))),
            );
        }
        tabs
    }

    fn manager_note() -> Div {
        note("Seule une personne qui gère ce coffre peut changer ces réglages.")
    }

    fn integrations(&self, data: &Loaded, vault: &VaultInfo, cx: &mut Context<Self>) -> Vec<Div> {
        let mut choices = segmented().self_start();
        for (index, (value, label)) in [("none", "Aucun accès"), ("read", "Lecture seule"), ("write", "Lecture et écriture")].into_iter().enumerate() {
            let chosen = vault.access.agents == value;
            let choice = segment(("agents", index), label, chosen);
            choices = choices.child(if vault.can_manage && !chosen {
                choice.on_click(cx.listener(move |this, _, window, cx| this.save_access(|access| access.agents = value.to_string(), window, cx)))
            } else {
                choice.when(!vault.can_manage, |choice| choice.opacity(0.55))
            });
        }
        let mut cards = vec![
            section_card()
                .child(card_title("Agents IA"))
                .child(description("Ce que les agents IA (Claude, Cursor, ChatGPT…) peuvent faire dans ce coffre, pour tous ses membres."))
                .child(choices)
                .when(!data.status.mcp_enabled, |card| {
                    card.child(note(
                        "Les agents IA sont désactivés sur cet ordinateur : aucun agent ne voit ce coffre pour l'instant. Activez-les dans la section Développeur de la barre latérale.",
                    ))
                })
                .when(!vault.can_manage, |card| card.child(Self::manager_note())),
        ];
        if !vault.personal && vault.access.agents != "none" {
            let open = data.status.agent_open_vaults.contains(&vault.id);
            let (vault_id, name) = (vault.id.clone(), vault.name.clone());
            cards.push(
                section_card().child(
                    switch_row(
                        "agents-open",
                        "Lisible par les agents même quand LocalVault est verrouillé",
                        "Sur cet ordinateur seulement. Les agents peuvent lire ce coffre (identifiants, mots de passe, codes 2FA) sans que vous le déverrouilliez ; vos autres coffres restent fermés. Pour modifier, il faut toujours déverrouiller. Chaque lecture est inscrite dans l'activité. Réservez-le aux comptes que vos agents doivent utiliser.",
                        open,
                        true,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let done = if open {
                            format!("« {name} » se ferme aux agents avec le reste de LocalVault.")
                        } else {
                            format!("« {name} » reste lisible par les agents quand LocalVault est verrouillé.")
                        };
                        this.act(Command::SetAgentOpenVault { vault_id: vault_id.clone(), open: !open }, done, window, cx);
                    })),
                ),
            );
        }
        cards
    }

    fn apps(&self, vault: &VaultInfo, cx: &mut Context<Self>) -> Div {
        let mut card = section_card().child(card_title("Accès à l'application")).child(description(
            "Choisissez dans quelles apps LocalVault ce coffre s'ouvre, pour tous ses membres. Les changements s'appliquent sur leurs appareils à la prochaine synchronisation.",
        ));
        let rows: [(&'static str, &str, &str, bool); 4] = [
            ("desktop", "App de bureau", "Mac, Windows et Linux. Les personnes qui gèrent le coffre gardent toujours l'accès dans cette app.", vault.access.desktop),
            ("mobile", "App mobile", "iPhone, iPad et Android, avec le remplissage automatique et l'extension Safari du téléphone.", vault.access.mobile),
            ("browser", "Extension de navigateur", "Chrome, Brave, Edge et Firefox sur ordinateur.", vault.access.browser),
            ("cli", "Ligne de commande", "L'outil localvault dans le Terminal.", vault.access.cli),
        ];
        for (key, title, detail, on) in rows {
            let row = switch_row(key, title, detail, on, vault.can_manage);
            card = card.child(if vault.can_manage {
                row.on_click(cx.listener(move |this, _, window, cx| {
                    this.save_access(
                        |access| match key {
                            "desktop" => access.desktop = !on,
                            "mobile" => access.mobile = !on,
                            "browser" => access.browser = !on,
                            _ => access.cli = !on,
                        },
                        window,
                        cx,
                    )
                }))
            } else {
                row
            });
        }
        card.child(note(
            "Ces règles sont respectées par toutes les apps LocalVault. Elles ne remplacent pas le retrait d'une personne : quelqu'un qui ne doit plus voir ce coffre doit en être retiré.",
        ))
        .when(!vault.can_manage, |card| card.child(Self::manager_note()))
    }

    fn more_button(&self, cx: &mut Context<Self>) -> Div {
        actions_row().child(
            button("share-more", "Montrer ma carte ou accepter une invitation…", ButtonTone::Secondary, true)
                .on_click(cx.listener(|this, _, window, cx| this.switch_to(Mode::Share, None, window, cx))),
        )
    }

    fn vault_page(&self, data: &Loaded, tab: Tab, cx: &mut Context<Self>) -> Div {
        let Some(vault) = self.vault() else {
            return div();
        };
        let mut content = div().child(self.vault_head(vault, cx)).child(self.tabs(tab, cx));
        match tab {
            Tab::People if vault.personal => {
                content = content
                    .child(section_card().child(card_title("Personnes")).child(description(
                        "Le coffre Personnel est à vous seul et ne se partage pas. Vos autres appareils y ont accès.",
                    )))
                    .child(self.more_button(cx));
            }
            Tab::People => {
                content = content
                    .child(self.members_card(data, cx))
                    .child(self.invite_card(data, true, cx))
                    .children(self.transfers_card(data, cx))
                    .child(self.more_button(cx));
            }
            Tab::Integrations => content = content.children(self.integrations(data, vault, cx)),
            Tab::Apps => content = content.child(self.apps(vault, cx)),
        }
        content
    }

    fn share_page(&self, data: &Loaded, cx: &mut Context<Self>) -> Div {
        let subtitle = match self.vault() {
            Some(vault) => format!(
                "Coffre sélectionné : « {} ». Le coffre Personnel n'est jamais partageable. Synchronisation chiffrée en Wi-Fi local et via relais E2EE à distance.",
                vault.name
            ),
            None => "Le coffre Personnel est strictement privé. Créez un autre coffre pour collaborer et retirer l'accès à tout moment.".to_string(),
        };
        div()
            .child(page_header("Partage de coffre", subtitle, self.close_button(cx)))
            .children(self.transfers_card(data, cx))
            .child(self.my_card(cx))
            .child(self.invite_card(data, false, cx))
            .child(self.accept_card(data, cx))
            .child(self.members_card(data, cx))
    }

    fn organisation_card() -> Div {
        crate::ui::settings_card().p(px(16.)).gap(px(13.))
    }

    fn organisation_invite(&self, data: &Loaded, cx: &mut Context<Self>) -> Div {
        if let Some(prepared) = &self.prepared {
            return self.prepared_card(prepared, cx);
        }
        let targets = invite_targets(&data.vaults);
        let open = self.select == Some(Select::Target);
        let shown = targets.iter().find(|(target, _)| *target == self.target).map(|(_, label)| label.clone()).unwrap_or_default();
        let mut card = Self::organisation_card()
            .child(card_title(tr("Invite someone")))
            .child(description(
                if targets.iter().any(|(target, _)| matches!(target, InviteTarget::AllVaults(_))) {
                    tr("To invite an owner, choose General and then Owner.")
                } else {
                    tr("Choose a vault or invite someone to use the app only.")
                },
            ))
            .child(field_label(tr("Email address")))
            .child(input_box("invite-email", &self.email, false))
            .child(field_label(tr("Vault")))
            .child(select_face("invite-target", shown, open).on_click(cx.listener(|this, _, _, cx| {
                this.select = if this.select == Some(Select::Target) { None } else { Some(Select::Target) };
                cx.notify();
            })));
        if open {
            let mut list = select_list();
            for (index, (target, label)) in targets.iter().enumerate() {
                let picked = target.clone();
                list = list.child(select_option(("invite-target-option", index), label.clone(), *target == self.target).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.target = picked.clone();
                        this.select = None;
                        this.keep_role_offered();
                        cx.notify();
                    },
                )));
            }
            card = card.child(list);
        }
        card = match &self.target {
            InviteTarget::AllVaults(_) => card.child(self.role_buttons(cx)).child(note(if self.role == "coowner" {
                tr("Owners use their own 2FA and have access to current and future shared vaults. Owners cannot remove each other.")
            } else if self.role == "manager" {
                tr("This role also includes future shared vaults.")
            } else {
                tr("Access covers existing shared vaults only.")
            })),
            InviteTarget::Vault(_) => card.child(self.role_buttons(cx)),
            InviteTarget::AppOnly => card,
        };
        card.when_some(self.invite_error.clone(), |card, message| card.child(problem(message)))
            .child(actions_row().child(
                button("invite-mail", if self.composing { tr("Preparing…") } else { tr("Prepare invitation") }, ButtonTone::Primary, false).on_click(cx.listener(|this, _, window, cx| this.invite_by_email(window, cx))),
            ))
            .when(targets.len() == 1, |card| {
                card.child(description(
                    tr("Create a shared vault first to grant access."),
                ))
            })
    }

    fn organisation_people(&self, data: &Loaded, cx: &mut Context<Self>) -> Div {
        let mut card = Self::organisation_card().child(card_title(tr("Vault members")));
        let everyone = people(&data.vaults, &data.all_members, &[], local_day);
        if everyone.is_empty() {
            return card.child(description(tr("Nobody shares a vault with you yet.")));
        }
        let mut list = div().flex().flex_col();
        for (index, person) in everyone.iter().enumerate() {
            let mut lines: Vec<SharedString> = vec![person.line().into()];
            let mut actions = actions_row().flex_none().max_w(px(280.)).justify_end();
            if !person.everywhere.is_empty() {
                lines.push("Administre tous vos coffres partagés, y compris les prochains.".into());
                let (keys, name) = (person.keys_to_withdraw(), person.name.clone());
                actions = actions.child(button(("withdraw", index), "Retirer l'accès à tout", ButtonTone::Ghost, true).on_click(cx.listener(
                    move |this, _, window, cx| {
                        let (keys, done) = (keys.clone(), format!("{name} garde ses coffres actuels, sans recevoir les prochains."));
                        in_background(
                            this.backend.clone(),
                            window,
                            cx,
                            move |backend| keys.into_iter().try_for_each(|(vault_id, ed25519)| backend(Command::WithdrawFullAccess { vault_id, ed25519 }).map(|_| ())),
                            move |this, withdrawn, window, cx| {
                                match withdrawn {
                                    Ok(()) => this.toast(done, cx),
                                    Err(message) => this.toast(message, cx),
                                }
                                this.reload(window, cx);
                            },
                        );
                    },
                )));
            }
            for (place, vault_id) in person.vaults().into_iter().enumerate() {
                let Some(vault) = data.vaults.iter().find(|vault| vault.id == vault_id) else {
                    continue;
                };
                let opened = vault.id.clone();
                actions = actions.child(
                    button(("person-vault", index * 64 + place), vault.name.clone(), ButtonTone::Secondary, true)
                        .on_click(cx.listener(move |this, _, window, cx| this.switch_to(Mode::Vault(Tab::People), Some(opened.clone()), window, cx))),
                );
            }
            list = list.child(member_row(index == 0).child(member_info(person.name.clone(), lines)).child(actions));
        }
        card = card.child(list);
        card
    }

    fn organisation_links(&self, cx: &mut Context<Self>) -> Div {
        let mut grid = div().flex().gap(px(8.));
        for (index, (title, detail, url, soon)) in SHARE_LINKS.into_iter().enumerate() {
            let mut link = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.))
                .py(px(12.))
                .px(px(8.))
                .rounded(px(12.))
                .border_1()
                .border_color(neutral_tint(BORDER_ALPHA))
                .child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().child(title))
                .child(div().min_h(px(34.)).text_size(px(12.)).text_center().text_color(rgb(secondary_color())).child(detail));
            if soon.is_empty() {
                link = link
                    .when_some(self.link_codes.get(index).cloned().flatten(), |link, code| link.child(qr_box(&code, 96.).p(px(8.))))
                    .child(
                        button(("link-copy", index), "Copier le lien", ButtonTone::Secondary, true).on_click(cx.listener(move |this, _, window, cx| {
                            in_background(this.backend.clone(), window, cx, move |backend| backend(Command::Copy { text: url.to_string() }), move |this, copied, _, cx| {
                                match copied {
                                    Ok(_) => this.toast(format!("Lien « {title} » copié."), cx),
                                    Err(message) => this.toast(message, cx),
                                }
                            });
                        })),
                    )
                    .child(button(("link-open", index), "Ouvrir", ButtonTone::Ghost, true).on_click(cx.listener(move |this, _, window, cx| {
                        in_background(
                            this.backend.clone(),
                            window,
                            cx,
                            move |backend| backend(Command::OpenExternalUrl { url: url.to_string() }),
                            |this, opened, _, cx| {
                                if let Err(message) = opened {
                                    this.toast(message, cx);
                                }
                            },
                        );
                    })));
            } else {
                link = link.child(div().text_size(px(12.5)).text_center().text_color(rgb(secondary_color())).child(soon));
            }
            grid = grid.child(link);
        }
        Self::organisation_card()
            .child(card_title(tr("Share LocalVault")))
            .child(description("Le lien ou le QR code de chaque version, à envoyer ou à faire scanner."))
            .child(grid)
    }

    fn organisation_page(&self, cx: &mut Context<Self>) -> Div {
        // The account menu also opens this page directly, without the settings sidebar.
        let back = (!self.in_settings).then(|| {
            crate::ui::icon_button("settings-back", crate::ui::paths::ARROW_LEFT, 20., crate::ui::secondary_color())
                .debug_selector(|| "settings-back".into())
                .on_click(cx.listener(|_, _, _, cx| cx.emit(SharingEvent::Close)))
        });
        let page = div().opacity(self.return_opacity).child(crate::ui::settings_header(tr("Organization"), back));
        let Some(data) = &self.data else { return page };
        page
            .child(self.organisation_invite(data, cx))
            .when(!data.invitations.is_empty(), |page| {
                page.child(self.pending_rows(Self::organisation_card(), data.invitations.iter().collect(), data, cx))
            })
            .child(self.organisation_people(data, cx))
            .child(self.organisation_links(cx))
            .child(self.more_button(cx))
    }
}

impl Render for SharingPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match (self.mode, &self.data) {
            (Mode::Organisation, _) => self.organisation_page(cx),
            (Mode::Vault(tab), Some(data)) => self.vault_page(data, tab, cx),
            (Mode::Share, Some(data)) => self.share_page(data, cx),
            (Mode::Vault(_), None) => div().child(page_header("Coffre", "", self.close_button(cx))),
            (Mode::Share, None) => div().child(page_header("Partage de coffre", "", self.close_button(cx))),
        };
        let content = content.when_some(self.load_error.clone(), |content, message| content.child(problem(message)));
        let leave = |this: &mut Self, cx: &mut Context<Self>| {
            // Escape folds an open list first, then leaves the page.
            if this.select.take().is_none() {
                cx.emit(SharingEvent::Close);
            }
            cx.notify();
        };
        div()
            .size_full()
            .relative()
            .on_action(cx.listener(move |this, _: &Escape, _, cx| leave(this, cx)))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    leave(this, cx);
                }
            }))
            .child(if self.mode == Mode::Organisation {
                crate::ui::settings_content("organisation-content", content)
                    .w_full()
                    .track_focus(&self.focus)
                    .font_family(crate::ui::FONT_SANS)
                    .text_size(px(14.))
                    .line_height(relative(1.45))
                    .bg(rgb(crate::ui::window_color()))
                    .text_color(rgb(crate::ui::ink_color()))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            } else {
                page("sharing-page", &self.focus, false, content)
            })
            .when_some(self.proof.as_ref(), |root, (dialog, _)| root.child(dialog.clone()))
    }
}
