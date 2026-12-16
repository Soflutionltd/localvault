//! What the backend answers about vaults, their members and their invitations, read into plain
//! values, and the rules and texts the shipped app's `drawShareView()`, `drawVaultPage()` and
//! `drawPeopleSettings()` draw from them. Nothing here draws or touches a vault.

use std::sync::Arc;

use chrono::{Datelike, NaiveDate, NaiveDateTime, TimeZone, Timelike};
use serde_json::Value;
use vault_desktop_engine::Command;

use crate::engine::Engine;

/// The backend as the screens see it: one command in, its answer out. It blocks, so it is only
/// called off the window's thread.
pub type Backend = Arc<dyn Fn(Command) -> Result<Value, String> + Send + Sync>;

pub fn backend_of(engine: Engine) -> Backend {
    Arc::new(move |command| engine.run(command))
}

pub const NO_BACKEND: &str = "Le moteur n'est pas démarré : cette action est indisponible.";

fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_string()
}

fn flag(value: &Value, key: &str) -> bool {
    value[key].as_bool().unwrap_or(false)
}

/// In which apps a vault opens, and what AI agents may do in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Access {
    pub desktop: bool,
    pub mobile: bool,
    pub browser: bool,
    pub cli: bool,
    pub agents: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VaultInfo {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub description: String,
    pub personal: bool,
    /// This device's role: `admin` is the owner.
    pub role: String,
    pub can_manage: bool,
    pub shared: bool,
    pub access: Access,
    pub account_id: String,
    pub account_name: String,
}

impl VaultInfo {
    pub fn is_owner(&self) -> bool {
        matches!(self.role.as_str(), "admin" | "coowner")
    }
}

/// `list_vaults`: an app a vault does not name stays open, as in the shipped app.
pub fn vaults_of(answer: &Value) -> Vec<VaultInfo> {
    let open = |access: &Value, key: &str| access[key].as_bool() != Some(false);
    answer
        .as_array()
        .map(|vaults| {
            vaults
                .iter()
                .map(|vault| {
                    let access = &vault["access"];
                    let agents = access["agents"].as_str().filter(|agents| !agents.is_empty()).unwrap_or("write");
                    let account_id = text(vault, "account_id");
                    VaultInfo {
                        id: text(vault, "id"),
                        name: text(vault, "name"),
                        icon: text(vault, "icon"),
                        description: text(vault, "description"),
                        personal: vault["kind"] == "personal",
                        role: text(vault, "role"),
                        can_manage: flag(vault, "can_manage"),
                        shared: flag(vault, "shared"),
                        access: Access {
                            desktop: open(access, "desktop"),
                            mobile: open(access, "mobile"),
                            browser: open(access, "browser"),
                            cli: open(access, "cli"),
                            agents: agents.to_string(),
                        },
                        account_id: if account_id.is_empty() { "primary".into() } else { account_id },
                        account_name: text(vault, "account_name"),
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub ed25519: String,
    pub role: String,
    pub label: String,
    pub removed: bool,
    /// This very device.
    pub me: bool,
    /// Another device of the same account.
    pub own: bool,
    pub full_access: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MemberList {
    pub protected: bool,
    pub can_manage: bool,
    pub members: Vec<Member>,
}

pub fn members_of(answer: &Value) -> MemberList {
    MemberList {
        protected: flag(answer, "protected"),
        can_manage: flag(answer, "can_manage"),
        members: answer["members"]
            .as_array()
            .map(|members| {
                members
                    .iter()
                    .map(|member| Member {
                        ed25519: text(member, "ed25519"),
                        role: text(member, "role"),
                        label: text(member, "label"),
                        removed: flag(member, "removed"),
                        me: flag(member, "me"),
                        own: flag(member, "own"),
                        full_access: flag(member, "full_access"),
                    })
                    .collect()
            })
            .unwrap_or_default(),
    }
}

/// `roleLabel()` and `invitationRoleLabel()`: owners, then administrators, then the rest.
pub fn role_label(role: &str) -> &'static str {
    match role {
        "admin" | "coowner" | "owner" => "Propriétaire",
        "manager" => "Administrateur",
        "editor" => "Édition",
        "autofill" => "Remplissage seul",
        _ => "Lecture seule",
    }
}

fn rank(role: &str) -> usize {
    ["admin", "coowner", "owner", "manager", "editor", "readonly", "autofill"].iter().position(|known| *known == role).unwrap_or(usize::MAX)
}

/// The members still in the vault, the owner first.
pub fn visible_members(list: &MemberList) -> Vec<&Member> {
    let mut members: Vec<&Member> = list.members.iter().filter(|member| !member.removed).collect();
    // An unknown role sorts first in the shipped app (`indexOf` answers -1): kept the same.
    members.sort_by_key(|member| rank(&member.role).wrapping_add(1));
    members
}

pub fn member_name(member: &Member) -> String {
    if member.me {
        "Vous (cet appareil)".into()
    } else if member.label.is_empty() {
        "Autre appareil".into()
    } else {
        member.label.clone()
    }
}

const LIMITED_ROLES: [&str; 3] = ["editor", "readonly", "autofill"];
const OWNER_ROLES: [&str; 4] = ["manager", "editor", "readonly", "autofill"];

/// What the person looking at the list may do to one member.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MemberActions {
    None,
    /// Another device of the owner: only the owner removes it.
    DropDevice,
    /// A role to pick, the access to withdraw and, for an administrator, the vault to hand over.
    Manage { roles: Vec<String>, transfer: bool },
}

/// The rules of `renderMembers()`: the owner is untouchable, an administrator manages the
/// roles below its own. Co-ownership is never assigned from a single vault.
pub fn member_actions(list: &MemberList, is_owner: bool, member: &Member) -> MemberActions {
    if !list.can_manage || member.me {
        return MemberActions::None;
    }
    let company = list.members.iter().any(|m| !m.removed && m.role == "coowner");
    // Only a paired device can be detached. An independent owner is never a device to drop.
    if matches!(member.role.as_str(), "admin" | "coowner" | "owner") {
        return if is_owner && member.own && member.role != "coowner" {
            MemberActions::DropDevice
        } else {
            MemberActions::None
        };
    }
    let limited = LIMITED_ROLES.contains(&member.role.as_str());
    if list.protected && !is_owner && !limited {
        return MemberActions::None;
    }
    let choices: &[&str] = if list.protected && is_owner { &OWNER_ROLES } else { &LIMITED_ROLES };
    let mut roles: Vec<String> = choices.iter().map(|role| role.to_string()).collect();
    if !choices.contains(&member.role.as_str()) {
        roles.insert(0, member.role.clone());
    }
    MemberActions::Manage { roles, transfer: list.protected && !company && is_owner && member.role == "manager" }
}

/// The roles an invitation can give: administrator only from the owner.
pub fn invitation_roles(may_name_admin: bool) -> &'static [&'static str] {
    if may_name_admin { &OWNER_ROLES } else { &LIMITED_ROLES }
}

/// Only an owner inviting across the entire account can offer ownership.
pub fn organisation_roles(vaults: &[VaultInfo], target: &InviteTarget) -> &'static [&'static str] {
    match invited_vault(vaults, target) {
        Some(vault) if matches!(target, InviteTarget::AllVaults(_)) && vault.is_owner() => {
            &["coowner", "manager", "editor", "readonly", "autofill"]
        }
        Some(vault) => invitation_roles(vault.is_owner()),
        None => &[],
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JoinRequest {
    pub device_name: String,
    pub code: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SentInvitation {
    pub token: String,
    pub vault_id: String,
    pub email: String,
    pub role: String,
    pub expires_unix: i64,
    pub full_access: bool,
    /// Set once the person opened the invitation and asked to come in.
    pub requested: Option<JoinRequest>,
}

pub fn invitations_of(answer: &Value) -> Vec<SentInvitation> {
    answer["invitations"]
        .as_array()
        .map(|invitations| {
            invitations
                .iter()
                .map(|invite| SentInvitation {
                    token: text(invite, "token"),
                    vault_id: text(invite, "vault_id"),
                    email: text(invite, "email"),
                    role: text(invite, "role"),
                    expires_unix: invite["expires_unix"].as_i64().unwrap_or(0),
                    full_access: flag(invite, "full_access"),
                    requested: invite["requested"].as_object().map(|request| JoinRequest {
                        device_name: request.get("device_name").and_then(Value::as_str).unwrap_or_default().to_string(),
                        code: request.get("code").and_then(Value::as_str).unwrap_or_default().to_string(),
                    }),
                })
                .collect()
        })
        .unwrap_or_default()
}

const MONTHS: [&str; 12] = [
    "janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre", "novembre", "décembre",
];

/// `toLocaleDateString("fr-FR", { day: "numeric", month: "long" })`.
pub fn day_text(date: NaiveDate) -> String {
    format!("{} {}", date.day(), MONTHS[date.month0() as usize])
}

/// `toLocaleString("fr-FR", { dateStyle: "long", timeStyle: "short" })`.
pub fn moment_text(moment: NaiveDateTime) -> String {
    format!("{} {} à {:02}:{:02}", day_text(moment.date()), moment.year(), moment.hour(), moment.minute())
}

/// The day a moment in seconds falls on, on this computer's clock.
pub fn local_day(unix_seconds: i64) -> String {
    chrono::Local.timestamp_opt(unix_seconds, 0).single().map(|moment| day_text(moment.date_naive())).unwrap_or_default()
}

/// The day and time a moment in milliseconds falls on, on this computer's clock.
pub fn local_moment(unix_millis: i64) -> String {
    chrono::Local.timestamp_millis_opt(unix_millis).single().map(|moment| moment_text(moment.naive_local())).unwrap_or_default()
}

const FULL_ACCESS_ROLE: &str = "Administrateur de tous les coffres partagés";

/// What an invitation gives, in words.
pub fn invitation_gives(invite: &SentInvitation) -> &'static str {
    if !invite.full_access { return role_label(&invite.role); }
    match invite.role.as_str() {
        "coowner" => "Propriétaire de tous les coffres partagés actuels et futurs",
        "manager" => FULL_ACCESS_ROLE,
        "editor" => "Édition sur tous les coffres partagés de l’invitation",
        "autofill" => "Remplissage seul sur tous les coffres partagés de l’invitation",
        _ => "Lecture seule sur tous les coffres partagés de l’invitation",
    }
}

/// The second line of an invitation in "Invitations envoyées"; `until` is its last day.
pub fn sent_invitation_line(invite: &SentInvitation, until: &str) -> String {
    let gives = invitation_gives(invite);
    match &invite.requested {
        Some(request) => {
            let opened = if request.device_name.is_empty() { "ouverte".to_string() } else { format!("ouverte sur « {} »", request.device_name) };
            format!("{gives} · {opened} · code {}", request.code)
        }
        None => format!("{gives} · en attente, valable jusqu'au {until}"),
    }
}

/// What the person who invited reads before letting someone in from the list of a vault.
pub fn let_in_detail(invite: &SentInvitation, request: &JoinRequest, vault_name: &str) -> String {
    let outcome = if invite.role == "coowner" {
        "deviendra propriétaire de tous les coffres partagés actuels et futurs. Personne ne pourra lui retirer ce rôle".to_string()
    } else if invite.full_access && invite.role != "manager" {
        format!("aura le droit « {} » sur les coffres partagés à la date de l’invitation", role_label(&invite.role))
    } else if invite.full_access {
        "administrera tous vos coffres partagés, y compris ceux que vous créerez ensuite".to_string()
    } else {
        format!("rejoindra « {vault_name} » avec le rôle {}", role_label(&invite.role))
    };
    format!(
        "Un e-mail peut être transféré : avant d'accepter, demandez à {email} (par téléphone ou par message) le code d’invitation à 12 chiffres affiché dans LocalVault. Il doit être {code}. Ne demandez jamais son code 2FA à 6 chiffres. Si c'est bien le cas, cette personne {outcome}.",
        email = invite.email,
        code = request.code,
    )
}

/// What the person who invited reads when a join request arrives while they do something else.
pub fn join_request_detail(invite: &SentInvitation, request: &JoinRequest, vault_name: &str) -> String {
    let device = if request.device_name.is_empty() {
        "sur un appareil inconnu".to_string()
    } else {
        format!("sur l'appareil « {} »", request.device_name)
    };
    let purpose = if invite.role == "coowner" {
        "pour devenir propriétaire de tous les coffres partagés actuels et futurs, avec son propre 2FA. Aucun propriétaire ne pourra en retirer un autre".to_string()
    } else if invite.full_access && invite.role != "manager" {
        format!("pour accéder aux coffres partagés à la date de l’invitation avec le droit « {} »", role_label(&invite.role))
    } else if invite.full_access {
        "pour administrer tous vos coffres partagés, y compris ceux que vous créerez ensuite (là où elle avait un rôle plus bas ou avait été retirée, elle devient administratrice)".to_string()
    } else {
        format!("pour rejoindre « {vault_name} » avec le rôle {}", role_label(&invite.role))
    };
    let location = if invite.full_access {
        "Réglages > Organisation > Invitations en attente"
    } else {
        "les invitations en attente du coffre"
    };
    format!(
        "Elle a été ouverte {device}, {purpose}. Un e-mail peut être transféré : avant d'accepter, demandez à {email} (par téléphone ou par message) le code d’invitation à 12 chiffres affiché dans LocalVault. Il doit être {code}. Ne demandez jamais son code 2FA à 6 chiffres. Si le code d’invitation diffère, fermez cette fenêtre et refusez la demande dans {location}.",
        email = invite.email,
        code = request.code,
    )
}

/// What the person reads after `create_email_invitation`.
pub fn invitation_sent_toast(answer: &Value) -> String {
    if flag(answer, "retry") {
        return answer["error"].as_str().unwrap_or("Rouvrez l’invitation en attente.").into();
    }
    let file = answer["file_name"].as_str().unwrap_or_default();
    if flag(answer, "composed") && flag(answer, "attached") {
        "Vérifiez le destinataire et la pièce jointe dans votre messagerie avant l’envoi.".into()
    } else if flag(answer, "composed") {
        format!("Glissez le fichier « {file} » dans le brouillon avant l’envoi.")
    } else {
        answer["error"].as_str().filter(|problem| !problem.is_empty())
            .unwrap_or("Messagerie indisponible. Vérifiez votre application de messagerie par défaut.").into()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transfer {
    pub account_id: String,
    pub transfer_id: String,
    pub vault_id: String,
    pub vault_name: String,
    pub from_label: String,
    pub to_label: String,
    pub due_at: i64,
    pub state: String,
    pub direction: String,
}

/// `list_vault_transfers`, kept to the hand-overs still under way.
pub fn transfers_of(answer: &Value) -> Vec<Transfer> {
    answer
        .as_array()
        .map(|transfers| {
            transfers
                .iter()
                .map(|transfer| Transfer {
                    account_id: text(transfer, "account_id"),
                    transfer_id: text(transfer, "transfer_id"),
                    vault_id: text(transfer, "vault_id"),
                    vault_name: text(transfer, "vault_name"),
                    from_label: text(transfer, "from_label"),
                    to_label: text(transfer, "to_label"),
                    due_at: transfer["due_at"].as_i64().unwrap_or(0),
                    state: text(transfer, "state"),
                    direction: text(transfer, "direction"),
                })
                .filter(|transfer| transfer.state == "offered" || transfer.state == "accepted")
                .collect()
        })
        .unwrap_or_default()
}

/// The sentence of one hand-over; `due` is the moment it takes place.
pub fn transfer_text(transfer: &Transfer, due: &str) -> String {
    let from = if transfer.from_label.is_empty() { "Un administrateur" } else { &transfer.from_label };
    let to = if transfer.to_label.is_empty() { "la personne choisie" } else { &transfer.to_label };
    let (name, offered) = (&transfer.vault_name, transfer.state == "offered");
    match transfer.direction.as_str() {
        "incoming" if offered => format!("{from} veut vous confier « {name} » : vous en deviendrez le propriétaire et {from} en sortira."),
        "incoming" => format!("Vous avez accepté. « {name} » vous sera confié au plus tôt le {due}."),
        "outgoing" if offered => format!("Transfert de « {name} » à {to} : en attente de son accord."),
        "outgoing" => format!("{to} a accepté. Le transfert de « {name} » aura lieu le {due}. Vous pouvez encore l'annuler."),
        _ => format!("Transfert de « {name} » à {to} en cours."),
    }
}

/// A vault this device asked to join and still waits for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Joined {
    pub vault_id: String,
    pub vault_name: String,
    pub inviter_label: String,
    pub code: String,
}

pub fn joined_of(answer: &Value) -> Vec<Joined> {
    answer["invitations"]
        .as_array()
        .map(|joined| {
            joined
                .iter()
                .map(|joined| Joined {
                    vault_id: text(joined, "vault_id"),
                    vault_name: text(joined, "vault_name"),
                    inviter_label: text(joined, "inviter_label"),
                    code: text(joined, "code"),
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn joined_text(joined: &Joined) -> String {
    format!(
        "En attente de l'accord de {} pour rejoindre « {} ». Comparez ce code d’invitation avec la personne qui vous invite par un autre canal : {}. Ne lui donnez jamais votre code personnel à 6 chiffres. Le coffre apparaîtra dès que votre demande sera acceptée.",
        joined.inviter_label, joined.vault_name, joined.code
    )
}

/// An invitation file opened on this computer, not answered yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingInvitation {
    pub vault_name: String,
    pub inviter_label: String,
    pub inviter_device_name: String,
    pub signature: String,
    pub screen_account_id: String,
    pub role: String,
    pub expires_unix: i64,
}

/// `pending_invitation_file`: the invitation, nothing, or why its file cannot be read.
pub fn pending_of(answer: &Value) -> Result<Option<PendingInvitation>, String> {
    if let Some(problem) = answer["error"].as_str() {
        return Err(problem.to_string());
    }
    if !answer["vault_name"].is_string() {
        return Ok(None);
    }
    Ok(Some(PendingInvitation {
        vault_name: text(answer, "vault_name"),
        inviter_label: text(answer, "inviter_label"),
        inviter_device_name: text(answer, "inviter_device_name"),
        signature: text(answer, "signature"),
        screen_account_id: text(answer, "screen_account_id"),
        role: text(answer, "role"),
        expires_unix: answer["expires_unix"].as_i64().unwrap_or(0),
    }))
}

pub fn pending_text(pending: &PendingInvitation, until: &str) -> String {
    if pending.role == "coowner" {
        return format!("{} vous invite à devenir propriétaire des coffres partagés de l’entreprise. Utilisez un compte dédié avec votre propre 2FA. Les futurs coffres partagés que vous créerez seront aussi accessibles aux autres propriétaires. Invitation valable jusqu’au {until}.", pending.inviter_label);
    }
    format!(
        "{} vous invite avec le rôle {}. Votre demande part vers son appareil « {} » : le coffre apparaîtra ici dès que votre demande sera acceptée. Invitation valable jusqu'au {until}.",
        pending.inviter_label,
        role_label(&pending.role),
        pending.inviter_device_name
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountInfo {
    pub organization: bool,
    pub touch_id: bool,
    pub id: String,
    pub name: String,
    pub email: String,
    pub has_totp: bool,
}

/// What `status` tells the sharing screens.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub accounts: Vec<AccountInfo>,
    pub biometric: bool,
    pub biometric_label: String,
    pub active_account_id: String,
    pub mcp_enabled: bool,
    /// The vaults AI agents may read while LocalVault is locked.
    pub agent_open_vaults: Vec<String>,
}

pub fn status_of(answer: &Value) -> Status {
    let settings = &answer["settings"];
    let label = text(answer, "biometric_short_label");
    Status {
        accounts: answer["accounts"]
            .as_array()
            .map(|accounts| {
                accounts
                    .iter()
                    .map(|account| AccountInfo {
                        organization: account["account_type"] == "organization",
                        touch_id: flag(account, "touch_id"),
                        id: text(account, "id"),
                        name: text(account, "name"),
                        email: text(account, "email").trim().to_string(),
                        has_totp: flag(account, "has_totp_guard"),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        biometric: flag(answer, "biometric_supported"),
        biometric_label: if label.is_empty() { "Touch ID".into() } else { label },
        active_account_id: answer["screen_account_id"].as_str().map(str::to_owned)
            .unwrap_or_else(|| text(settings, "active_account_id")),
        mcp_enabled: flag(settings, "mcp_enabled"),
        agent_open_vaults: settings["agent_open_vaults"]
            .as_array()
            .map(|open| open.iter().map(|entry| text(entry, "vault_id")).collect())
            .unwrap_or_default(),
    }
}

impl Status {
    pub fn organization(&self, id: &str) -> bool {
        self.account(id).is_some_and(|account| account.organization)
    }

    pub fn account(&self, id: &str) -> Option<&AccountInfo> {
        let id = if id.is_empty() { "primary" } else { id };
        self.accounts.iter().find(|account| account.id == id)
    }

    /// A page can be pinned to a different account than the global active one.
    pub(crate) fn invitation_sender(&self, vault: Option<&VaultInfo>, vaults: &[VaultInfo]) -> Option<InvitationSender> {
        let source = vault.or_else(|| vaults.first().filter(|_| !several_accounts(vaults)));
        let id = source.map_or(self.active_account_id.as_str(), |v| v.account_id.as_str());
        let account = self.account(id).filter(|a| !a.email.is_empty())?;
        Some(InvitationSender {
            name: mail_label(&account.name),
            email: mail_label(&account.email),
            business: account.organization,
        })
    }

    /// The address the account invites from; empty until the person gave one.
    pub fn email_of(&self, account_id: &str) -> String {
        self.account(account_id).map(|account| account.email.clone()).unwrap_or_default()
    }
}

/// `isValidLocalEmail()`: `/^[^\s@]+@[^\s@]+\.[^\s@]{2,}$/`.
pub fn is_valid_email(raw: &str) -> bool {
    let clean = raw.trim();
    if clean.chars().any(char::is_whitespace) || clean.matches('@').count() != 1 {
        return false;
    }
    let Some((local, domain)) = clean.split_once('@') else {
        return false;
    };
    let Some((host, ending)) = domain.rsplit_once('.') else {
        return false;
    };
    !local.is_empty() && !host.is_empty() && ending.chars().count() >= 2
}

/// The LocalVault page of the Lobby Suite site, with every download.
pub const IPHONE_URL: &str = "https://apps.apple.com/app/id6846352307";
pub const DOWNLOAD_PAGE: &str = "https://lobby.antoinep-templates.workers.dev/apps/localvault";
/// The LocalVault extension on the Chrome Web Store, for Chrome, Brave and Edge.
pub const CHROME_WEB_STORE_URL: &str = "https://chromewebstore.google.com/detail/localvault/dklehdpjfphipppijcanlfhklnammneb";

pub struct EmailText {
    pub subject: String,
    pub body: String,
}

/// Names are user input. Keep headers on one line and reserve the attachment
/// placeholder for the engine, which replaces it when preparing the draft.
fn mail_label(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ").replace(char::is_control, "").replace("{file}", "file")
}

pub(crate) struct InvitationSender {
    name: String,
    email: String,
    business: bool,
}

impl InvitationSender {
    fn display_name(&self) -> &str {
        if self.name.is_empty() { &self.email } else { &self.name }
    }

    pub(crate) fn localized_email(&self, locale: &str, invitation: Option<(&str, bool, &str)>) -> EmailText {
        if !matches!(locale, "es" | "it" | "de" | "pt") {
            return match invitation {
                Some((name, all, role)) => self.vault_email(name, all, locale == "fr", role),
                None => self.app_email(locale == "fr"),
            };
        }
        let text = |key| crate::language::translated(key, locale);
        let intro = text(if self.business {
            "I’d like to invite you to join my business account"
        } else {
            "I’d like to invite you to join my personal account"
        });
        let name = self.display_name();
        let mut lines = vec![text("Hello,").to_owned(), String::new(), format!("{intro} «{name}».")];
        if let Some((vault, all, role)) = invitation {
            let scope = match (all, role) {
                (true, "manager" | "coowner") => text("Current and future shared vaults").to_owned(),
                (true, _) => text("Existing shared vaults only").to_owned(),
                (false, _) => format!("{} «{}»", text("Vault"), mail_label(vault)),
            };
            lines.push(format!("{} · {scope}", text(role_label(role))));
            if all && role == "coowner" {
                lines.push(text("Use a dedicated account with your own authenticator.").to_owned());
            }
        } else {
            lines.push(text("This invitation does not grant access to any vault.").to_owned());
        }
        lines.extend([String::new(), text("1. Download LocalVault for Windows, Mac or Linux.").to_owned(), DOWNLOAD_PAGE.to_owned()]);
        if invitation.is_some() {
            lines.extend([
                text("2. Open the attachment “{file}”.").to_owned(),
                text("3. Sign in or register with this email address and send your request.").to_owned(),
                text("4. Call me to confirm the 12-digit invitation code. Never share your 2FA code.").to_owned(),
                String::new(),
                text("The invitation expires seven days after creation.").to_owned(),
            ]);
        } else {
            lines.push(text("2. Register with this email address.").to_owned());
        }
        EmailText { subject: format!("{} · {name}", text("LocalVault invitation")), body: lines.join("\n") }
    }

    fn account(&self, french: bool) -> String {
        let name = self.display_name();
        match (french, self.business) {
            (true, true) => format!("mon compte entreprise « {name} »"),
            (true, false) => format!("mon compte personnel « {name} »"),
            (false, true) => format!("my business account “{name}”"),
            (false, false) => format!("my personal account “{name}”"),
        }
    }

    // Leave the signature to the mail client, including when the draft is copied.
    fn message(french: bool, subject: String, content: String) -> EmailText {
        let greeting = if french { "Bonjour," } else { "Hello," };
        EmailText { subject, body: format!("{greeting}\n\n{content}") }
    }

    fn download_step(french: bool) -> String {
        let instruction = if french {
            "1. Téléchargez LocalVault pour Windows, Mac ou Linux."
        } else {
            "1. Download LocalVault for Windows, Mac or Linux."
        };
        format!("{instruction}\n{DOWNLOAD_PAGE}")
    }

    pub(crate) fn vault_email(&self, vault_name: &str, all_vaults: bool, french: bool, role: &str) -> EmailText {
        let account = self.account(french);
        let vault = mail_label(vault_name);
        let file = "{file}";
        if french {
            let access = match (all_vaults, role) {
                (true, "coowner") => "Vous deviendrez propriétaire de tous les coffres partagés actuels et futurs. Utilisez un compte dédié à ce partage avec votre propre application 2FA.".into(),
                (true, "manager") => "Vous aurez le rôle d’administrateur sur tous les coffres partagés actuels et futurs.".into(),
                (true, _) => format!("Vous aurez le droit « {} » sur tous les coffres partagés à la date de cette invitation.", role_label(role)),
                (false, _) => format!("Vous aurez le niveau d’accès « {} » sur le coffre « {vault} ».", role_label(role)),
            };
            let scope = if all_vaults { "aux coffres partagés" } else { "à un coffre" };
            return Self::message(true, format!("Invitation LocalVault · {}", self.display_name()), [
                format!("Je vous invite à utiliser LocalVault pour accéder {scope} de {account}."),
                access,
                String::new(),
                Self::download_step(true),
                format!("2. Une fois LocalVault installé, double-cliquez sur le fichier joint « {file} »."),
                "3. Connectez-vous ou créez votre compte avec cette adresse e-mail, puis cliquez sur « Envoyer ma demande ».".into(),
                "4. Communiquez-moi par téléphone le code d’invitation à 12 chiffres affiché dans LocalVault pour que je confirme votre accès. Ne partagez jamais votre code 2FA.".into(),
                String::new(),
                "L’invitation expire 7 jours après sa création.".into(),
            ].join("\n"));
        }
        let access = match role {
            "coowner" => "owner", "manager" => "administrator", "editor" => "edit", "autofill" => "autofill-only", _ => "read-only",
        };
        let scope = match (all_vaults, role) {
            (true, "coowner") => "You will be an owner of all current and future shared vaults. Use a dedicated account for this shared access with your own authenticator.".into(),
            (true, "manager") => "You will be an administrator of all current and future shared vaults.".into(),
            (true, _) => format!("You will have {access} access to all vaults shared as of the date of this invitation."),
            (false, _) => format!("You will have {access} access to the “{vault}” vault."),
        };
        let target = if all_vaults { "the shared vaults" } else { "a vault" };
        Self::message(false, format!("LocalVault invitation · {}", self.display_name()), [
            format!("I'd like to invite you to use LocalVault to access {target} in {account}."),
            scope,
            String::new(),
            Self::download_step(false),
            format!("2. Once LocalVault is installed, double-click the attached file “{file}”."),
            "3. Sign in or create your account with this email address, then click “Envoyer ma demande” (Send my request).".into(),
            "4. Call me with the 12-digit invitation code shown in LocalVault so I can approve your access. Never share your 2FA code.".into(),
            String::new(),
            "This invitation expires 7 days after its creation.".into(),
        ].join("\n"))
    }

    pub(crate) fn app_email(&self, french: bool) -> EmailText {
        let account = self.account(french);
        if french {
            return Self::message(true, format!("Installer LocalVault · {}", self.display_name()), [
                format!("Je vous invite à installer LocalVault pour que je puisse ensuite partager avec vous des coffres de {account}."),
                "Cette invitation ne donne encore accès à aucun coffre.".into(),
                String::new(),
                Self::download_step(true),
                "2. Créez votre compte avec cette adresse e-mail.".into(),
            ].join("\n"));
        }
        Self::message(false, format!("Install LocalVault · {}", self.display_name()), [
            format!("I'd like to invite you to install LocalVault so I can share vaults from {account} with you later."),
            "This invitation does not give you access to any vaults yet.".into(),
            String::new(),
            Self::download_step(false),
            "2. Create your account with this email address.".into(),
        ].join("\n"))
    }
}

/// One row of "Personnes de vos coffres": a person, the vaults shared with them and the
/// invitations still waiting for them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Person {
    pub name: String,
    /// The vault's identifier, its label, and what the person has or waits for there.
    pub places: Vec<(String, String, String)>,
    /// Where the person administers every shared vault: the vault and the key of the device.
    pub everywhere: Vec<(String, String)>,
}

impl Person {
    pub fn line(&self) -> String {
        self.places.iter().map(|(_, vault, what)| format!("{vault} : {what}")).collect::<Vec<_>>().join(" · ")
    }

    /// The vaults the row offers to open, each once, in the order they were met.
    pub fn vaults(&self) -> Vec<&str> {
        let mut seen = Vec::new();
        for (id, ..) in &self.places {
            if !seen.contains(&id.as_str()) {
                seen.push(id.as_str());
            }
        }
        seen
    }

    /// Each device key to withdraw once, with a vault it is known in.
    pub fn keys_to_withdraw(&self) -> Vec<(String, String)> {
        let mut seen: Vec<(String, String)> = Vec::new();
        for (vault, key) in &self.everywhere {
            if !seen.iter().any(|(_, known)| known == key) {
                seen.push((vault.clone(), key.clone()));
            }
        }
        seen
    }
}

/// The name a vault goes by in a list: with its account when several are open.
pub fn vault_label(vault: &VaultInfo, several_accounts: bool) -> String {
    if several_accounts {
        format!("{} ({})", vault.name, if vault.account_name.is_empty() { crate::language::tr("Account") } else { &vault.account_name })
    } else {
        vault.name.clone()
    }
}

pub fn several_accounts(vaults: &[VaultInfo]) -> bool {
    vaults.iter().any(|vault| vault.account_id != vaults[0].account_id)
}

/// `drawPeople()`: one row per person, whatever the case of their name. A person's own devices
/// are not other people.
pub fn people(vaults: &[VaultInfo], members: &[(String, Vec<Member>)], invitations: &[SentInvitation], day: impl Fn(i64) -> String) -> Vec<Person> {
    let several = several_accounts(vaults);
    let mut people: Vec<Person> = Vec::new();
    let mut place = |name: &str, vault: &VaultInfo, what: String| -> usize {
        let index = people.iter().position(|person| person.name.to_lowercase() == name.to_lowercase()).unwrap_or_else(|| {
            people.push(Person { name: name.to_string(), places: Vec::new(), everywhere: Vec::new() });
            people.len() - 1
        });
        people[index].places.push((vault.id.clone(), vault_label(vault, several), what));
        index
    };
    let mut everywhere: Vec<(usize, String, String)> = Vec::new();
    for (vault_id, list) in members {
        let Some(vault) = vaults.iter().find(|vault| vault.id == *vault_id) else {
            continue;
        };
        for member in list.iter().filter(|member| !member.me && !member.own && !member.removed) {
            let name = if member.label.is_empty() { "Personne sans nom" } else { &member.label };
            let index = place(name, vault, role_label(&member.role).to_string());
            if member.full_access && member.role == "manager" {
                everywhere.push((index, vault.id.clone(), member.ed25519.clone()));
            }
        }
    }
    for invite in invitations {
        let Some(vault) = vaults.iter().find(|vault| vault.id == invite.vault_id) else {
            continue;
        };
        let what = format!("{}, invitation en attente jusqu'au {}", invitation_gives(invite), day(invite.expires_unix));
        place(&invite.email, vault, what);
    }
    for (index, vault, key) in everywhere {
        people[index].everywhere.push((vault, key));
    }
    people
}

/// What can be chosen in "Coffre" when inviting from the Organisation page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InviteTarget {
    /// Only the app: no vault is shared yet.
    AppOnly,
    Vault(String),
    /// Every shared vault the account owns, as an administrator.
    AllVaults(String),
}

/// The choices of "Coffre", in the order of the shipped app, with their labels.
pub fn invite_targets(vaults: &[VaultInfo]) -> Vec<(InviteTarget, String)> {
    let several = !vaults.is_empty() && several_accounts(vaults);
    let manageable: Vec<&VaultInfo> = vaults.iter().filter(|vault| !vault.personal && vault.can_manage).collect();
    use crate::language::tr;
    let mut targets = vec![(InviteTarget::AppOnly, tr("App only, no vault access").to_string())];
    targets.extend(manageable.iter().map(|vault| (InviteTarget::Vault(vault.id.clone()), vault_label(vault, several))));
    let mut owners: Vec<&str> = Vec::new();
    for vault in manageable.iter().filter(|vault| vault.is_owner()) {
        if owners.contains(&vault.account_id.as_str()) {
            continue;
        }
        owners.push(&vault.account_id);
        let scope = format!("{} · {}", tr("General"), tr("All shared vaults"));
        let label = if several {
            format!(
                "{scope} ({})",
                if vault.account_name.is_empty() { crate::language::tr("Account") } else { &vault.account_name }
            )
        } else {
            scope
        };
        targets.push((InviteTarget::AllVaults(vault.account_id.clone()), label));
    }
    targets
}

/// The vault an invitation file names: the chosen one, or the first one the account owns when
/// the person is to administer them all.
pub fn invited_vault<'a>(vaults: &'a [VaultInfo], target: &InviteTarget) -> Option<&'a VaultInfo> {
    let mut manageable = vaults.iter().filter(|vault| !vault.personal && vault.can_manage);
    match target {
        InviteTarget::AppOnly => None,
        InviteTarget::Vault(id) => manageable.find(|vault| vault.id == *id),
        InviteTarget::AllVaults(account) => manageable.find(|vault| vault.is_owner() && vault.account_id == *account),
    }
}

/// A recipient already in the anchor vault would dismiss the whole invitation as a duplicate.
/// The label is a UI hint only. The store authorizes the actual device keys at acceptance.
pub fn shared_invitation_anchor<'a>(
    vaults: &'a [VaultInfo], members: &[(String, Vec<Member>)], account: &str, email: &str,
) -> Option<&'a VaultInfo> {
    vaults.iter().find(|vault| {
        !vault.personal && vault.can_manage && vault.is_owner() && vault.account_id == account
            && !members.iter().any(|(id, list)| id == &vault.id && list.iter().any(|person| {
                !person.removed && person.label.trim().eq_ignore_ascii_case(email.trim())
            }))
    })
}

/// Decodes the picture of a vault stored as `data:image/…;base64,…`: its format and its bytes.
pub fn photo_bytes(icon: &str) -> Option<(&'static str, Vec<u8>)> {
    let (format, encoded) = [("jpeg", "data:image/jpeg;base64,"), ("png", "data:image/png;base64,"), ("webp", "data:image/webp;base64,")]
        .into_iter()
        .find_map(|(format, prefix)| icon.strip_prefix(prefix).map(|encoded| (format, encoded)))?;
    let mut bytes = Vec::with_capacity(encoded.len() * 3 / 4);
    let (mut bits, mut held) = (0u32, 0u32);
    for character in encoded.bytes().filter(|byte| *byte != b'=' && !byte.is_ascii_whitespace()) {
        let six = match character {
            b'A'..=b'Z' => character - b'A',
            b'a'..=b'z' => character - b'a' + 26,
            b'0'..=b'9' => character - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = (bits << 6) | u32::from(six);
        held += 6;
        if held >= 8 {
            held -= 8;
            bytes.push((bits >> held) as u8);
            bits &= (1 << held) - 1;
        }
    }
    Some((format, bytes))
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;
    use serde_json::json;

    use super::{
        InviteTarget, MemberActions, Status, day_text, InvitationSender, invitation_sent_toast, invitations_of, invite_targets,
        invited_vault, is_valid_email, join_request_detail, member_actions, members_of, moment_text, pending_of, people, photo_bytes,
        sent_invitation_line, status_of, transfer_text, transfers_of, vaults_of, visible_members,
    };

    fn vaults() -> serde_json::Value {
        json!([
            { "id": "p", "name": "Personnel", "kind": "personal", "role": "admin", "can_manage": true, "account_id": "primary", "account_name": "Camille" },
            { "id": "f", "name": "Famille", "kind": "shared", "role": "admin", "can_manage": true, "shared": true,
              "access": { "desktop": true, "mobile": false, "browser": true, "cli": true, "agents": "read" },
              "account_id": "primary", "account_name": "Camille", "description": "Les comptes de la maison" },
            { "id": "a", "name": "Association", "kind": "shared", "role": "editor", "can_manage": false, "shared": true,
              "account_id": "primary", "account_name": "Camille" },
        ])
    }

    fn member(key: &str, role: &str, label: &str) -> serde_json::Value {
        json!({ "ed25519": key, "role": role, "label": label, "removed": false, "me": false, "own": false, "full_access": false })
    }

    #[test]
    fn vaults_are_read_with_the_apps_they_open_in() {
        let vaults = vaults_of(&vaults());
        assert_eq!(vaults.len(), 3);
        assert!(vaults[0].personal && vaults[0].access.mobile && vaults[0].access.agents == "write");
        assert!(!vaults[1].access.mobile && vaults[1].access.agents == "read" && vaults[1].is_owner());
        assert_eq!(vaults[1].description, "Les comptes de la maison");
        assert!(!vaults[2].can_manage && !vaults[2].is_owner());
        assert!(vaults_of(&json!({ "error": "x" })).is_empty());
    }

    #[test]
    fn the_owner_is_untouchable_and_an_administrator_manages_the_roles_below() {
        let mut me = member("k0", "admin", "");
        me["me"] = json!(true);
        let mut gone = member("k9", "editor", "parti@exemple.fr");
        gone["removed"] = json!(true);
        let mut paired = member("k1", "admin", "");
        paired["own"] = json!(true);
        let list = members_of(&json!({
            "protected": true,
            "can_manage": true,
            "members": [member("k3", "readonly", "lea@exemple.fr"), gone, member("k2", "manager", "noe@exemple.fr"), me, paired],
        }));
        let shown = visible_members(&list);
        assert_eq!(shown.iter().map(|member| member.ed25519.as_str()).collect::<Vec<_>>(), ["k0", "k1", "k2", "k3"]);

        // The owner: nothing on itself, its other devices can go, an administrator can be handed the vault.
        assert_eq!(member_actions(&list, true, shown[0]), MemberActions::None);
        assert_eq!(member_actions(&list, true, shown[1]), MemberActions::DropDevice);
        assert_eq!(
            member_actions(&list, true, shown[2]),
            MemberActions::Manage { roles: ["manager", "editor", "readonly", "autofill"].map(String::from).to_vec(), transfer: true }
        );
        // An administrator: neither the owner nor another administrator, only the roles below.
        assert_eq!(member_actions(&list, false, shown[1]), MemberActions::None);
        assert_eq!(member_actions(&list, false, shown[2]), MemberActions::None);
        assert_eq!(
            member_actions(&list, false, shown[3]),
            MemberActions::Manage { roles: ["editor", "readonly", "autofill"].map(String::from).to_vec(), transfer: false }
        );
        // Someone who does not manage the vault changes nobody.
        let mut reader = list.clone();
        reader.can_manage = false;
        assert_eq!(member_actions(&reader, false, shown[3]), MemberActions::None);
        // An older vault without protection never names a second owner.
        let mut old = list.clone();
        old.protected = false;
        assert_eq!(member_actions(&old, true, shown[1]), MemberActions::DropDevice);
        assert_eq!(
            member_actions(&old, true, shown[3]),
            MemberActions::Manage { roles: ["editor", "readonly", "autofill"].map(String::from).to_vec(), transfer: false }
        );
    }

    #[test]
    fn organisation_offers_ownership_first_only_for_all_shared_vaults() {
        let mut vaults = vaults_of(&vaults());
        let all = InviteTarget::AllVaults("primary".into());
        let single = InviteTarget::Vault("f".into());
        for actor in ["admin", "coowner"] {
            vaults[1].role = actor.into();
            let roles = super::organisation_roles(&vaults, &all);
            assert_eq!(roles, ["coowner", "manager", "editor", "readonly", "autofill"]);
            assert_eq!(roles.iter().map(|role| super::role_label(role)).collect::<Vec<_>>(),
                ["Propriétaire", "Administrateur", "Édition", "Lecture seule", "Remplissage seul"]);
            assert_eq!(super::organisation_roles(&vaults, &single), &roles[1..]);
        }
        vaults[1].role = "manager".into();
        assert!(super::organisation_roles(&vaults, &all).is_empty());
        assert_eq!(super::organisation_roles(&vaults, &single), ["editor", "readonly", "autofill"]);
    }

    #[test]
    fn no_independent_owner_can_be_removed_or_demoted() {
        for role in ["admin", "coowner", "owner"] {
            let mut owner = member("k1", role, "owner@example.invalid");
            owner["full_access"] = json!(true);
            let list = members_of(&json!({
                "protected": true, "can_manage": true, "members": [owner, member("k2", "manager", "")]
            }));
            assert_eq!(super::role_label(role), "Propriétaire");
            for actor_is_owner in [false, true] {
                assert_eq!(member_actions(&list, actor_is_owner, &list.members[0]), MemberActions::None);
            }
            assert!(matches!(member_actions(&list, true, &list.members[1]), MemberActions::Manage { .. }));
            let people = people(&vaults_of(&vaults()), &[("f".into(), list.members)], &[], |_| String::new());
            assert!(people.iter().find(|p| p.name == "owner@example.invalid").unwrap().keys_to_withdraw().is_empty());
        }
    }

    #[test]
    fn invitations_tell_what_they_give_and_who_opened_them() {
        let sent = invitations_of(&json!({ "invitations": [
            { "token": "t1", "vault_id": "f", "email": "lea@exemple.fr", "role": "readonly", "expires_unix": 0, "full_access": false, "requested": null },
            { "token": "t2", "vault_id": "f", "email": "noe@exemple.fr", "role": "manager", "expires_unix": 0, "full_access": true,
              "requested": { "device_name": "Mac de Noé", "requested_unix": 1, "code": "482 107 851 304" } },
        ]}));
        assert_eq!(sent_invitation_line(&sent[0], "12 mars"), "Lecture seule · en attente, valable jusqu'au 12 mars");
        assert_eq!(
            sent_invitation_line(&sent[1], "12 mars"),
            "Administrateur de tous les coffres partagés · ouverte sur « Mac de Noé » · code 482 107 851 304"
        );
        let request = sent[1].requested.clone().unwrap();
        let detail = join_request_detail(&sent[1], &request, "Famille");
        assert!(detail.starts_with("Elle a été ouverte sur l'appareil « Mac de Noé », pour administrer tous vos coffres partagés"));
        assert!(detail.contains("Il doit être 482 107 851 304."));
        assert!(detail.contains("Ne demandez jamais son code 2FA à 6 chiffres"));
        let mut limited = sent[1].clone();
        limited.role = "readonly".into();
        let confirmation = join_request_detail(&limited, &request, "Famille");
        assert!(confirmation.contains("Lecture seule"));
        assert!(!confirmation.contains("administrer") && !confirmation.contains("Famille"));
        for french in [true, false] {
            let sender = InvitationSender { name: "Camille".into(), email: "test@example.com".into(), business: false };
            let text = sender.vault_email("Famille", true, french, "readonly");
            assert!(text.body.contains(if french { "Lecture seule" } else { "read-only" }));
            assert!(!text.body.contains("administ") && !text.body.contains("Famille"));
        }
    }

    #[test]
    fn dates_read_as_in_french() {
        let day = NaiveDate::from_ymd_opt(2026, 3, 1).unwrap();
        assert_eq!(day_text(day), "1 mars");
        assert_eq!(moment_text(day.and_hms_opt(9, 5, 0).unwrap()), "1 mars 2026 à 09:05");
        assert_eq!(day_text(NaiveDate::from_ymd_opt(2026, 12, 14).unwrap()), "14 décembre");
    }

    #[test]
    fn transfers_under_way_say_who_waits_for_whom() {
        let transfers = transfers_of(&json!([
            { "transfer_id": "1", "vault_id": "f", "vault_name": "Famille", "from_label": "", "to_label": "noe@exemple.fr", "due_at": 0, "state": "offered", "direction": "outgoing" },
            { "transfer_id": "2", "vault_id": "a", "vault_name": "Association", "from_label": "lea@exemple.fr", "to_label": "", "due_at": 0, "state": "accepted", "direction": "incoming" },
            { "transfer_id": "3", "vault_id": "a", "vault_name": "Association", "state": "done", "direction": "incoming" },
        ]));
        assert_eq!(transfers.len(), 2);
        assert_eq!(transfer_text(&transfers[0], "demain"), "Transfert de « Famille » à noe@exemple.fr : en attente de son accord.");
        assert_eq!(transfer_text(&transfers[1], "demain"), "Vous avez accepté. « Association » vous sera confié au plus tôt le demain.");
    }

    #[test]
    fn people_are_gathered_across_vaults_with_their_waiting_invitations() {
        let vaults = vaults_of(&vaults());
        let mut everywhere = member("k2", "manager", "Noe@exemple.fr");
        everywhere["full_access"] = json!(true);
        let mut mine = member("k5", "admin", "Mon iPhone");
        mine["own"] = json!(true);
        let lists = vec![
            ("f".to_string(), members_of(&json!({ "members": [member("k1", "editor", "lea@exemple.fr"), everywhere.clone(), mine] })).members),
            ("a".to_string(), members_of(&json!({ "members": [everywhere, member("k7", "readonly", "")] })).members),
        ];
        let sent = invitations_of(&json!({ "invitations": [
            { "token": "t1", "vault_id": "a", "email": "lea@exemple.fr", "role": "editor", "expires_unix": 5, "full_access": false },
            { "token": "t3", "vault_id": "gone", "email": "x@exemple.fr", "role": "editor", "expires_unix": 5 },
        ]}));
        let people = people(&vaults, &lists, &sent, |_| "12 mars".into());
        assert_eq!(people.iter().map(|person| person.name.as_str()).collect::<Vec<_>>(), ["lea@exemple.fr", "Noe@exemple.fr", "Personne sans nom"]);
        assert_eq!(people[0].line(), "Famille : Édition · Association : Édition, invitation en attente jusqu'au 12 mars");
        assert_eq!(people[0].vaults(), ["f", "a"]);
        assert!(people[0].everywhere.is_empty());
        // The same key met in two vaults is withdrawn once.
        assert_eq!(people[1].everywhere.len(), 2);
        assert_eq!(people[1].keys_to_withdraw(), [("f".to_string(), "k2".to_string())]);
    }

    #[test]
    fn localized_invitations_keep_the_attachment_and_role_scope() {
        use super::{role_label, DOWNLOAD_PAGE};
        let sender = InvitationSender { name: "Studio North".into(), email: "studio@example.org".into(), business: true };
        for code in ["es", "de", "pt", "it"] {
            let text = |key| crate::language::translated(key, code);
            let app = sender.localized_email(code, None);
            assert!(!app.body.contains("{file}"));
            assert!(app.body.contains(text("This invitation does not grant access to any vault.")));
            for role in ["coowner", "manager", "editor", "readonly", "autofill"] {
                let draft = sender.localized_email(code, Some(("Test {file}", true, role)));
                assert_eq!(draft.body.matches("{file}").count(), 1);
                assert!(draft.body.contains(text(role_label(role))));
                assert!(draft.body.contains(DOWNLOAD_PAGE));
                assert_eq!(draft.body.contains(text("Current and future shared vaults")), matches!(role, "manager" | "coowner"));
            }
            let single = sender.localized_email(code, Some(("Studio {file}", false, "editor")));
            assert_eq!(single.body.matches("{file}").count(), 1);
            assert!(single.body.contains("Studio file"));
        }
    }

    #[test]
    fn an_invitation_names_a_vault_the_app_alone_or_every_owned_vault() {
        let vaults = vaults_of(&vaults());
        let targets = invite_targets(&vaults);
        assert_eq!(
            targets.iter().map(|(_, label)| label.as_str()).collect::<Vec<_>>(),
            ["App only, no vault access", "Famille", "General · All shared vaults"]
        );
        let mut first = vaults.iter().find(|v| v.id == "f").unwrap().clone();
        first.account_name = "North".into();
        let mut second = first.clone();
        second.id = "s".into();
        second.account_id = "second".into();
        second.account_name = "South".into();
        let both = invite_targets(&[first, second]);
        let scopes = both.iter().filter(|(target, _)| matches!(target, InviteTarget::AllVaults(_)))
            .map(|(_, label)| label.as_str()).collect::<Vec<_>>();
        assert_eq!(scopes, ["General · All shared vaults (North)", "General · All shared vaults (South)"]);
        assert_eq!(invited_vault(&vaults, &targets[0].0), None);
        assert_eq!(invited_vault(&vaults, &targets[2].0).map(|vault| vault.id.as_str()), Some("f"));
        // A vault this device does not manage, or the Personal one, is never invited to.
        assert_eq!(invited_vault(&vaults, &InviteTarget::Vault("a".into())), None);
        assert_eq!(invited_vault(&vaults, &InviteTarget::Vault("p".into())), None);
    }

    #[test]
    fn a_known_employee_gets_an_invitation_for_a_missing_vault_in_the_right_account() {
        let mut vaults = vaults_of(&vaults());
        let known = members_of(&json!({"members": [member("key", "readonly", "staff@example.org")]}));
        let members = vec![("f".to_string(), known.members)];
        let anchor = |list: &[super::VaultInfo]| super::shared_invitation_anchor(
            list, &members, "primary", "STAFF@example.org",
        ).map(|vault| vault.id.clone());
        assert_eq!(anchor(&vaults), None);
        let mut next = vaults.iter().find(|v| v.id == "f").unwrap().clone();
        next.id = "new".to_owned();
        next.account_id = "other".to_owned();
        vaults.push(next.clone());
        assert_eq!(anchor(&vaults), None);
        next.id = "new-primary".to_owned();
        next.account_id = "primary".to_owned();
        vaults.push(next);
        assert_eq!(anchor(&vaults).as_deref(), Some("new-primary"));
    }

    #[test]
    fn invitations_leave_signatures_to_the_mail_client_and_keep_a_plain_download_link() {
        let sender = InvitationSender { name: "Studio".into(), email: "studio@example.org".into(), business: true };
        for french in [true, false] {
            for mail in [
                sender.app_email(french),
                sender.vault_email("Team", false, french, "editor"),
                sender.vault_email("Team", true, french, "manager"),
                sender.vault_email("Team", true, french, "coowner"),
            ] {
                assert_eq!(mail.body.matches("Studio").count(), 1);
                assert_eq!(mail.body.lines().filter(|line| *line == super::DOWNLOAD_PAGE).count(), 1);
                for unwanted in ["studio@example.org", "Bien à vous", "Best regards", "coffre Personnel", "Personal vault", "<a "] {
                    assert!(!mail.body.contains(unwanted));
                }
            }
        }
    }

    #[test]
    fn business_invites_describe_the_actual_scope_and_separate_the_two_codes() {
        let sender = InvitationSender { name: "Atelier Horizon".into(), email: "equipe@example.org".into(), business: true };
        for french in [true, false] {
            let label = if french { "mon compte entreprise « Atelier Horizon »" } else { "my business account “Atelier Horizon”" };
            let app = sender.app_email(french);
            assert!(app.subject.contains("Atelier Horizon") && app.body.contains(label));
            assert!(app.body.contains(if french { "aucun coffre" } else { "any vaults yet" }));
            assert!(!app.body.contains("{file}") && !app.body.contains("7 "));
            for role in ["coowner", "manager", "editor", "autofill", "readonly"] {
                let text = sender.vault_email("Internal anchor", true, french, role);
                assert!(text.subject.contains("Atelier Horizon") && text.body.contains(label));
                assert!(!text.body.contains("Internal anchor"));
                assert_eq!(text.body.matches("{file}").count(), 1);
                assert!(text.body.contains("12") && text.body.contains("2FA"));
                assert!(text.body.ends_with(if french { "7 jours après sa création." } else { "7 days after its creation." }));
                assert_eq!(text.body.contains(if french { "actuels et futurs" } else { "current and future" }), matches!(role, "manager" | "coowner"));
                assert_eq!(text.body.contains(if french { "votre propre application" } else { "your own authenticator" }), role == "coowner");
            }
        }
    }

    #[test]
    fn coownership_does_not_change_the_senders_account_type() {
        let sender = InvitationSender { name: "Camille".into(), email: "camille@example.org".into(), business: false };
        for french in [true, false] {
            let text = sender.vault_email("Famille", true, french, "coowner");
            assert!(text.body.contains(if french { "Vous deviendrez propriétaire" } else { "You will be an owner" }));
            assert!(text.body.contains(if french { "mon compte personnel" } else { "my personal account" }));
            assert!(!text.body.contains(if french { "entreprise" } else { "business" }));
        }
    }

    #[test]
    fn the_source_account_follows_the_vault_or_the_pinned_page() {
        let status = status_of(&json!({
            "accounts": [
                {"id":"primary", "name":"Camille", "email":"camille@example.org"},
                {"id":"team-demo", "account_type":"organization", "name":"Atelier\r\nHorizon {file}", "email":"team@example.org"},
                {"id":"empty", "name":"   ", "email":"guest@example.org"}
            ],
            "settings":{"active_account_id":"primary"}
        }));
        let vaults = vaults_of(&json!([{"account_id":"team-demo"}, {"account_id":"primary"}]));
        let sender = status.invitation_sender(vaults.first(), &vaults).unwrap();
        assert!(sender.business);
        assert!(!status.invitation_sender(None, &vaults).unwrap().business);
        let text = sender.vault_email("Test {file}", false, true, "editor");
        assert!(text.subject.contains("Atelier Horizon") && !text.subject.contains(['\r', '\n', '{']));
        assert_eq!(text.body.matches("{file}").count(), 1);
        assert!(text.body.contains("Édition") && !text.body.contains("Camille"));
        assert_eq!(status.invitation_sender(None, &vaults[..1]).unwrap().email, "team@example.org");
        assert_eq!(status.invitation_sender(None, &vaults).unwrap().email, "camille@example.org");
        let blank = vaults_of(&json!([{"account_id":"empty"}]));
        let fallback = status.invitation_sender(None, &blank).unwrap().app_email(true);
        assert!(fallback.subject.contains("guest@example.org"));
        assert_eq!(fallback.body.matches("guest@example.org").count(), 1);
    }

    #[test]
    fn the_invitation_message_follows_the_language_and_what_is_shared() {
        let sender = InvitationSender { name: "Camille".into(), email: "camille@exemple.fr".into(), business: false };
        let french = sender.vault_email("Famille", false, true, "manager");
        assert_eq!(french.subject, "Invitation LocalVault · Camille");
        assert!(french.body.contains("à un coffre de mon compte personnel « Camille »."));
        assert!(french.body.contains("« Administrateur » sur le coffre « Famille »."));
        assert!(french.body.contains("double-cliquez sur le fichier joint « {file} »"));
        assert!(french.body.ends_with("L’invitation expire 7 jours après sa création."));
        let english = sender.vault_email("Famille", true, false, "manager");
        assert!(english.body.contains("Envoyer ma demande"));
        assert!(english.body.contains("7 days after its creation"));
        assert!(french.body.contains("7 jours après sa création"));
        assert_eq!(
            invitation_sent_toast(&json!({"retry": true, "composed": false, "error": "Courly indisponible."})),
            "Courly indisponible."
        );
        assert!(english.body.contains("You will be an administrator of all current and future shared vaults."));
        assert_eq!(
            invitation_sent_toast(&json!({ "composed": true, "attached": false, "file_name": "Famille.lvinvite" })),
            "Glissez le fichier « Famille.lvinvite » dans le brouillon avant l’envoi."
        );
        assert_eq!(
            invitation_sent_toast(&json!({ "composed": false, "file_name": "Famille.lvinvite" })),
            "Messagerie indisponible. Vérifiez votre application de messagerie par défaut."
        );
    }

    #[test]
    fn addresses_statuses_pending_files_and_photos_are_read() {
        assert!(is_valid_email(" camille@exemple.fr "));
        assert!(!is_valid_email("camille@exemple"));
        assert!(!is_valid_email("camille martin@exemple.fr"));
        assert!(!is_valid_email("@exemple.fr"));
        assert!(!is_valid_email("camille@exemple.f"));

        let status: Status = status_of(&json!({
            "accounts": [{ "id": "primary", "name": "Camille", "email": " camille@exemple.fr ", "has_totp_guard": true }],
            "biometric_supported": true,
            "settings": { "active_account_id": "", "mcp_enabled": true, "agent_open_vaults": [{ "vault_id": "f" }] },
        }));
        assert_eq!(status.email_of(""), "camille@exemple.fr");
        assert!(status.account("primary").unwrap().has_totp && status.biometric && status.mcp_enabled);
        assert_eq!(status.biometric_label, "Touch ID");
        assert_eq!(status.agent_open_vaults, ["f"]);

        assert_eq!(pending_of(&json!(null)), Ok(None));
        assert_eq!(pending_of(&json!({ "error": "Invitation expirée" })), Err("Invitation expirée".into()));
        let pending = pending_of(&json!({ "vault_name": "Famille", "inviter_label": "lea@exemple.fr", "inviter_device_name": "Mac de Léa", "role": "editor", "expires_unix": 9 }));
        assert_eq!(pending.unwrap().unwrap().inviter_device_name, "Mac de Léa");

        assert_eq!(photo_bytes("data:image/png;base64,TG9jYWxWYXVsdA=="), Some(("png", b"LocalVault".to_vec())));
        assert_eq!(photo_bytes("fluent:key"), None);
        assert_eq!(photo_bytes("data:image/png;base64,***"), None);
    }
}
