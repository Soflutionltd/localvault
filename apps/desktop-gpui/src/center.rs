//! Everything about vaults, sharing and import that opens over the main screen, held in one
//! place so the main screen only says what was asked: the line that creates a vault, the menu
//! of a vault (`openVaultContextMenu()`), its pages, the import page, and the two things the
//! shipped app asks by itself: joining a vault whose invitation file was opened, and letting in
//! someone who opened an invitation that was sent.

use std::collections::{HashSet, VecDeque};
use std::time::Duration;

use gpui_kit::component::input::Escape;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use uuid::Uuid;
use vault_desktop_engine::Command;

use crate::import_page::{ImportEvent, ImportPage};
use crate::share_data::{
    Backend, PendingInvitation, SentInvitation, Status, VaultInfo, invitations_of, join_request_detail, local_day, pending_of, pending_text,
    status_of, vaults_of,
};
use crate::share_ui::{actions_row, backdrop, button, compact_modal, copied_toast, in_background, modal_title, note};
use crate::sharing_page::{Mode, SharingEvent, SharingPage, Tab};
use crate::ui::{accent_color, surface_color, BORDER_ALPHA, ButtonTone, danger_color, FONT_SANS, ink_color, tertiary_color, neutral_tint, popover_shadow};
use crate::vault_dialogs::{EditVault, EditVaultEvent, NewVaultEvent, NewVaultForm, Proof, ProofDialog, ProofEvent, ProofRequest};

pub enum CenterEvent {
    /// Vaults, members or entries changed: the lists of the window are out of date.
    Changed,
    Toast(SharedString),
    /// Show the entries of that vault.
    ShowVault(Uuid),
    /// Show every entry.
    ShowAll,
    /// What was open is closed: the keyboard goes back to the main screen.
    Closed,
}

enum Page {
    Sharing(Entity<SharingPage>),
    Import(Entity<ImportPage>),
}

enum Dialog {
    Edit(Entity<EditVault>),
    /// "Supprimer le coffre…", waiting for its confirmation.
    Delete(VaultInfo),
    /// An invitation file was opened: send the request to join, later, or never.
    Join(PendingInvitation, Option<ProofRequest>),
    Company(Entity<ProofDialog>),
    /// Someone opened an invitation that was sent: let them in, with the proof.
    LetIn(Entity<ProofDialog>, SentInvitation, String),
}

/// What one look at the invitations found.
struct Look {
    status: Status,
    pending: Result<Option<PendingInvitation>, String>,
    invitations: Vec<SentInvitation>,
    vaults: Vec<VaultInfo>,
}

/// The entries of the menu of a vault, in the order of the shipped app.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MenuEntry {
    Open,
    CopyId,
    Edit,
    Access,
    /// "Le coffre Personnel ne se partage pas.": a note, not a choice.
    PersonalNote,
    Share,
    Delete,
}

impl MenuEntry {
    fn label(self, vault: &VaultInfo) -> &'static str {
        match self {
            MenuEntry::Open => "Ouvrir",
            MenuEntry::CopyId => "Copier l'identifiant du coffre",
            MenuEntry::Edit => "Modifier le coffre…",
            MenuEntry::Access => "Gérer l'accès…",
            MenuEntry::PersonalNote => "Le coffre Personnel ne se partage pas.",
            MenuEntry::Share if vault.shared => "Gérer le partage…",
            MenuEntry::Share => "Partager…",
            MenuEntry::Delete => "Supprimer le coffre…",
        }
    }
}

/// What the menu of a vault offers: only who manages it renames or deletes it, and the
/// Personal vault is neither shared nor deleted.
pub fn menu_entries(vault: &VaultInfo) -> Vec<MenuEntry> {
    let mut entries = vec![MenuEntry::Open, MenuEntry::CopyId];
    if vault.can_manage {
        entries.push(MenuEntry::Edit);
    }
    entries.push(MenuEntry::Access);
    if vault.personal {
        entries.push(MenuEntry::PersonalNote);
    } else {
        entries.push(MenuEntry::Share);
        if vault.can_manage && vault.role != "coowner" {
            entries.push(MenuEntry::Delete);
        }
    }
    entries
}

pub fn delete_question(vault_name: &str) -> String {
    format!("Supprimer définitivement le coffre « {vault_name} » et tous ses éléments ? Ils ne pourront pas être récupérés.")
}

pub struct Center {
    backend: Option<Backend>,
    new_vault: Option<(Entity<NewVaultForm>, Subscription)>,
    menu: Option<(VaultInfo, Point<Pixels>)>,
    page: Option<(Page, Subscription)>,
    dialog: Option<(Dialog, Option<Subscription>)>,
    /// The join requests already shown to the person who invited, in this run.
    shown_requests: HashSet<String>,
    requests: VecDeque<(SentInvitation, String, ProofRequest)>,
    /// The invitation file the person answered "Plus tard" to: not asked again in this run.
    later: Option<PendingInvitation>,
    file_busy: bool,
    file_revision: u64,
    /// The unreadable invitation file already told about.
    told: Option<String>,
    focus: FocusHandle,
}

impl EventEmitter<CenterEvent> for Center {}

impl Center {
    pub fn new(backend: Option<Backend>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        if backend.is_some() {
            // An invitation file opened while the app runs, or a request to come in that just
            // arrived, is found at the next look.
            cx.spawn_in(window, async move |this, cx| {
                loop {
                    if this.update_in(cx, |this, window, cx| this.look_for_invitations(window, cx)).is_err() {
                        break;
                    }
                    cx.background_executor().timer(Duration::from_secs(15)).await;
                }
            })
            .detach();
        }
        Self {
            backend,
            new_vault: None,
            menu: None,
            page: None,
            dialog: None,
            shown_requests: HashSet::new(),
            requests: VecDeque::new(),
            later: None,
            file_busy: false,
            file_revision: 0,
            told: None,
            focus: cx.focus_handle(),
        }
    }

    /// Answers from another backend: the pictures of the screens use a scripted one.
    pub fn use_backend(&mut self, backend: Backend) {
        self.backend = Some(backend);
    }

    /// Whether a page or a window of this module covers the main screen.
    pub fn is_open(&self) -> bool {
        self.page.is_some() || self.dialog.is_some()
    }

    fn toast(&self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        cx.emit(CenterEvent::Toast(text.into()));
    }

    /// One command, then what the person reads; the lists of the window are read again.
    fn act(&mut self, command: Command, done: impl Into<SharedString>, window: &mut Window, cx: &mut Context<Self>) {
        let done = done.into();
        in_background(self.backend.clone(), window, cx, move |backend| backend(command), move |this, answer, _, cx| {
            match answer {
                Ok(_) => this.toast(done, cx),
                Err(message) => this.toast(message, cx),
            }
            cx.emit(CenterEvent::Changed);
        });
    }

    // ---- A new vault -----------------------------------------------------------------------

    /// The "+" beside the vaults of the sidebar: shows or hides the line that creates one.
    pub fn toggle_new_vault(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.new_vault.take().is_some() {
            cx.emit(CenterEvent::Closed);
            cx.notify();
            return;
        }
        let form = cx.new(|cx| NewVaultForm::new(self.backend.clone(), window, cx));
        let watch = cx.subscribe(&form, |this, _, event: &NewVaultEvent, cx| {
            match event {
                NewVaultEvent::Created(id) => {
                    this.new_vault = None;
                    this.toast("Coffre créé. Clic droit sur son nom pour le partager.", cx);
                    cx.emit(CenterEvent::Changed);
                    if let Ok(id) = Uuid::parse_str(id) {
                        cx.emit(CenterEvent::ShowVault(id));
                    }
                    cx.emit(CenterEvent::Closed);
                }
                NewVaultEvent::Failed(message) => this.toast(message.clone(), cx),
            }
            cx.notify();
        });
        self.new_vault = Some((form, watch));
        cx.notify();
    }

    /// The line that creates a vault, for the sidebar to draw under its vaults.
    pub fn new_vault_form(&self) -> Option<Entity<NewVaultForm>> {
        self.new_vault.as_ref().map(|(form, _)| form.clone())
    }

    // ---- The menu of a vault ---------------------------------------------------------------

    /// A right click on a vault of the sidebar, at that place of the window.
    pub fn open_vault_menu(&mut self, vault_id: Uuid, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        in_background(self.backend.clone(), window, cx, |backend| backend(Command::ListVaults), move |this, vaults, window, cx| match vaults {
            Ok(vaults) => {
                if let Some(vault) = vaults_of(&vaults).into_iter().find(|vault| vault.id == vault_id.to_string()) {
                    this.menu = Some((vault, position));
                    // Escape closes the menu: the keyboard is its own while it is open.
                    window.focus(&this.focus, cx);
                }
            }
            Err(message) => this.toast(message, cx),
        });
    }

    pub fn choose(&mut self, entry: MenuEntry, window: &mut Window, cx: &mut Context<Self>) {
        let Some((vault, _)) = self.menu.take() else {
            return;
        };
        cx.notify();
        match entry {
            MenuEntry::Open => {
                if let Ok(id) = Uuid::parse_str(&vault.id) {
                    cx.emit(CenterEvent::ShowVault(id));
                }
                cx.emit(CenterEvent::Closed);
            }
            MenuEntry::CopyId => {
                cx.emit(CenterEvent::Closed);
                in_background(self.backend.clone(), window, cx, move |backend| backend(Command::Copy { text: vault.id }), |this, copied, _, cx| match copied {
                    Ok(_) => this.toast(copied_toast("Identifiant du coffre"), cx),
                    Err(message) => this.toast(message, cx),
                });
            }
            MenuEntry::Edit => self.edit_vault(vault, window, cx),
            MenuEntry::Access => self.open_sharing(Mode::Vault(Tab::Apps), vault.id, window, cx),
            MenuEntry::Share => self.open_sharing(Mode::Vault(Tab::People), vault.id, window, cx),
            MenuEntry::Delete => {
                self.dialog = Some((Dialog::Delete(vault), None));
                window.focus(&self.focus, cx);
            }
            MenuEntry::PersonalNote => cx.emit(CenterEvent::Closed),
        }
    }

    fn close_menu(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        cx.emit(CenterEvent::Closed);
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn menu_vault(&self) -> Option<&VaultInfo> {
        self.menu.as_ref().map(|(vault, _)| vault)
    }

    // ---- Windows ---------------------------------------------------------------------------

    /// Closes the window on top; the keyboard goes back to the page under it, or to the main
    /// screen.
    fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog = None;
        match &self.page {
            Some((Page::Sharing(page), _)) => page.update(cx, |page, cx| page.focus(window, cx)),
            Some((Page::Import(page), _)) => page.update(cx, |page, cx| page.focus(window, cx)),
            None => cx.emit(CenterEvent::Closed),
        }
        cx.notify();
    }

    fn edit_vault(&mut self, vault: VaultInfo, window: &mut Window, cx: &mut Context<Self>) {
        let editor = cx.new(|cx| EditVault::new(self.backend.clone(), vault, window, cx));
        let watch = cx.subscribe_in(&editor, window, |this, _, event: &EditVaultEvent, window, cx| {
            if matches!(event, EditVaultEvent::Saved) {
                this.toast("Coffre modifié.", cx);
                cx.emit(CenterEvent::Changed);
                if let Some((Page::Sharing(page), _)) = &this.page {
                    page.update(cx, |page, cx| page.reload(window, cx));
                }
            }
            this.close_dialog(window, cx);
        });
        self.dialog = Some((Dialog::Edit(editor), Some(watch)));
        cx.notify();
    }

    pub(crate) fn confirm_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((Dialog::Delete(vault), _)) = self.dialog.take() else {
            return;
        };
        self.act(Command::DeleteVault { vault_id: vault.id }, "Coffre supprimé.", window, cx);
        self.close_dialog(window, cx);
    }

    // ---- Pages -----------------------------------------------------------------------------

    fn close_page(&mut self, cx: &mut Context<Self>) {
        self.page = None;
        cx.emit(CenterEvent::Closed);
        cx.notify();
    }

    /// The page of a vault, on the tab asked for.
    pub fn open_vault_page(&mut self, vault_id: Uuid, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.open_sharing(Mode::Vault(tab), vault_id.to_string(), window, cx);
    }

    /// "Organisation": the people of every vault.
    pub fn open_organisation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_sharing(Mode::Organisation, String::new(), window, cx);
    }

    fn open_sharing(&mut self, mode: Mode, vault_id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let page = cx.new(|cx| SharingPage::new(self.backend.clone(), mode, vault_id, window, cx));
        page.update(cx, |page, cx| page.focus(window, cx));
        let watch = cx.subscribe_in(&page, window, |this, _, event: &SharingEvent, window, cx| match event {
            SharingEvent::Close => this.close_page(cx),
            SharingEvent::Toast(text) => this.toast(text.clone(), cx),
            SharingEvent::Changed => cx.emit(CenterEvent::Changed),
            SharingEvent::EditVault(vault) => this.edit_vault(vault.clone(), window, cx),
            SharingEvent::ShowVault(id) => {
                if let Ok(id) = Uuid::parse_str(id) {
                    cx.emit(CenterEvent::ShowVault(id));
                }
                this.close_page(cx);
            }
        });
        self.page = Some((Page::Sharing(page), watch));
        cx.notify();
    }

    /// "Importer depuis un navigateur ou gestionnaire"; `selected` is the vault the list shows.
    pub fn open_import(&mut self, selected: Option<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let page = cx.new(|cx| ImportPage::new(self.backend.clone(), selected.map(|id| id.to_string()), window, cx));
        page.update(cx, |page, cx| page.focus(window, cx));
        let watch = cx.subscribe(&page, |this, _, event: &ImportEvent, cx| match event {
            ImportEvent::Close => this.close_page(cx),
            ImportEvent::Imported => cx.emit(CenterEvent::Changed),
            ImportEvent::ViewItems => {
                cx.emit(CenterEvent::ShowAll);
                this.close_page(cx);
            }
            ImportEvent::Toast(text) => this.toast(text.clone(), cx),
        });
        self.page = Some((Page::Import(page), watch));
        cx.notify();
    }

    pub fn sharing_page(&self) -> Option<Entity<SharingPage>> {
        match &self.page {
            Some((Page::Sharing(page), _)) => Some(page.clone()),
            _ => None,
        }
    }

    pub fn import_page(&self) -> Option<Entity<ImportPage>> {
        match &self.page {
            Some((Page::Import(page), _)) => Some(page.clone()),
            _ => None,
        }
    }

    // ---- Invitations that ask by themselves ------------------------------------------------

    /// `handlePendingInvitation()` then `checkInvitationRequests()`: nothing is asked while
    /// another window of this module is open.
    pub fn look_for_invitations(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog.is_some() || self.file_busy {
            return;
        }
        let revision = self.file_revision;
        in_background(
            self.backend.clone(),
            window,
            cx,
            |backend| {
                let status = backend(Command::Status)?;
                if status["unlocked"] != true {
                    return Err("coffre verrouillé".to_string());
                }
                Ok(Look {
                    status: status_of(&status),
                    pending: backend(Command::PendingInvitationFile).and_then(|answer| pending_of(&answer)),
                    invitations: backend(Command::ListEmailInvitations).map(|answer| invitations_of(&answer)).unwrap_or_default(),
                    vaults: backend(Command::ListVaults).map(|answer| vaults_of(&answer)).unwrap_or_default(),
                })
            },
            move |this, look, window, cx| {
                if revision != this.file_revision || this.file_busy { return }
                // A locked or busy backend has nothing to ask: the next look will tell.
                if let Ok(look) = look {
                    this.found(look, window, cx);
                }
            },
        );
    }

    /// An explicit file open may replace a postponed invitation, never a live question.
    pub fn open_invitation(&mut self, path: std::path::PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.file_busy || self.dialog.is_some() {
            self.toast("Une autre invitation est en attente.", cx);
            return;
        }
        self.file_busy = true;
        self.file_revision = self.file_revision.wrapping_add(1);
        let replace_later = self.later.is_some();
        in_background(self.backend.clone(), window, cx, move |backend| {
            backend(Command::ReceiveInvitationFile { path, replace_later })
        }, |this, reply, window, cx| {
            this.file_busy = false;
            match reply {
                Ok(_) => {
                    this.later = None;
                    this.look_for_invitations(window, cx);
                }
                Err(message) => this.toast(message, cx),
            }
        });
    }

    fn found(&mut self, look: Look, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog.is_some() {
            return;
        }
        match look.pending {
            Ok(Some(pending)) if self.later.as_ref() != Some(&pending) => {
                self.menu = None;
                let proof = (pending.role == "coowner").then(|| {
                    let account = look.status.account(&pending.screen_account_id);
                    ProofRequest {
                        title: "Devenir propriétaire".into(),
                        detail: "Confirmez avec le code 2FA de votre compte. La personne qui vous invite validera ensuite votre demande avec son propre code.".into(),
                        needs_totp: true,
                        has_totp: account.is_some_and(|a| a.has_totp),
                        biometric: look.status.biometric && account.is_some_and(|a| a.touch_id),
                        biometric_label: look.status.biometric_label.clone(),
                    }
                });
                self.dialog = Some((Dialog::Join(pending, proof), None));
                window.focus(&self.focus, cx);
                cx.notify();
                return;
            }
            Err(message) if self.told.as_ref() != Some(&message) => {
                self.told = Some(message.clone());
                self.toast(message, cx);
            }
            _ => {}
        }
        for invite in look.invitations {
            let Some(request) = invite.requested.clone().filter(|_| self.shown_requests.insert(invite.token.clone())) else {
                continue;
            };
            let vault = look.vaults.iter().find(|vault| vault.id == invite.vault_id);
            let vault_name = vault.map_or("un coffre".to_string(), |vault| vault.name.clone());
            let proof = ProofRequest {
                title: format!("Quelqu'un a ouvert l'invitation envoyée à {}", invite.email),
                detail: join_request_detail(&invite, &request, &vault_name),
                needs_totp: true,
                has_totp: look.status.account(vault.map_or("", |vault| vault.account_id.as_str())).is_some_and(|account| account.has_totp),
                biometric: look.status.biometric && vault.and_then(|v| look.status.account(&v.account_id)).is_some_and(|a| a.touch_id),
                biometric_label: look.status.biometric_label.clone(),
            };
            self.requests.push_back((invite, vault_name, proof));
        }
        self.next_request(window, cx);
    }

    /// Shows the next request to come in, one at a time.
    fn next_request(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((invite, vault_name, proof)) = self.requests.pop_front() else {
            return;
        };
        self.menu = None;
        let dialog = cx.new(|cx| ProofDialog::new(proof, window, cx));
        let watch = cx.subscribe_in(&dialog, window, |this, _, event: &ProofEvent, window, cx| {
            let Some((Dialog::LetIn(_, invite, vault_name), _)) = this.dialog.take() else {
                return;
            };
            if let ProofEvent::Confirmed(proof) = event {
                this.let_in(invite, vault_name, proof.clone(), window, cx);
            }
            this.close_dialog(window, cx);
            this.next_request(window, cx);
        });
        self.dialog = Some((Dialog::LetIn(dialog, invite, vault_name), Some(watch)));
        cx.notify();
    }

    fn let_in(&mut self, invite: SentInvitation, vault_name: String, proof: Proof, window: &mut Window, cx: &mut Context<Self>) {
        let done = if invite.full_access {
            format!("Accès accordé à {}. {}", invite.email, crate::share_data::invitation_gives(&invite))
        } else { format!("{} a maintenant accès à « {vault_name} ».", invite.email) };
        let command = Command::AcceptEmailInvitation {
            vault_id: invite.vault_id,
            token: invite.token,
            totp_code: proof.totp_code,
            current_password: proof.current_password,
        };
        self.act(command, done, window, cx);
    }

    /// The answer to an opened invitation file: `join` sends the request, `drop` forgets the
    /// file, neither leaves it for later.
    pub(crate) fn answer_invitation(&mut self, join: bool, drop: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((Dialog::Join(pending, proof), _)) = self.dialog.take() else {
            return;
        };
        self.file_revision = self.file_revision.wrapping_add(1);
        if join && let Some(request) = proof {
            let dialog = cx.new(|cx| ProofDialog::new(request, window, cx));
            let watch = cx.subscribe_in(&dialog, window, move |this, _, event: &ProofEvent, window, cx| {
                this.close_dialog(window, cx);
                if let ProofEvent::Confirmed(proof) = event {
                    let command = Command::JoinCompanyInvitation {
                        signature: pending.signature.clone(),
                        totp_code: proof.totp_code.clone().unwrap_or_default(),
                        current_password: proof.current_password.clone(),
                    };
                    this.file_busy = true;
                    let invitation = pending.clone();
                    in_background(this.backend.clone(), window, cx, move |backend| backend(command), move |this, reply, _, cx| {
                        this.file_busy = false;
                        match reply {
                            Ok(_) => {
                                this.later = Some(invitation);
                                this.toast("Demande envoyée. En attente de la confirmation du propriétaire.", cx);
                            }
                            Err(message) => {
                                this.later = None;
                                this.toast(message, cx);
                            }
                        }
                        cx.emit(CenterEvent::Changed);
                    });
                } else {
                    this.later = Some(pending.clone());
                }
            });
            self.dialog = Some((Dialog::Company(dialog), Some(watch)));
            cx.notify();
            return;
        }
        if join || drop {
            let (command, done) = if join {
                let done = format!("Demande envoyée à {}. « {} » apparaîtra dès qu'elle sera acceptée.", pending.inviter_label, pending.vault_name);
                (Command::JoinInvitationFile { account_id: None }, done)
            } else {
                (Command::DismissInvitationFile, "Invitation ignorée.".into())
            };
            self.file_busy = true;
            in_background(self.backend.clone(), window, cx, move |backend| backend(command), move |this, reply, _, cx| {
                this.file_busy = false;
                match reply {
                    Ok(_) => {
                        this.later = Some(pending);
                        this.toast(done, cx);
                    }
                    Err(message) => {
                        this.later = None;
                        this.toast(message, cx);
                    }
                }
                cx.emit(CenterEvent::Changed);
            });
        } else {
            self.later = Some(pending);
        }
        self.close_dialog(window, cx);
    }

    #[cfg(test)]
    pub(crate) fn edit_dialog(&self) -> Option<Entity<EditVault>> {
        match &self.dialog {
            Some((Dialog::Edit(editor), _)) => Some(editor.clone()),
            _ => None,
        }
    }

    pub(crate) fn asks_to_join(&self) -> Option<&PendingInvitation> {
        match &self.dialog {
            Some((Dialog::Join(pending, _), _)) => Some(pending),
            _ => None,
        }
    }

    // ---- Drawing ---------------------------------------------------------------------------

    fn draw_menu(&self, vault: &VaultInfo, position: Point<Pixels>, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let entries = menu_entries(vault);
        // The menu stays inside the window, 8 px from its edges.
        let (width, height) = (px(248.), px(16. + 35. * entries.len() as f32));
        let bounds = window.viewport_size();
        let left = position.x.min(bounds.width - width - px(8.)).max(px(8.));
        let top = position.y.min(bounds.height - height - px(8.)).max(px(8.));
        let mut menu = div()
            .absolute()
            .left(left)
            .top(top)
            .w(width)
            .occlude()
            .p(px(7.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .rounded(px(12.))
            .bg(rgb(surface_color()))
            .border_1()
            .border_color(neutral_tint(BORDER_ALPHA))
            .shadow(popover_shadow())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let separator = || div().flex_none().h(px(1.)).my(px(4.)).mx(px(6.)).bg(neutral_tint(BORDER_ALPHA));
        for (index, entry) in entries.into_iter().enumerate() {
            let label = entry.label(vault);
            if entry == MenuEntry::PersonalNote {
                menu = menu.child(separator()).child(div().py(px(6.)).px(px(10.)).text_size(px(12.)).text_color(rgb(tertiary_color())).child(label));
                continue;
            }
            let danger = entry == MenuEntry::Delete;
            if danger {
                menu = menu.child(separator());
            }
            menu = menu.child(
                div()
                    .id(("vault-menu-entry", index))
                    .py(px(8.))
                    .px(px(10.))
                    .rounded(px(8.))
                    .text_size(px(13.))
                    .when(danger, |entry| entry.text_color(rgb(danger_color())))
                    .hover(move |style| style.bg(rgb(if danger { danger_color() } else { accent_color() })).text_color(rgb(0xffffff)))
                    .child(label)
                    .on_click(cx.listener(move |this, _, window, cx| this.choose(entry, window, cx))),
            );
        }
        // A click anywhere else closes the menu.
        div()
            .id("vault-menu-layer")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .font_family(FONT_SANS)
            .text_color(rgb(ink_color()))
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Escape, _, cx| this.close_menu(cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.close_menu(cx);
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.close_menu(cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, _, _, cx| this.close_menu(cx)))
            .child(menu)
    }

    fn draw_dialog(&self, dialog: &Dialog, cx: &mut Context<Self>) -> AnyElement {
        match dialog {
            Dialog::Edit(editor) => editor.clone().into_any_element(),
            Dialog::LetIn(proof, ..) | Dialog::Company(proof) => proof.clone().into_any_element(),
            Dialog::Delete(vault) => self
                .small_dialog("delete-vault-backdrop", cx)
                .child(
                    compact_modal(460.)
                        .child(modal_title("Supprimer le coffre"))
                        .child(note(delete_question(&vault.name)))
                        .child(
                            actions_row()
                                .justify_end()
                                .child(
                                    button("delete-vault-cancel", "Annuler", ButtonTone::Secondary, true)
                                        .on_click(cx.listener(|this, _, window, cx| this.close_dialog(window, cx))),
                                )
                                .child(
                                    button("delete-vault-confirm", "Supprimer", ButtonTone::Danger, true)
                                        .on_click(cx.listener(|this, _, window, cx| this.confirm_delete(window, cx))),
                                ),
                        )
                        .id("delete-vault-modal")
                        .on_click(|_, _, cx| cx.stop_propagation()),
                )
                .into_any_element(),
            Dialog::Join(pending, _) => self
                .small_dialog("join-backdrop", cx)
                .child(
                    compact_modal(460.)
                        .child(modal_title(format!("Rejoindre « {} »", pending.vault_name)))
                        .child(note(pending_text(pending, &local_day(pending.expires_unix))))
                        .child(
                            actions_row()
                                .child(
                                    button("join-drop", "Ignorer l'invitation", ButtonTone::Ghost, true)
                                        .on_click(cx.listener(|this, _, window, cx| this.answer_invitation(false, true, window, cx))),
                                )
                                .child(
                                    button("join-later", "Plus tard", ButtonTone::Secondary, true)
                                        .on_click(cx.listener(|this, _, window, cx| this.answer_invitation(false, false, window, cx))),
                                )
                                .child(
                                    button("join-send", "Envoyer ma demande", ButtonTone::Primary, true)
                                        .on_click(cx.listener(|this, _, window, cx| this.answer_invitation(true, false, window, cx))),
                                ),
                        )
                        .id("join-modal")
                        .on_click(|_, _, cx| cx.stop_propagation()),
                )
                .into_any_element(),
        }
    }

    /// The veil of a window this module draws itself: Escape or a click outside leaves it,
    /// which for an invitation means "later".
    fn small_dialog(&self, id: &'static str, cx: &mut Context<Self>) -> Stateful<Div> {
        let leave = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            if this.asks_to_join().is_some() {
                this.answer_invitation(false, false, window, cx);
            } else {
                this.close_dialog(window, cx);
            }
        };
        backdrop(id)
            .track_focus(&self.focus)
            .on_action(cx.listener(move |this, _: &Escape, window, cx| leave(this, window, cx)))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    leave(this, window, cx);
                }
            }))
            .on_click(cx.listener(move |this, _, window, cx| leave(this, window, cx)))
    }
}

impl Render for Center {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.page.is_none() && self.dialog.is_none() && self.menu.is_none() {
            return div();
        }
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .when_some(self.page.as_ref(), |layer, (page, _)| {
                layer.child(div().absolute().top_0().left_0().size_full().occlude().child(match page {
                    Page::Sharing(page) => page.clone().into_any_element(),
                    Page::Import(page) => page.clone().into_any_element(),
                }))
            })
            .when_some(self.menu.as_ref(), |layer, (vault, position)| layer.child(self.draw_menu(vault, *position, window, cx)))
            .when_some(self.dialog.as_ref(), |layer, (dialog, _)| layer.child(self.draw_dialog(dialog, cx)))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};

    use gpui_kit::AppContext as _;
    use serde_json::{Value, json};
    use uuid::Uuid;
    use vault_desktop_engine::Command;

    use super::{Center, CenterEvent, MenuEntry, delete_question, menu_entries};
    use crate::share_data::{Backend, vaults_of};
    use crate::sharing_page::Tab;

    const FAMILY: &str = "0b1e7c4e-2f0a-4c57-9d53-6d2c3f1a9e10";
    const PERSONAL: &str = "5d0f1a52-93c1-4a0b-8d7e-1f2a3b4c5d6e";

    fn vaults() -> Value {
        json!([
            { "id": PERSONAL, "name": "Personnel", "kind": "personal", "role": "admin", "can_manage": true, "shared": false, "account_id": "primary" },
            { "id": FAMILY, "name": "Famille", "kind": "shared", "role": "admin", "can_manage": true, "shared": true, "account_id": "primary" },
            { "id": "guest", "name": "Association", "kind": "shared", "role": "editor", "can_manage": false, "shared": true, "account_id": "primary" },
        ])
    }

    /// A backend that answers like the shipped one on fictitious data, and writes down every
    /// change it is asked for.
    fn scripted(asked: Arc<Mutex<Vec<String>>>, has_totp: bool, pending: Value) -> Backend {
        let invitations = Mutex::new(Vec::<Value>::new());
        Arc::new(move |command| {
            let note = |line: String| asked.lock().unwrap().push(line);
            Ok(match command {
                Command::Status => json!({
                    "unlocked": true,
                    "biometric_supported": false,
                    "accounts": [{ "id": "primary", "account_type": "organization", "name": "Camille Martin", "email": "camille@exemple.fr", "has_totp_guard": has_totp }],
                    "settings": { "active_account_id": "primary" },
                }),
                Command::ListVaults => vaults(),
                Command::ListMembers { .. } => json!({ "protected": true, "can_manage": true, "members": [
                    { "ed25519": "aa", "role": "admin", "label": "Camille Martin", "me": true },
                    { "ed25519": "bb", "role": "editor", "label": "Dominique Petit" },
                ]}),
                Command::ListEmailInvitations => json!({ "invitations": *invitations.lock().unwrap() }),
                Command::ListVaultTransfers => json!([]),
                Command::JoinedInvitations => json!({ "invitations": [] }),
                Command::PendingInvitationFile => pending.clone(),
                Command::ReceiveInvitationFile { replace_later, .. } => {
                    note(format!("reopen {replace_later}"));
                    Value::Null
                }
                Command::CreateVault { name, kind, .. } => {
                    note(format!("create {name} ({kind})"));
                    json!({ "id": "7c9e6679-7425-40de-944b-e07fc1f90ae7", "account_id": "primary" })
                }
                Command::SetVaultDetails { vault_id, name, icon, description } => {
                    note(format!("rename {vault_id} to {name} [{icon}] [{description}]"));
                    json!({})
                }
                Command::DeleteVault { vault_id } => {
                    note(format!("delete {vault_id}"));
                    json!({})
                }
                Command::JoinInvitationFile { .. } => {
                    note("join".into());
                    json!({})
                }
                Command::DismissInvitationFile => {
                    note("dismiss".into());
                    json!({})
                }
                Command::CreateEmailInvitation { vault_id, email, role, all_vaults, totp_code, current_password, prepare_only, subject, body, .. } => {
                    assert!(subject.contains("Camille Martin") && body.contains("Camille Martin"));
                    assert!(!body.contains("camille@exemple.fr") && body.contains("{file}"));
                    assert!(prepare_only, "retain a signed receipt before opening the draft");
                    note(format!("invite {email} to {vault_id} as {role} all={all_vaults} code={totp_code:?} password={}", current_password.is_some()));
                    if totp_code.as_deref() == Some("000000") { return Err("Code incorrect.".into()); }
                    invitations.lock().unwrap().push(json!({
                        "email": email, "role": role, "full_access": all_vaults,
                        "vault_id": vault_id, "token": "test-invitation", "expires_unix": 1900000000,
                    }));
                    json!({ "email": email, "role": role, "all_vaults": all_vaults, "vault_name": "Famille", "token": "test-invitation",
                        "expires_unix": 1900000000, "contents": "signed-file", "subject": "Invitation", "body": "Hello, open {file}", "file_name": "Invitation Famille.localvault" })
                }
                Command::SavePreparedInvitation { contents, .. } => {
                    assert_eq!(contents, "signed-file");
                    note("save".into());
                    json!({ "file_name": "Shared.localvault" })
                }
                Command::PresentPreparedInvitation { contents, draft } => {
                    assert_eq!(contents, "signed-file");
                    if let Some((subject, body)) = draft {
                        assert_eq!(subject, "Invitation");
                        assert_eq!(body, "Hello, open {file}");
                        note("draft".into());
                        if invitations.lock().unwrap().iter().any(|invite| invite["email"] == "offline@example.org") {
                            return Ok(json!({ "composed": false, "retry": true, "error": "Courly indisponible." }));
                        }
                    } else {
                        note("file".into());
                        return Ok(json!({ "revealed": true, "file_name": "Invitation Famille.localvault" }));
                    }
                    json!({ "composed": true, "attached": true })
                }
                Command::Copy { text } => {
                    note(format!("copy {text}"));
                    json!({ "ok": true })
                }
                Command::ComposeAppInvitation { email, subject, body } => {
                    assert!(subject.contains("Camille Martin") && body.contains("Camille Martin"));
                    assert!(!body.contains("{file}"));
                    note(format!("app {email}"));
                    if email == "offline@example.org" { return Err("Aucune messagerie.".into()); }
                    json!({ "ok": true })
                }
                Command::PreviewCsv { .. } => json!({ "source_label": "Google Chrome", "total_items": 3, "with_totp": 1 }),
                Command::ImportCsvFile { vault_id, path, delete_source } => {
                    note(format!("import {path} into {vault_id} delete={delete_source}"));
                    json!({ "imported": 3, "source_deleted": delete_source })
                }
                Command::ScanDownloadsImports { .. } => json!({ "candidates": [] }),
                _ => return Err("commande inattendue".to_string()),
            })
        })
    }

    struct Bench<'a> {
        center: gpui_kit::Entity<Center>,
        asked: Arc<Mutex<Vec<String>>>,
        said: Rc<RefCell<Vec<String>>>,
        cx: &'a mut gpui_kit::VisualTestContext,
        _watch: gpui_kit::Subscription,
    }

    fn bench(cx: &mut gpui_kit::TestAppContext, has_totp: bool, pending: Value) -> Bench<'_> {
        cx.update(gpui_kit::component::init);
        let asked = Arc::new(Mutex::new(Vec::new()));
        let backend = scripted(asked.clone(), has_totp, pending);
        let slot = Rc::new(RefCell::new(None));
        let slot_for_window = slot.clone();
        let (_root, cx) = cx.add_window_view(move |window, cx| {
            let center = cx.new(|cx| Center::new(Some(backend), window, cx));
            *slot_for_window.borrow_mut() = Some(center.clone());
            gpui_kit::component::Root::new(center, window, cx)
        });
        let center: gpui_kit::Entity<Center> = slot.borrow().clone().unwrap();
        let said = Rc::new(RefCell::new(Vec::new()));
        let heard = said.clone();
        let watch = cx.update(|_, cx| {
            cx.subscribe(&center, move |_, event: &CenterEvent, _| {
                heard.borrow_mut().push(match event {
                    CenterEvent::Changed => "changed".to_string(),
                    CenterEvent::Toast(text) => text.to_string(),
                    CenterEvent::ShowVault(vault) => format!("show {vault}"),
                    CenterEvent::ShowAll => "show all".to_string(),
                    CenterEvent::Closed => "closed".to_string(),
                })
            })
        });
        cx.run_until_parked();
        Bench { center, asked, said, cx, _watch: watch }
    }

    #[test]
    fn the_menu_of_a_vault_follows_who_manages_it() {
        use MenuEntry::*;
        let vaults = vaults_of(&vaults());
        assert_eq!(menu_entries(&vaults[0]), [Open, CopyId, Edit, Access, PersonalNote]);
        assert_eq!(menu_entries(&vaults[1]), [Open, CopyId, Edit, Access, Share, Delete]);
        assert_eq!(menu_entries(&vaults[2]), [Open, CopyId, Access, Share]);
        assert_eq!(Share.label(&vaults[1]), "Gérer le partage…");
        assert_eq!(
            delete_question("Famille"),
            "Supprimer définitivement le coffre « Famille » et tous ses éléments ? Ils ne pourront pas être récupérés."
        );
    }

    #[gpui_kit::test]
    fn a_vault_is_deleted_only_after_its_confirmation(cx: &mut gpui_kit::TestAppContext) {
        let Bench { center, asked, said, cx, _watch } = bench(cx, true, Value::Null);
        let family = Uuid::parse_str(FAMILY).unwrap();
        center.update_in(cx, |center, window, cx| center.open_vault_menu(family, gpui_kit::point(gpui_kit::px(40.), gpui_kit::px(200.)), window, cx));
        cx.run_until_parked();
        assert_eq!(center.read_with(cx, |center, _| center.menu_vault().map(|vault| vault.name.clone())), Some("Famille".to_string()));

        center.update_in(cx, |center, window, cx| center.choose(MenuEntry::Delete, window, cx));
        cx.run_until_parked();
        assert!(asked.lock().unwrap().is_empty(), "nothing is deleted before the confirmation");
        assert!(center.read_with(cx, |center, _| center.is_open()));

        center.update_in(cx, |center, window, cx| center.confirm_delete(window, cx));
        cx.run_until_parked();
        assert_eq!(*asked.lock().unwrap(), [format!("delete {FAMILY}")]);
        assert!(said.borrow().contains(&"Coffre supprimé.".to_string()));
        assert!(said.borrow().contains(&"changed".to_string()));
        assert!(!center.read_with(cx, |center, _| center.is_open()));

        // "Ouvrir" shows the entries of the vault.
        center.update_in(cx, |center, window, cx| center.open_vault_menu(family, gpui_kit::point(gpui_kit::px(40.), gpui_kit::px(200.)), window, cx));
        cx.run_until_parked();
        center.update_in(cx, |center, window, cx| center.choose(MenuEntry::Open, window, cx));
        assert!(said.borrow().contains(&format!("show {FAMILY}")));
    }

    #[gpui_kit::test]
    fn a_vault_is_created_from_the_sidebar_then_renamed(cx: &mut gpui_kit::TestAppContext) {
        let Bench { center, asked, said, cx, _watch } = bench(cx, true, Value::Null);
        center.update_in(cx, |center, window, cx| center.toggle_new_vault(window, cx));
        let form = center.read_with(cx, |center, _| center.new_vault_form()).unwrap();
        // An empty name creates nothing.
        form.update_in(cx, |form, window, cx| form.submit(window, cx));
        cx.run_until_parked();
        assert!(asked.lock().unwrap().is_empty());
        form.update_in(cx, |form, window, cx| {
            form.type_name("  Association ", window, cx);
            form.submit(window, cx);
        });
        cx.run_until_parked();
        assert_eq!(*asked.lock().unwrap(), ["create Association (shared)"]);
        assert!(said.borrow().contains(&"Coffre créé. Clic droit sur son nom pour le partager.".to_string()));
        assert!(said.borrow().contains(&"show 7c9e6679-7425-40de-944b-e07fc1f90ae7".to_string()));
        assert!(center.read_with(cx, |center, _| center.new_vault_form()).is_none());

        let family = Uuid::parse_str(FAMILY).unwrap();
        center.update_in(cx, |center, window, cx| center.open_vault_menu(family, gpui_kit::point(gpui_kit::px(40.), gpui_kit::px(200.)), window, cx));
        cx.run_until_parked();
        center.update_in(cx, |center, window, cx| center.choose(MenuEntry::Edit, window, cx));
        let editor = center.read_with(cx, |center, _| center.edit_dialog()).unwrap();
        editor.update_in(cx, |editor, window, cx| {
            editor.fill("   ", "", window, cx);
            editor.save(window, cx);
        });
        cx.run_until_parked();
        assert_eq!(editor.read_with(cx, |editor, _| editor.shown_error()).map(|error| error.to_string()), Some("Donnez un nom au coffre.".to_string()));
        editor.update_in(cx, |editor, window, cx| {
            editor.fill("Maison", "fluent:house", window, cx);
            editor.save(window, cx);
        });
        cx.run_until_parked();
        assert_eq!(asked.lock().unwrap().last().unwrap(), &format!("rename {FAMILY} to Maison [fluent:house] []"));
        assert!(said.borrow().contains(&"Coffre modifié.".to_string()));
        assert!(!center.read_with(cx, |center, _| center.is_open()));
    }

    #[gpui_kit::test]
    fn opening_a_file_again_overrides_later_without_joining(cx: &mut gpui_kit::TestAppContext) {
        let pending = json!({
            "vault_name": "Famille", "inviter_label": "Camille Martin", "inviter_device_name": "Mac de Camille",
            "email": "camille@exemple.fr", "role": "editor", "expires_unix": 1_800_000_000,
        });
        let Bench { center, asked, cx, _watch, .. } = bench(cx, true, pending);
        center.update_in(cx, |center, window, cx| center.answer_invitation(false, false, window, cx));
        center.update_in(cx, |center, window, cx| center.look_for_invitations(window, cx));
        cx.run_until_parked();
        assert!(center.read_with(cx, |center, _| center.asks_to_join().is_none()));
        center.update_in(cx, |center, window, cx| center.open_invitation("famille.localvault".into(), window, cx));
        cx.run_until_parked();
        assert!(center.read_with(cx, |center, _| center.asks_to_join().is_some()));
        assert_eq!(*asked.lock().unwrap(), ["reopen true"]);
    }

    #[gpui_kit::test]
    fn company_join_needs_a_separate_proof_before_sending(cx: &mut gpui_kit::TestAppContext) {
        let pending = json!({
            "vault_name": "Entreprise", "inviter_label": "direction@example.com",
            "role": "coowner", "screen_account_id": "primary", "signature": "fixture",
            "expires_unix": 1_900_000_000,
        });
        let Bench { center, asked, cx, _watch, .. } = bench(cx, true, pending);
        center.update_in(cx, |center, window, cx| center.answer_invitation(true, false, window, cx));
        cx.run_until_parked();
        assert!(center.read_with(cx, |center, _| matches!(&center.dialog, Some((super::Dialog::Company(_), _)))));
        assert!(asked.lock().unwrap().is_empty());
    }

    #[gpui_kit::test]
    fn an_opened_invitation_file_asks_once_and_sends_the_request(cx: &mut gpui_kit::TestAppContext) {
        let pending = json!({
            "vault_name": "Famille", "inviter_label": "Dominique Petit", "inviter_device_name": "Mac de Dominique",
            "email": "camille@exemple.fr", "role": "editor", "expires_unix": 1_800_000_000,
        });
        let Bench { center, asked, said, cx, _watch } = bench(cx, true, pending);
        assert_eq!(center.read_with(cx, |center, _| center.asks_to_join().map(|pending| pending.vault_name.clone())), Some("Famille".to_string()));

        center.update_in(cx, |center, window, cx| center.answer_invitation(true, false, window, cx));
        cx.run_until_parked();
        assert_eq!(*asked.lock().unwrap(), ["join"]);
        assert!(said.borrow().contains(&"Demande envoyée à Dominique Petit. « Famille » apparaîtra dès qu'elle sera acceptée.".to_string()));

        // The same file is not asked about again in this run.
        center.update_in(cx, |center, window, cx| center.look_for_invitations(window, cx));
        cx.run_until_parked();
        assert!(center.read_with(cx, |center, _| center.asks_to_join().is_none()));
    }

    #[gpui_kit::test]
    fn an_invitation_leaves_only_with_an_address_and_the_proof(cx: &mut gpui_kit::TestAppContext) {
        let Bench { center, asked, said, cx, _watch } = bench(cx, true, Value::Null);
        let family = Uuid::parse_str(FAMILY).unwrap();
        center.update_in(cx, |center, window, cx| center.open_vault_page(family, Tab::People, window, cx));
        cx.run_until_parked();
        let page = center.read_with(cx, |center, _| center.sharing_page()).unwrap();

        page.update_in(cx, |page, window, cx| page.invite_by_email(window, cx));
        assert_eq!(
            page.read_with(cx, |page, _| page.shown_invite_error()).map(|error| error.to_string()),
            Some("Saisissez l'adresse e-mail de la personne à inviter.".to_string())
        );

        page.update_in(cx, |page, window, cx| {
            page.type_email("dominique@exemple.fr", window, cx);
            page.invite_by_email(window, cx);
        });
        cx.run_until_parked();
        let proof = page.read_with(cx, |page, _| page.proof_dialog()).expect("the proof is asked first");
        assert!(asked.lock().unwrap().is_empty(), "nothing leaves before the proof");

        // Five digits are not a code: the window stays.
        proof.update_in(cx, |proof, window, cx| {
            proof.type_in("12345", "correct horse", window, cx);
            proof.confirm(cx);
        });
        cx.run_until_parked();
        assert!(asked.lock().unwrap().is_empty());

        proof.update_in(cx, |proof, window, cx| {
            proof.type_in("123456", "correct horse", window, cx);
            proof.confirm(cx);
        });
        cx.run_until_parked();
        assert_eq!(
            *asked.lock().unwrap(),
            [format!("invite dominique@exemple.fr to {FAMILY} as editor all=false code=Some(\"123456\") password=true"), "draft".into()]
        );
        assert!(!said.borrow().iter().any(|text| text.contains("messagerie")));
        page.read_with(cx, |page, _| {
            let (email, detail) = page.prepared_summary().expect("persistent receipt after reload");
            assert_eq!(email, "dominique@exemple.fr");
            assert!(detail.starts_with("Famille · Édition · Valable"));
        });
        page.update_in(cx, |page, window, cx| page.present_prepared(false, window, cx));
        cx.run_until_parked();
        page.update_in(cx, |page, window, cx| page.present_prepared(true, window, cx));
        cx.run_until_parked();
        assert_eq!(&asked.lock().unwrap()[1..], ["draft", "file", "draft"]);
        page.update_in(cx, |page, window, cx| {
            assert!(page.prepared_summary().is_some());
            page.invite_another(window, cx);
            assert!(page.prepared_summary().is_none());
        });
        assert!(page.read_with(cx, |page, _| page.proof_dialog()).is_none());
    }

    #[gpui_kit::test]
    fn manual_delivery_reuses_the_signed_file_even_when_the_mail_app_reports_success(cx: &mut gpui_kit::TestAppContext) {
        for email in ["offline@example.org", "available@example.org"] {
            let Bench { center, asked, cx, _watch, .. } = bench(cx, true, Value::Null);
            let family = Uuid::parse_str(FAMILY).unwrap();
            center.update_in(cx, |center, window, cx| center.open_vault_page(family, Tab::People, window, cx));
            cx.run_until_parked();
            let page = center.read_with(cx, |center, _| center.sharing_page()).unwrap();
            page.update_in(cx, |page, window, cx| {
                page.type_email(email, window, cx);
                page.invite_by_email(window, cx);
            });
            let proof = page.read_with(cx, |page, _| page.proof_dialog()).unwrap();
            proof.update_in(cx, |proof, window, cx| {
                proof.type_in("123456", "correct horse", window, cx);
                proof.confirm(cx);
            });
            cx.run_until_parked();
            page.update_in(cx, |page, window, cx| {
                page.save_invitation(window, cx);
                page.save_invitation(window, cx);
            });
            cx.run_until_parked();
            page.update_in(cx, |page, window, cx| {
                assert!(page.shown_invite_error().is_none());
                page.copy_message(window, cx);
            });
            cx.run_until_parked();
            assert_eq!(&asked.lock().unwrap()[1..], ["draft", "save", "copy Hello, open Shared.localvault"]);
            page.update_in(cx, |page, window, cx| page.present_prepared(false, window, cx));
            cx.run_until_parked();
            page.update_in(cx, |page, window, cx| page.copy_message(window, cx));
            cx.run_until_parked();
            assert_eq!(&asked.lock().unwrap()[4..], ["file", "copy Hello, open Invitation Famille.localvault"]);
        }
    }

    #[gpui_kit::test]
    fn a_rejected_proof_never_starts_the_mail_client(cx: &mut gpui_kit::TestAppContext) {
        let Bench { center, asked, cx, _watch, .. } = bench(cx, true, Value::Null);
        let family = Uuid::parse_str(FAMILY).unwrap();
        center.update_in(cx, |center, window, cx| center.open_vault_page(family, Tab::People, window, cx));
        cx.run_until_parked();
        let page = center.read_with(cx, |center, _| center.sharing_page()).unwrap();
        page.update_in(cx, |page, window, cx| {
            page.type_email("contact@example.org", window, cx);
            page.invite_by_email(window, cx);
        });
        let proof = page.read_with(cx, |page, _| page.proof_dialog()).unwrap();
        proof.update_in(cx, |proof, window, cx| {
            proof.type_in("000000", "correct horse", window, cx);
            proof.confirm(cx);
        });
        cx.run_until_parked();
        page.read_with(cx, |page, _| {
            assert!(page.prepared_summary().is_none());
            assert_eq!(page.shown_invite_error().unwrap().as_str(), "Code incorrect.");
        });
        let calls = asked.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert!(calls[0].starts_with("invite contact@example.org"));
    }

    #[gpui_kit::test]
    fn a_failed_mail_client_keeps_the_same_signed_invitation_and_copyable_body(cx: &mut gpui_kit::TestAppContext) {
        let Bench { center, asked, cx, _watch, .. } = bench(cx, true, Value::Null);
        let family = Uuid::parse_str(FAMILY).unwrap();
        center.update_in(cx, |center, window, cx| center.open_vault_page(family, Tab::People, window, cx));
        cx.run_until_parked();
        let page = center.read_with(cx, |center, _| center.sharing_page()).unwrap();
        page.update_in(cx, |page, window, cx| {
            page.type_email("offline@example.org", window, cx);
            page.invite_by_email(window, cx);
        });
        let proof = page.read_with(cx, |page, _| page.proof_dialog()).unwrap();
        proof.update_in(cx, |proof, window, cx| {
            proof.type_in("123456", "correct horse", window, cx);
            proof.confirm(cx);
        });
        cx.run_until_parked();
        page.update_in(cx, |page, window, cx| {
            assert_eq!(page.shown_invite_error().unwrap().as_str(), "Courly indisponible.");
            assert_eq!(page.prepared_summary().unwrap().0, "offline@example.org");
            page.copy_message(window, cx);
        });
        cx.run_until_parked();
        page.update_in(cx, |page, window, cx| {
            page.present_prepared(true, window, cx);
            page.present_prepared(true, window, cx);
        });
        cx.run_until_parked();
        page.update_in(cx, |page, window, cx| page.present_prepared(false, window, cx));
        cx.run_until_parked();
        {
            let calls = asked.lock().unwrap();
            assert!(calls[0].starts_with("invite offline@example.org"));
            assert_eq!(&calls[1..], ["draft", "copy Hello, open Invitation Famille.localvault", "draft", "file"]);
        }

        // Reopening another recipient with a rejected proof must detach the first receipt.
        let other = crate::share_data::SentInvitation {
            token: "other".into(), vault_id: FAMILY.into(), email: "other@example.org".into(),
            role: "editor".into(), expires_unix: 1900000000, full_access: false, requested: None,
        };
        page.update_in(cx, |page, window, cx| page.reopen_mail(&other, window, cx));
        let proof = page.read_with(cx, |page, _| page.proof_dialog()).unwrap();
        proof.update_in(cx, |proof, window, cx| {
            proof.type_in("000000", "correct horse", window, cx);
            proof.confirm(cx);
        });
        cx.run_until_parked();
        page.update_in(cx, |page, window, cx| {
            assert_eq!(page.shown_invite_error().unwrap().as_str(), "Code incorrect.");
            assert!(page.prepared_summary().is_none());
            page.present_prepared(true, window, cx);
            page.copy_message(window, cx);
        });
        cx.run_until_parked();
        let calls = asked.lock().unwrap();
        assert_eq!(calls.len(), 6);
        assert!(calls[5].starts_with("invite other@example.org"));
    }

    // GPUI records the button bounds only in debug builds.
    #[cfg(debug_assertions)]
    #[gpui_kit::test]
    fn organisation_back_leaves_the_receipt_without_reopening_the_draft(cx: &mut gpui_kit::TestAppContext) {
        let Bench { center, asked, said, cx, _watch } = bench(cx, true, Value::Null);
        center.update_in(cx, |center, window, cx| center.open_organisation(window, cx));
        cx.run_until_parked();
        let page = center.read_with(cx, |center, _| center.sharing_page()).unwrap();
        page.update_in(cx, |page, window, cx| {
            page.type_email("contact@example.org", window, cx);
            page.invite_by_email(window, cx);
        });
        cx.run_until_parked();
        let back = cx.debug_bounds("settings-back").expect("back arrow next to Organisation");
        cx.simulate_click(back.center(), gpui_kit::Modifiers::none());
        cx.run_until_parked();
        assert!(center.read_with(cx, |center, _| center.sharing_page()).is_none());
        assert_eq!(said.borrow().iter().filter(|event| *event == "closed").count(), 1);
        assert_eq!(*asked.lock().unwrap(), ["app contact@example.org"]);
    }

    #[gpui_kit::test]
    fn organisation_opens_an_app_draft_once_without_a_file(cx: &mut gpui_kit::TestAppContext) {
        let Bench { center, asked, cx, _watch, .. } = bench(cx, true, Value::Null);
        center.update_in(cx, |center, window, cx| center.open_organisation(window, cx));
        cx.run_until_parked();
        let page = center.read_with(cx, |center, _| center.sharing_page()).unwrap();
        page.update_in(cx, |page, window, cx| {
            page.type_email("contact@example.org", window, cx);
            page.invite_by_email(window, cx);
            assert_eq!(page.mode(), crate::sharing_page::Mode::Organisation);
            assert_eq!(page.prepared_summary().unwrap().0, "contact@example.org");
            page.present_prepared(false, window, cx);
        });
        cx.run_until_parked();
        assert_eq!(*asked.lock().unwrap(), ["app contact@example.org"]);
        page.update_in(cx, |page, window, cx| {
            page.invite_another(window, cx);
            page.type_email("offline@example.org", window, cx);
            page.invite_by_email(window, cx);
        });
        cx.run_until_parked();
        page.read_with(cx, |page, _| {
            assert_eq!(page.prepared_summary().unwrap().0, "offline@example.org");
            assert_eq!(page.shown_invite_error().unwrap().as_str(), "Aucune messagerie.");
        });
        assert_eq!(*asked.lock().unwrap(), ["app contact@example.org", "app offline@example.org"]);
    }

    #[gpui_kit::test]
    fn a_file_is_previewed_then_imported_into_the_vault_shown(cx: &mut gpui_kit::TestAppContext) {
        let Bench { center, asked, said, cx, _watch } = bench(cx, true, Value::Null);
        let family = Uuid::parse_str(FAMILY).unwrap();
        center.update_in(cx, |center, window, cx| center.open_import(Some(family), window, cx));
        cx.run_until_parked();
        let page = center.read_with(cx, |center, _| center.import_page()).unwrap();

        // Nothing is imported before a file was read.
        page.update_in(cx, |page, window, cx| page.import_file(window, cx));
        cx.run_until_parked();
        assert!(asked.lock().unwrap().is_empty());

        page.update_in(cx, |page, window, cx| page.use_file("/tmp/exemple/Chrome Passwords.csv".into(), window, cx));
        cx.run_until_parked();
        page.update_in(cx, |page, window, cx| page.import_file(window, cx));
        cx.run_until_parked();
        assert_eq!(*asked.lock().unwrap(), [format!("import /tmp/exemple/Chrome Passwords.csv into {FAMILY} delete=true")]);
        assert!(said.borrow().contains(&"3 importé(s).".to_string()));
        assert!(said.borrow().contains(&"changed".to_string()));
    }
}
