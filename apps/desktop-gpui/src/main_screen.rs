//! The main screen once the vault is open: the sidebar, the list of entries and the detail of the
//! selected one. Every size and colour is copied from the web build's `drawApp()` and `app.css`.


use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{Datelike, Local, TimeZone};
use gpui_kit::component::input::{Escape, Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use include_dir::{Dir, include_dir};
use uuid::Uuid;
use vault_core::security::SecurityAuditReport;
use vault_core::{CardNetwork, Item, ItemKind, Store, VaultKind, audit_items, list_line, totp_now};
use zeroize::Zeroizing;

mod account_scope;
mod watch;
mod vault_order;
mod attachments;
mod media;
mod welcome;
mod tutorials;
mod history;
mod search;
use crate::templates::{Template, ALL, MARKER, FieldSlot, field_slot};
mod collections;
mod entry_views;
mod insights;
mod shortcuts;
mod icons;
mod links;
mod markdown;
pub(crate) mod passkeys;
mod system;
mod transfer;
mod item_actions;

use crate::accounts_page::{AccountsEvent, AccountsPage, Start};
use crate::devices_page::{DevicesEvent, DevicesPage};
use crate::engine::Engine;
use crate::settings_page::{OpenAccount, SettingsEvent, SettingsPage};
use crate::center::{Center, CenterEvent};
use crate::share_data::backend_of;
use crate::share_ui::SHARE_ICON;
use crate::sharing_page::Tab;
use crate::editor::{EditorEvent, EditorVault, ItemEditor, ItemPicker, PickerEvent, bare_input};
use crate::settings::Settings;
use crate::vault::Vault;
use crate::ui::{
    accent_color, accent_hover_color, ACTIVE_ALPHA, AMBER, detail_color, surface_color, subtle_color, window_color,
    BORDER_ALPHA, BORDER_STRONG_ALPHA, ButtonTone, danger_color, FONT_MONO, FONT_SANS, HOVER_ALPHA, ink_color,
    secondary_color, tertiary_color, SLATE, neutral_tint, column_popover_shadow, icon, icon_button, paths,
    card_discs, popover_shadow, rgba_hex, ring, shadow, small_button, tracked,
};

static VAULT_ICONS: Dir<'_> = include_dir!("$CARGO_MANIFEST_DIR/../desktop/ui/icons/fluent");

actions!(localvault, [LockVault, OpenSettings]);

/// The pilot shows one account; the shipped app reads its name from the settings.
/// The name shown for the pilot's demo vault, which belongs to no account.
const DEMO_ACCOUNT_NAME: &str = "Démonstration";
const CLIPBOARD_CLEAR_SECONDS: u64 = 90;
const TRASH_DAYS: u64 = 30;
const MASK: &str = "••••••••••••";

pub enum MainEvent {
    AccountsChanged,
    Signup,
    Lock,
    /// Another account of this computer is to be shown: this one closes, that one is unlocked.
    ShowAccount(String),
}

#[derive(Clone, PartialEq, Eq)]
enum Nav {
    All,
    General,
    Favorites,
    Quick(shortcuts::Quick),
    /// The security page, then the entries one of its cards points at.
    Watchtower,
    Issue(Issue),
    Vault(Uuid),
    Tag(SharedString),
    Archived,
    Trash,
}

/// `Aide`: where the other pieces of LocalVault are found. Same addresses as the web build.
const HELP_LINKS: [(&str, &str); 3] = [
    ("Installer l'extension du navigateur", "https://chromewebstore.google.com/detail/localvault/dklehdpjfphipppijcanlfhklnammneb"),
    ("Télécharger LocalVault pour un autre appareil", "https://lobby.antoinep-templates.workers.dev/apps/localvault"),    ("Nous contacter", "mailto:contact@soflution.com"),
];

/// The keys this window answers to, as the help menu lists them.
const SHORTCUTS: [(&str, &str); 2] = [("Verrouiller", "⇧⌘L"), ("Fermer un menu", "Échap")];

/// What a card of the security page counts.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Issue {
    Leaked,
    Incident,
    Reused,
    Weak,
    TwoFactor,
    Http,
    Old,
    Passkey,
}

const ISSUES: [Issue; 8] =
    [Issue::Leaked, Issue::Incident, Issue::Reused, Issue::Weak, Issue::Old, Issue::TwoFactor, Issue::Passkey, Issue::Http];

impl Issue {
    fn title(self) -> &'static str {
        match self {
            Self::Leaked => "Mots de passe divulgués",
            Self::Incident => "Comptes à vérifier",
            Self::Reused => "Réutilisés",
            Self::Weak => "Faibles",
            Self::TwoFactor => "2FA disponible",
            Self::Http => "Sites en http",
            Self::Old => "Inchangés 1 an",
            Self::Passkey => "Clés d'accès possibles",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::Leaked => paths::MINUS_CIRCLE,
            Self::Incident => paths::SHIELD,
            Self::Reused => paths::USERS,
            Self::Weak => paths::LOCK,
            Self::TwoFactor => paths::SHIELD,
            Self::Http => paths::WIFI,
            Self::Old => paths::ARCHIVE,
            Self::Passkey => paths::TOUCH,
        }
    }

    fn tint(self) -> u32 {
        match self {
            Self::Leaked | Self::Reused | Self::Weak => 0xff3b30,
            Self::TwoFactor => 0x8e5cf6,
            Self::Http | Self::Old | Self::Incident => AMBER,
            Self::Passkey => accent_color(),
        }
    }
}

/// One thing worth doing first, with what it gives back to the score.
struct Action {
    issue: Issue,
    /// The entry to open; none when several entries are concerned.
    item: Option<Uuid>,
    title: SharedString,
    detail: SharedString,
    /// Points of the score won once it is done.
    gain: f32,
}

/// What the security page shows: the report of the core, then what this window works out
/// from the entries in use.
#[derive(Default)]
struct Audit {
    report: SecurityAuditReport,
    dismissed: HashSet<String>,
    /// Passwords from the strongest to the weakest: strong, good, medium, weak.
    strengths: [usize; 4],
    /// Out of a hundred passwords, how many are used once. None without a password.
    unique_percent: Option<u32>,
    /// Out of a hundred logins, how many hold their two-factor code. None without a login.
    two_factor_percent: Option<u32>,
    /// How long ago the entries were last changed, on average.
    average_age_days: Option<u64>,
    /// Entries with a password that have not changed for a year.
    old_ids: Vec<String>,
    /// Logins without a passkey on a site the Passkeys Directory lists.
    passkey_ids: Vec<String>,
    incident_ids: Vec<String>,
    incidents: HashMap<Uuid, String>,
    /// The score of each vault that holds a login.
    vault_scores: Vec<(Uuid, u32)>,
    /// The three things that give the most back to the score.
    actions: Vec<Action>,
    /// The score of the last days it was kept for, oldest first, as (day, score).
    history: Vec<(u64, u32)>,
}

/// Where the search for passwords seen in known leaks stands. It is off until the person turns
/// it on: it sends the first five characters of each password's fingerprint to a public service.
#[derive(Clone, PartialEq)]
enum Leaks {
    Off,
    Ready,
    Checking,
    Checked,
    Failed(SharedString),
}

impl Audit {
    fn ids(&self, issue: Issue) -> &[String] {
        match issue {
            Issue::Leaked => &self.report.breached_ids,
            Issue::Incident => &self.incident_ids,
            Issue::Reused => &self.report.reused_ids,
            Issue::Weak => &self.report.weak_ids,
            Issue::TwoFactor => &self.report.two_fa_available_ids,
            Issue::Http => &self.report.insecure_http_ids,
            Issue::Old => &self.old_ids,
            Issue::Passkey => &self.passkey_ids,
        }
    }
}

const YEAR_MS: u64 = 365 * 24 * 60 * 60 * 1000;

/// What the score loses, before it is rounded: the same weights as `compute_security_score`,
/// so the gain of one action can be told even when it is under a point.
fn score_loss(total: u32, breached: usize, weak: usize, reused: usize, two_factor: usize) -> f32 {
    if total == 0 {
        return 0.;
    }
    let total = total as f32;
    (breached as f32 * 60.).min(60.) + (weak as f32 * 35. + reused as f32 * 35. + two_factor as f32 * 20.) / total
}

/// The security report of the entries in use. The check against known leaks needs the network
/// and is not run here: the page shows what the vault alone tells. `record` keeps today's score
/// in the history: left out while the leaks are still unknown, so a day never holds a score
/// counted without them next to days counted with them.
fn read_audit(store: &Store, breached: &HashMap<Uuid, u64>, record: bool) -> Result<Audit, String> {
    read_audit_with(store, breached, record, &watch::Feeds::default())
}

fn read_audit_with(store: &Store, breached: &HashMap<Uuid, u64>, record: bool, feeds: &watch::Feeds) -> Result<Audit, String> {
    let unreadable = |err: vault_core::Error| format!("Coffre illisible : {err}");
    let items = readable_items(store, false).map_err(unreadable)?;
    let dismissed: HashSet<String> = store.list_dismissed_alerts().map_err(unreadable)?.into_iter().collect();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis() as u64);
    let mut audit = audit_of(&items, now, breached, &dismissed, feeds);
    if record {
        // The history is local and secondary: a vault that cannot be written today (full disk,
        // file in use) still opens and still shows the days it already holds.
        let _ = store.record_security_score(now / 86_400_000, audit.report.score);
    }
    audit.history = store.security_score_history(30).map_err(unreadable)?;
    Ok(audit)
}

fn audit_of(items: &[Item], now: u64, breached: &HashMap<Uuid, u64>, dismissed: &HashSet<String>, feeds: &watch::Feeds) -> Audit {
    let report = audit_items(items, breached, Some(&feeds.totp.sites), dismissed);
    let secrets: Vec<&Item> = items.iter().filter(|item| !item.archived && !item.deleted && !item.password.is_empty()).collect();

    let mut strengths = [0usize; 4];
    let mut groups: HashMap<&str, Vec<&Item>> = HashMap::new();
    let mut old_ids = Vec::new();
    let mut ages = 0u64;
    for item in &secrets {
        if let Some(strength) = password_strength(&item.password) {
            let rank = match strength.label {
                "Fort" => 0,
                "Bon" => 1,
                "Moyen" => 2,
                _ => 3,
            };
            strengths[rank] += 1;
        }
        groups.entry(item.password.as_str()).or_default().push(item);
        let age = now.saturating_sub(item.updated.ts);
        ages += age / 86_400_000;
        if age >= YEAR_MS {
            old_ids.push(item.id.to_string());
        }
    }
    let percent = |part: usize, whole: usize| (whole > 0).then(|| (part * 100 / whole) as u32);
    let logins: Vec<&Item> = items.iter().filter(|item| !item.archived && !item.deleted && item.kind == ItemKind::Login).collect();

    let weak = &report.weak_ids;
    let now_loss = score_loss(
        report.total_logins,
        report.breached_ids.len(),
        weak.len(),
        report.reused_ids.len(),
        report.two_fa_available_ids.len(),
    );
    let loss_after = |leaks_fixed: usize, weak_fixed: usize, reused_fixed: usize, two_factor_fixed: usize| {
        score_loss(
            report.total_logins,
            report.breached_ids.len() - leaks_fixed,
            weak.len() - weak_fixed,
            report.reused_ids.len() - reused_fixed,
            report.two_fa_available_ids.len() - two_factor_fixed,
        )
    };
    let title = |item: &Item| if item.title.trim().is_empty() { "Élément sans titre".to_string() } else { item.title.trim().to_string() };
    let mut actions = Vec::new();
    let mut shared: HashSet<Uuid> = HashSet::new();
    for group in groups.values().filter(|group| group.len() > 1) {
        shared.extend(group.iter().map(|item| item.id));
        let counted = group.iter().filter(|item| report.reused_ids.contains(&item.id.to_string())).count();
        let weak_too = group.iter().filter(|item| weak.contains(&item.id.to_string())).count();
        let mut names: Vec<String> = group.iter().map(|item| title(item)).collect();
        names.sort();
        let more = names.len().saturating_sub(3);
        names.truncate(3);
        let mut label = names.join(", ");
        if more > 0 {
            label.push_str(&format!(" et {more} de plus"));
        }
        actions.push(Action {
            issue: Issue::Reused,
            item: None,
            title: label.into(),
            detail: format!("Le même mot de passe sur {} éléments", group.len()).into(),
            gain: now_loss - loss_after(0, weak_too, counted, 0),
        });
    }
    for item in &secrets {
        let id = item.id.to_string();
        if let Some(seen) = breached.get(&item.id).filter(|_| report.breached_ids.contains(&id)) {
            actions.push(Action {
                issue: Issue::Leaked,
                item: Some(item.id),
                title: title(item).into(),
                detail: if *seen > 1 {
                    format!("Mot de passe vu {seen} fois dans des fuites de données").into()
                } else {
                    "Mot de passe vu dans une fuite de données".into()
                },
                // The score caps what leaks cost: each leaked password carries an equal share of
                // it, or the second one would look free to fix.
                gain: (now_loss - loss_after(report.breached_ids.len(), 0, 0, 0)) / report.breached_ids.len() as f32,
            });
        }
        if weak.contains(&id) && !shared.contains(&item.id) {
            actions.push(Action {
                issue: Issue::Weak,
                item: Some(item.id),
                title: title(item).into(),
                detail: "Mot de passe faible".into(),
                gain: now_loss - loss_after(0, 1, 0, 0),
            });
        }
        if report.two_fa_available_ids.contains(&id) {
            actions.push(Action {
                issue: Issue::TwoFactor,
                item: Some(item.id),
                title: title(item).into(),
                detail: "2FA proposée par le site, pas enregistrée ici".into(),
                gain: now_loss - loss_after(0, 0, 0, 1),
            });
        }
    }
    actions.sort_by(|a, b| b.gain.total_cmp(&a.gain).then_with(|| a.title.cmp(&b.title)));
    actions.truncate(3);

    let mut vault_ids: Vec<Uuid> = items.iter().map(|item| item.vault_id).collect();
    vault_ids.sort();
    vault_ids.dedup();
    let vault_scores = vault_ids
        .into_iter()
        .filter_map(|vault| {
            let own: Vec<Item> = items.iter().filter(|item| item.vault_id == vault).cloned().collect();
            let report = audit_items(&own, breached, Some(&feeds.totp.sites), dismissed);
            (report.total_logins > 0).then_some((vault, report.score))
        })
        .collect();

    let incidents: HashMap<_,_> = logins.iter().filter_map(|item| {
        if feeds.incidents.sites.is_empty() { return None; }
        feeds.incidents.incident(&item.urls).map(|date| (item.id, date))
    }).collect();
    Audit {
        incident_ids: incidents.keys().map(Uuid::to_string).collect(),
        incidents,
        strengths,
        unique_percent: percent(groups.values().filter(|group| group.len() == 1).count(), secrets.len()),
        two_factor_percent: percent(logins.iter().filter(|item| item.totp_uri.is_some()).count(), logins.len()),
        average_age_days: (!secrets.is_empty()).then(|| ages / secrets.len() as u64),
        old_ids,
        passkey_ids: logins
            .iter()
            .filter(|item| item.passkeys.is_empty() && item.urls.iter().any(|url| vault_core::tfa_directory::lookup_passkey_with_overlay(url, Some(&feeds.passkeys.sites)).is_some()))
            .map(|item| item.id.to_string())
            .collect(),
        vault_scores,
        actions,
        history: Vec::new(),
        dismissed: dismissed.clone(),
        report,
    }
}

/// `SORT_MODES`: the order of the list. The two by date put a month above each group.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SortMode {
    UpdatedDesc,
    UpdatedAsc,
    CreatedDesc,
    CreatedAsc,
    TitleAsc,
    TitleDesc,
    FavoritesFirst,
    Expiration,
}

const SORT_MODES: [(SortMode, &str); 8] = [
    (SortMode::UpdatedDesc, "Date de modification (récent → ancien)"),
    (SortMode::UpdatedAsc, "Date de modification (ancien → récent)"),
    (SortMode::CreatedDesc, "Date de création (récent → ancien)"),
    (SortMode::CreatedAsc, "Date de création (ancien → récent)"),
    (SortMode::TitleAsc, "Titre (A → Z)"),
    (SortMode::TitleDesc, "Titre (Z → A)"),
    (SortMode::FavoritesFirst, "Favoris en premier"),
    (SortMode::Expiration, "Expiration date"),
];

impl SortMode {
    fn groups_by_month(self) -> bool {
        !matches!(self, Self::TitleAsc | Self::TitleDesc | Self::FavoritesFirst | Self::Expiration)
    }

    /// `itemTimestampForSort()`: the date this order reads, also the one of its month headers.
    fn date(self, row: &ItemRow) -> u64 {
        match self {
            Self::CreatedDesc | Self::CreatedAsc => row.created_at,
            _ => row.updated_at,
        }
    }

    /// `compareDesktopItems()`.
    fn compare(self, a: &ItemRow, b: &ItemRow) -> std::cmp::Ordering {
        let by_title = fold(&a.title).cmp(&fold(&b.title));
        match self {
            Self::Expiration => (a.expiry.is_none(), a.expiry).cmp(&(b.expiry.is_none(), b.expiry)).then(by_title),
            Self::TitleAsc => by_title,
            Self::TitleDesc => by_title.reverse(),
            Self::FavoritesFirst => b.favorite.cmp(&a.favorite).then(by_title),
            Self::UpdatedDesc | Self::CreatedDesc => self.date(b).cmp(&self.date(a)).then(by_title),
            Self::UpdatedAsc | Self::CreatedAsc => self.date(a).cmp(&self.date(b)).then(by_title),
        }
    }
}

/// The menu open over the screen, one at a time.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Popover {
    Item(item_actions::Target),
    Sidebar(Option<Template>),
    AddShortcut,
    Alerts(Uuid),
    Categories,
    Sort,
    Account,
    Help,
}

struct VaultRow {
    id: Uuid,
    writable: bool,
    agents: vault_core::AgentAccess,
    name: SharedString,
    icon: Option<Arc<Image>>,
    personal: bool,
    shared: bool,
}

// This identifies an edit, even when two devices write in the same millisecond.
// No password or password digest is kept to validate a late response.
pub(crate) type Revision = (u64, u32, [u8; 32]);

fn password_revision(item: &Item) -> Option<Revision> {
    (!item.archived && !item.deleted && !item.password.is_empty())
        .then_some((item.updated.ts, item.updated.counter, item.updated.actor))
}

struct ItemRow {
    revision: Revision,
    hosts: Vec<String>,
    password_revision: Option<Revision>,
    id: Uuid,
    vault_id: Uuid,
    template: Template,
    kind: ItemKind,
    title: String,
    /// What the list shows under the title, as every app of LocalVault tells it; empty when
    /// the entry has nothing to tell it apart by.
    subtitle: String,
    /// The payment network of a card whose number names one.
    card_network: Option<CardNetwork>,
    first_url: String,
    search: search::Search,
    /// What the filter of the list reads: title, identifier, sites and tags, in lower case.
    filter_text: String,
    tags: Vec<String>,
    favorite: bool,
    archived: bool,
    deleted: bool,
    deleted_at: Option<u64>,
    updated_at: u64,
    /// When the entry was first written; the date of its last change when the vault does not say.
    created_at: u64,
    has_passkey: bool,
    has_totp: bool,
    expiry: Option<chrono::NaiveDate>,
}

/// Per-category drafts live only until the creation sheet closes.
struct Creation {
    picker: Entity<ItemPicker>,
    drafts: HashMap<&'static str, Entity<ItemEditor>>,
    _subscription: Subscription,
}

/// The window shown over the main screen to add or change an entry.
enum Modal {
    Item(Box<item_actions::Dialog>),
    Media(Box<media::MediaImport>),
    Editor(Entity<ItemEditor>),
    Transfer(Box<transfer::Transfer>),
}

/// An opened vault and what its lists show. Only that is kept in memory; the secrets of an
/// entry are read when it is selected.
pub struct Snapshot {
    vault: Vault,
    vaults: Vec<VaultRow>,
    items: Vec<ItemRow>,
    audit: Audit,
    account_name: SharedString,
    /// The account this vault belongs to; the demo vault belongs to none.
    account_id: Option<String>,
    engine: Option<Engine>,
}

impl Snapshot {
    /// The same vault, as the one of this account of the computer.
    pub fn identified(mut self, account_id: &str) -> Self {
        self.account_id = Some(account_id.to_string());
        self
    }

    /// The same vault, with the backend its settings are saved through.
    pub fn with_engine(mut self, engine: Engine) -> Self {
        self.engine = Some(engine);
        self
    }


    /// The same vault, shown under the name of the account it belongs to.
    pub fn named(mut self, account_name: &str) -> Self {
        self.account_name = SharedString::from(account_name.to_string());
        self
    }

    /// A vault that stays on this computer.
    pub fn read(store: Store) -> Result<Self, String> {
        Self::of(Vault::local(store))
    }

    pub fn of(vault: Vault) -> Result<Self, String> {
        let (vaults, items, audit) = {
            let store = vault.store();
            (read_vaults(&store)?, read_items(&store)?, read_audit(&store, &HashMap::new(), !Settings::load().hibp_breach_check_enabled)?)
        };
        Ok(Self { vaults, items, audit, vault, account_name: DEMO_ACCOUNT_NAME.into(), account_id: None, engine: None })
    }
}

fn read_vaults(store: &Store) -> Result<Vec<VaultRow>, String> {
    let unreadable = |err: vault_core::Error| format!("Coffre illisible : {err}");
    let shared = store.vaults_shared_with_others().map_err(unreadable)?;
    let writable: HashSet<_> = store.list_vaults().map_err(unreadable)?.into_iter()
        .filter(|vault| vault.role.can_write()).map(|vault| vault.id).collect();
    Ok(store
        .member_vaults()
        .map_err(unreadable)?
        .into_iter()
        .map(|vault| {
            let personal = vault.kind == VaultKind::Personal;
            VaultRow {
                id: vault.id,
                writable: writable.contains(&vault.id),
                agents: vault.access.agents,
                icon: vault_icon(&vault.icon, vault.id, personal),
                name: vault.name.into(),
                personal,
                shared: shared.contains(&vault.id),
            }
        })
        .collect())
}

// The browser may fill credentials that desktop views must never expose.
fn readable_item(store: &Store, id: Uuid) -> vault_core::Result<Item> {
    let item = store.get_item_any(id)?;
    if !store.vault_role(item.vault_id)?.can_reveal_secret() {
        return Err(vault_core::Error::AccessDenied);
    }
    Ok(item)
}

fn readable_items(store: &Store, include_hidden: bool) -> vault_core::Result<Vec<Item>> {
    let allowed: HashSet<_> = store.list_vaults()?.into_iter()
        .filter(|vault| vault.role.can_reveal_secret())
        .map(|vault| vault.id)
        .collect();
    let mut items = store.list_all_items()?;
    if include_hidden {
        items.extend(store.list_archived_items()?);
        items.extend(store.list_deleted_items()?);
    }
    items.retain(|item| allowed.contains(&item.vault_id));
    Ok(items)
}

/// Every entry the lists can show: the current ones, the archive and the bin.
fn read_items(store: &Store) -> Result<Vec<ItemRow>, String> {
    let unreadable = |err: vault_core::Error| format!("Coffre illisible : {err}");
    let items = readable_items(store, true).map_err(unreadable)?;
    let created = store.item_created_timestamps().map_err(unreadable)?;
    Ok(items
        .into_iter()
        .map(|item| {
            let created_at = created.get(&item.id).copied().filter(|at| *at > 0);
            item_row(item, created_at)
        })
        .collect())
}

pub struct MainScreen {
    icons: icons::Icons,
    vault: Vault,
    audit: Audit,
    /// How many times each password was seen in known leaks, as the last search told.
    breached: HashMap<Uuid, u64>,
    checked_revisions: HashMap<Uuid, Revision>,
    watch: watch::Watch,
    leak_request: Option<Uuid>,
    leaks: Leaks,
    vaults: Vec<VaultRow>,
    items: Vec<ItemRow>,
    account_name: SharedString,
    nav: Nav,
    selected: Option<Uuid>,
    detail: Option<Item>,
    timeline: Option<Vec<vault_core::ItemEvent>>,
    timeline_request: Option<Uuid>,
    last_use: Option<vault_core::security::ActivityEvent>,
    revealed: HashSet<SharedString>,
    links: links::Links,
    journal: insights::Journal,
    check_health: bool,
    search: Entity<InputState>,
    results_scroll: ScrollHandle,
    focus: FocusHandle,
    empty_art: Arc<Image>,
    toast: Option<SharedString>,
    toast_generation: u64,
    modal: Option<Modal>,
    creation: Option<Creation>,
    /// A text file of an entry, read over the screen.
    attachment_preview: Option<attachments::AttachmentPreview>,
    /// A secret shown in large type over the screen.
    large_type: Option<entry_views::LargeType>,
    /// The QR code of the Wi-Fi entry that is shown.
    wifi_qr: entry_views::WifiQr,
    engine: Option<Engine>,
    /// The settings, shown over the whole screen while they are open.
    organization_account: bool,
    settings: Option<(Entity<SettingsPage>, Subscription)>,
    /// The account shown, none for the demo vault, and the other accounts of this computer.
    account_id: Option<String>,
    avatar: crate::avatar::Avatar,
    account_rows: Vec<account_scope::AccountRow>,
    origins: account_scope::Origins,
    sessions: HashMap<String, Task<()>>,
    /// The devices and the accounts, each shown over the whole screen while it is open.
    devices: Option<(Entity<DevicesPage>, Subscription)>,
    accounts: Option<(Entity<AccountsPage>, Subscription)>,
    /// The vaults' own windows, sharing and import, shown over the screen while they are open.
    welcome: Option<welcome::Welcome>,
    tutorials: Option<tutorials::Guide>,
    center: Entity<Center>,
    _center: Subscription,
    _modal: Option<Subscription>,
    history: history::History,
    category: Option<Template>,
    sort: SortMode,
    date_sort: SortMode,
    filter: Entity<InputState>,
    filter_open: bool,
    popover: Option<Popover>,
    tags_open: bool,
    dates_open: bool,
    today: chrono::NaiveDate,
    tags_hidden: bool,
    sidebar_position: Point<Pixels>,
    /// A window opens on the account that was just unlocked.
    all_accounts: bool,
    /// The density of the list and the zoom the settings ask for.
    look: crate::look::Look,
    sidebar_categories: Vec<String>,
    vault_order: vault_order::VaultOrder,
    /// The window that adds a two-factor link handed over by the system.
    otp_link: Option<system::OtpLinkModal>,
    /// The groups of vaults of the settings, and the one the screen is narrowed to.
    collections: collections::Collections,
    /// The setting that draws the notes as Markdown.
    markdown_notes: bool,
    mcp_enabled: bool,
    _appearance: Subscription,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<MainEvent> for MainScreen {}

impl MainScreen {
    pub fn new(snapshot: Snapshot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = Settings::load();
        crate::ui::apply(&settings.theme, window, cx);
        let appearance = cx.observe_window_appearance(window, |_, window, cx| {
            crate::ui::apply(&Settings::load().theme, window, cx);
        });
        let collections = collections::Collections::read(&settings);
        let scope_name = collections.active().map_or(snapshot.account_name.clone(), |collection| collection.name.clone().into());
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(format!("{} {scope_name}", crate::language::tr("Search in"))));
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filtrer cette liste…"));
        let subscriptions = [&search, &filter].map(|input| {
            cx.subscribe(input, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.results_scroll.set_offset(point(px(0.), px(0.)));
                    if let Some(selected) = this.selected
                        && !this.visible_items(cx).iter().any(|row| row.id == selected) {
                        this.close_entry(cx);
                    }
                }
                cx.notify();
            })
        });
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        // The one-time codes and their countdown move every second.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let alive = this.update(cx, |this, cx| {
                    let today = Local::now().date_naive();
                    if this.today != today {
                        this.today = today;
                        if matches!(this.nav, Nav::Quick(_)) && this.selected.is_some_and(|id|
                            !this.visible_items(cx).iter().any(|row| row.id == id)) {
                            this.close_entry(cx);
                        }
                        cx.notify();
                    } else if this.detail.as_ref().is_some_and(|item| item.totp_uri.is_some()) {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        // What another device changed shows up here without a click.
        if let Some(changes) = snapshot.vault.changes() {
            cx.spawn(async move |this, cx| {
                while changes.recv().await.is_ok() {
                    if this.update(cx, |this, cx| this.reload(cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
        let center = cx.new(|cx| Center::new(snapshot.engine.clone().map(backend_of), window, cx));
        let center_events = cx.subscribe_in(&center, window, |this, _, event: &CenterEvent, window, cx| match event {
            CenterEvent::Changed => this.saved(cx),
            CenterEvent::Toast(text) => this.show_toast(text.clone(), cx),
            CenterEvent::ShowVault(vault) => this.select_nav(Nav::Vault(*vault), window, cx),
            CenterEvent::ShowAll => {
                this.select_nav(Nav::All, window, cx);
                this.leave_collection(window, cx);
                this.close_entry(cx);
                this.category = None;
                this.filter_open = false;
                this.filter.update(cx, |field, cx| field.set_value("", window, cx));
                window.focus(&this.focus, cx);
                cx.notify();
            }
            CenterEvent::Closed => {
                if let Some(Modal::Editor(form)) = &this.modal {
                    form.update(cx, |editor, cx| editor.resume(window, cx));
                } else {
                    window.focus(&this.focus, cx);
                }
                cx.notify();
            }
        });
        let mut screen = Self {
            icons: icons::Icons::default(),
            vault: snapshot.vault,
            vaults: snapshot.vaults,
            items: snapshot.items.into_iter().filter(|item| collections.shows(item.vault_id)).collect(),
            collections,
            markdown_notes: settings.markdown_notes,
            mcp_enabled: settings.mcp_enabled,
            audit: snapshot.audit,
            breached: HashMap::new(),
            checked_revisions: HashMap::new(),
            watch: watch::Watch::default(),
            leak_request: None,
            leaks: if settings.hibp_breach_check_enabled { Leaks::Ready } else { Leaks::Off },
            account_name: snapshot.account_name,
            nav: Nav::All,
            selected: None,
            detail: None,
            timeline: None,
            timeline_request: None,
            last_use: None,
            revealed: HashSet::new(),
            links: links::Links::default(),
            journal: insights::Journal::Closed,
            check_health: settings.check_password_health,
            search,
            results_scroll: ScrollHandle::new(),
            focus,
            empty_art: Arc::new(Image::from_bytes(
                ImageFormat::Svg,
                include_bytes!("../assets/empty-vault.svg").to_vec(),
            )),
            toast: None,
            toast_generation: 0,
            attachment_preview: None,
            large_type: None,
            wifi_qr: entry_views::WifiQr::Hidden,
            modal: None,
            creation: None,
            engine: snapshot.engine,
            organization_account: snapshot.account_id.as_deref().is_some_and(|id| crate::settings::AccountType::load(id).is_organization()),
            settings: None,
            avatar: snapshot.account_id.as_deref().map_or(crate::avatar::Avatar::Glasses, crate::avatar::Avatar::load),
            account_rows: account_scope::rows(snapshot.account_id.as_deref(), &settings),
            origins: Default::default(),
            sessions: HashMap::new(),
            tags_hidden: snapshot.account_id.as_deref().is_some_and(|id| Self::hidden_tags_path(id).is_file()),
            sidebar_position: point(px(0.), px(0.)),
            account_id: snapshot.account_id,
            devices: None,
            accounts: None,
            center,
            _center: center_events,
            _modal: None,
            welcome: None,
            tutorials: None,
            history: history::History::default(),
            category: None,
            sort: SortMode::UpdatedDesc,
            date_sort: SortMode::Expiration,
            filter,
            filter_open: false,
            popover: None,
            tags_open: false,
            dates_open: true,
            today: Local::now().date_naive(),
            all_accounts: false,
            look: crate::look::Look::of(&settings),
            sidebar_categories: settings.sidebar_categories.clone(),
            vault_order: vault_order::VaultOrder::new(settings.sidebar_vault_order.clone()),
            otp_link: None,
            _appearance: appearance,
            _subscriptions: subscriptions,
        };
        if settings.auto_update && screen.engine.is_some() && screen.account_id.is_some()
            && !cfg!(debug_assertions) && !cfg!(test)
        {
            let checking = cx.background_spawn(async { crate::updater::check_once() });
            cx.spawn(async move |this, cx| {
                if let Some(update) = checking.await {
                    this.update(cx, |this, cx| {
                        this.say(format!("Mise à jour LocalVault {} disponible dans Réglages › À propos.", update.version), cx);
                    }).ok();
                }
            }).detach();
        }
        screen.configure_watch(&settings, cx);
        screen.load_icons(settings.show_website_icons, cx);
        screen
    }

    /// The vaults' windows, sharing and import of this screen.
    pub fn center(&self) -> &Entity<Center> {
        &self.center
    }

    /// A click in the sidebar: it ends the search, and a vault, the archive or the bin also
    /// close the entry that was open, as the web build does.
    fn select_nav(&mut self, nav: Nav, window: &mut Window, cx: &mut Context<Self>) {
        self.select_scope(nav, None, window, cx);
    }

    fn select_scope(&mut self, nav: Nav, shortcut: Option<Template>, window: &mut Window, cx: &mut Context<Self>) {
        let reset = matches!(nav, Nav::Quick(_)) || shortcut.is_some() || nav == Nav::All || (self.nav == Nav::All &&
            self.category.is_some_and(|kind| self.is_pinned(kind)));
        if self.tutorials.is_some() || self.nav != nav || !self.search.read(cx).value().is_empty()
            || (reset && (self.category != shortcut || !self.filter_query(cx).is_empty())) {
            self.remember_place(cx);
        }
        if reset {
            if self.category != shortcut || self.nav != nav { self.close_entry(cx); }
            self.category = shortcut;
            self.filter.update(cx, |state, cx| state.set_value("", window, cx));
        }
        self.tutorials = None;
        self.popover = None;
        self.search.update(cx, |state, cx| state.set_value("", window, cx));
        if matches!(nav, Nav::Quick(_) | Nav::General | Nav::Vault(_) | Nav::Tag(_) | Nav::Archived | Nav::Trash | Nav::Watchtower | Nav::Issue(_)) {
            self.close_entry(cx);
        }
        if nav == Nav::Watchtower {
            self.watch_refresh(false, cx);
        } else if self.nav == Nav::Watchtower {
            self.watch.notice = None;
        }
        if let Nav::Quick(view) = nav {
            self.results_scroll.set_offset(point(px(0.), px(0.)));
            if view.dated() { self.dates_open = true; }
        }
        self.nav = nav;
        if matches!(self.nav, Nav::Quick(_)) && let Some(id) = self.visible_items(cx).first().map(|row| row.id) {
            self.select_item(id, cx);
        }
        cx.notify();
    }

    /// Asks the public list of leaked passwords about each password in use, off the window's
    /// thread. Only the first five characters of each fingerprint leave this computer.
    fn check_leaks(&mut self, cx: &mut Context<Self>) {
        if matches!(self.leaks, Leaks::Checking | Leaks::Off) || !self.watch.passwords_enabled() {
            return;
        }
        let listed = if self.all_accounts {
            self.merged_lists().map(|lists| lists.live)
        } else {
            readable_items(&self.vault.store(), false).map_err(|err| err.to_string())
        };
        let mut revisions = HashMap::new();
        let mut ranges = crate::watchtower::PasswordRanges::default();
        match listed {
            Ok(items) => {
                for item in &items {
                    if let Some(rev) = password_revision(item) {
                        revisions.insert(item.id, rev);
                        ranges.add(item.id, &item.password);
                    }
                }
            }
            Err(_) => {
                self.leaks = Leaks::Failed("coffre illisible".into());
                self.passwords_done(Some("coffre illisible".into()), cx);
                cx.notify();
                return;
            }
        }
        let request = Uuid::new_v4();
        let cancelled = self.begin_passwords(request);
        self.leak_request = Some(request);
        self.watch_status(cx);
        self.leaks = Leaks::Checking;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(async move {
                    crate::vault::runtime()?.block_on(async {
                        tokio::select! {
                            biased;
                            _ = cancelled => Err("annulé".into()),
                            result = ranges.check() => result,
                        }
                    })
                })
                .await;
            this.update(cx, |this, cx| this.finish_check(request, revisions, found, cx)).ok();
        })
        .detach();
    }

    fn finish_check(&mut self, request: Uuid, revisions: HashMap<Uuid, Revision>, found: Result<HashMap<Uuid, u64>, String>, cx: &mut Context<Self>) {
        if self.leak_request != Some(request) || self.leaks != Leaks::Checking {
            return;
        }
        self.leak_request = None;
        match found {
            Ok(hits) => {
                self.checked_revisions = revisions;
                self.breached = hits;
                self.leaks = Leaks::Checked;
                self.reload(cx);
                self.passwords_done(None, cx);
            }
            Err(message) => {
                self.passwords_done(Some(message.clone()), cx);
                self.leaks = Leaks::Failed(message.into());
                cx.notify();
            }
        }
    }

    /// A tag of the open entry: the list shows the entries that carry it; the entry stays open
    /// and the search stays as it is.
    fn show_tag(&mut self, tag: SharedString, cx: &mut Context<Self>) {
        if self.nav != Nav::Tag(tag.clone()) { self.remember_place(cx) }
        self.nav = if self.tags().iter().any(|(known, _)| *known == tag) { Nav::Tag(tag) } else { Nav::All };
        self.popover = None;
        cx.notify();
    }

    /// A choice in the menu of the account: the open entry closes and the view of a vault or of
    /// a tag goes back to everything; the search stays.
    fn choose_account(&mut self, all: bool, cx: &mut Context<Self>) {
        self.history = history::History::default();
        if self.all_accounts != all {
            self.all_accounts = all;
            self.reset_scope(cx);
            self.reload(cx);
            if self.leaks != Leaks::Off {
                self.restore_checks();
                self.reload(cx);
            }
            self.watch_refresh(false, cx);
        }
        self.popover = None;
        self.close_entry(cx);
        if matches!(self.nav, Nav::General | Nav::Vault(_) | Nav::Tag(_)) {
            self.nav = Nav::All;
        }
        cx.notify();
    }

    fn toggle_popover(&mut self, popover: Popover, cx: &mut Context<Self>) {
        self.popover = if self.popover == Some(popover) { None } else { Some(popover) };
        if self.popover == Some(Popover::Account) {
            self.refresh_account_sessions(cx);
        }
        cx.notify();
    }

    fn close_popover(&mut self, cx: &mut Context<Self>) {
        if self.popover.take().is_some() {
            cx.notify();
        }
    }

    fn choose_category(&mut self, category: Option<Template>, cx: &mut Context<Self>) {
        if self.category != category {
            self.remember_place(cx);
            self.close_entry(cx);
        }
        self.category = category;
        self.popover = None;
        cx.notify();
    }

    fn choose_sort(&mut self, sort: SortMode, cx: &mut Context<Self>) {
        if self.list_order() != sort { self.remember_place(cx) }
        if self.dated_view() { self.date_sort = sort; } else { self.sort = sort; }
        self.popover = None;
        cx.notify();
    }

    /// The button of the filter: it opens the field, and closing it forgets what was typed.
    fn toggle_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.popover = None;
        if self.filter_open {
            self.close_filter(window, cx);
        } else {
            self.filter_open = true;
            self.filter.update(cx, |state, cx| state.focus(window, cx));
            cx.notify();
        }
    }

    fn close_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter_open = false;
        self.filter.update(cx, |state, cx| state.set_value("", window, cx));
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn clear_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter.update(cx, |state, cx| {
            state.set_value("", window, cx);
            state.focus(window, cx);
        });
        cx.notify();
    }

    fn empty_trash(&mut self, cx: &mut Context<Self>) {
        let mut sources = HashMap::<Option<String>, HashSet<Uuid>>::new();
        for row in self.items.iter().filter(|row| row.deleted) {
            sources.entry(self.origins.items.get(&row.id).cloned()).or_default().insert(row.id);
        }
        // Never empty an entire account because a subset of its trash is visible.
        self.close_entry(cx);
        for (source, shown) in sources {
            let outcome = self.with_store(source.as_ref(), |store| {
                for item in store.list_deleted_items()? {
                    if shown.contains(&item.id) && self.collections.shows(item.vault_id) && store.vault_role(item.vault_id)?.can_write() {
                        store.purge_item(item.id)?;
                    }
                }
                Ok(())
            });
            if let Some(id) = shown.iter().next() { self.notify_item(*id); }
            if let Err(err) = outcome {
                self.reload(cx);
                return self.refused(err, cx);
            }
        }
        self.reload(cx);
        self.show_toast("Corbeille vidée définitivement.".into(), cx);
    }

    /// The tags of the entries in use, in alphabetical order, with how many entries carry each.
    fn tags(&self) -> Vec<(SharedString, usize)> {
        let mut counts = std::collections::BTreeMap::<(String, &str), usize>::new();
        for item in self.items.iter().filter(|item| !item.archived && !item.deleted) {
            for tag in &item.tags {
                *counts.entry((fold(tag), tag.as_str())).or_default() += 1;
            }
        }
        counts.into_iter().map(|((_, tag), count)| (tag.to_string().into(), count)).collect()
    }

    fn select_item(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if matches!(self.popover, Some(Popover::Alerts(_) | Popover::Item(_))) { self.popover = None }
        self.revealed.clear();
        self.journal = insights::Journal::Closed;
        let outcome = self.with_item(id, |store| readable_item(store, id));
        match outcome {
            Ok(item) if !self.collections.shows(item.vault_id) => {
                self.close_entry(cx);
                cx.notify();
            }
            Ok(item) => {
                self.selected = Some(id);
                self.detail = Some(item);
                self.load_timeline(cx);
                self.refresh_links(cx);
                self.refresh_wifi_qr(cx);
                cx.notify();
            }
            Err(err) => {
                self.close_entry(cx);
                self.show_toast(format!("Élément illisible : {err}").into(), cx);
            }
        }
    }

    // ---- Changes to the vault -------------------------------------------------------------

    /// After a change made here: the other devices are told, and the lists are read again.
    fn saved(&mut self, cx: &mut Context<Self>) {
        self.vault.changed();
        self.reload(cx);
    }

    /// Reads the vaults, the lists and the open entry again after a change, made here or
    /// received from another device.
    fn reload(&mut self, cx: &mut Context<Self>) {
        self.reload_items(Some(&Settings::load()), cx);
    }

    fn read_scope(&mut self) -> Result<(Vec<VaultRow>, Vec<ItemRow>, Audit, account_scope::Origins), String> {
        let (vaults, items, origins, combined) = if self.all_accounts && !self.sessions.is_empty() {
            let lists = self.merged_lists()?;
            (lists.vaults, lists.items, lists.origins, Some((lists.live, lists.dismissed)))
        } else {
            let store = self.vault.store();
            (read_vaults(&store)?, read_items(&store)?, Default::default(), None)
        };
        if !self.breached.is_empty() || self.leaks == Leaks::Checked {
            let current: HashMap<_, _> = items.iter()
                .filter_map(|row| row.password_revision.map(|rev| (row.id, rev))).collect();
            self.breached.retain(|id, _| current.get(id).is_some_and(|rev| self.checked_revisions.get(id) == Some(rev)));
            if self.leaks == Leaks::Checked && current != self.checked_revisions {
                self.leaks = Leaks::Ready;
            }
        }
        let audit = if let Some((live, dismissed)) = combined {
            // A combined score must never be written to one account's history.
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_millis() as u64);
            audit_of(&live, now, &self.breached, &dismissed, &self.watch.feeds)
        } else {
            read_audit_with(&self.vault.store(), &self.breached, matches!(self.leaks, Leaks::Off | Leaks::Checked), &self.watch.feeds)?
        };
        Ok((vaults, items, audit, origins))
    }

    /// A transfer only changes entries. Keep its current view even for destinations outside it.
    fn reload_items(&mut self, settings: Option<&Settings>, cx: &mut Context<Self>) {
        let read = self.read_scope();
        match read {
            Ok((vaults, items, audit, origins)) => {
                if let Some(settings) = settings {
                    self.collections.follow(settings);
                    self.mcp_enabled = settings.mcp_enabled;
                }
                if self.selected.is_some_and(|id| self.origins.items.get(&id) != origins.items.get(&id)) {
                    self.close_entry(cx);
                }
                self.origins = origins;
                self.vaults = vaults;
                self.items = items.into_iter().filter(|item| self.collections.shows(item.vault_id)).collect();
                self.audit = audit;
                self.load_icons(self.icons.enabled, cx);
            }
            Err(message) => {
                self.close_entry(cx);
                self.items.clear();
                self.vaults.clear();
                if self.leaks == Leaks::Checked {
                    self.leaks = Leaks::Ready;
                }
                self.origins = Default::default();
                self.show_toast(message.into(), cx);
            }
        }
        if self.nav == Nav::General && (!self.offers_general() || self.selected.is_some_and(|id| {
            !self.items.iter().any(|item| item.id == id && self.in_general(item.vault_id) && !item.deleted && !item.archived)
        })) {
            self.close_entry(cx);
            if !self.offers_general() { self.nav = Nav::All; }
        }
        // A vault this device no longer has leaves the sidebar: the list goes back to everything.
        if let Nav::Vault(vault) = &self.nav
            && !(self.collections.shows(*vault) && self.vaults.iter().any(|known| known.id == *vault))
        {
            self.nav = Nav::All;
        }
        // A tag no entry carries any more leaves the sidebar: the list goes back to everything.
        if let Nav::Tag(tag) = &self.nav
            && !self.tags().iter().any(|(known, _)| known == tag)
        {
            self.nav = Nav::All;
        }
        if matches!(self.nav, Nav::Quick(_)) && self.selected.is_some_and(|id|
            !self.visible_items(cx).iter().any(|row| row.id == id)) {
            self.close_entry(cx);
        }
        self.journal = insights::Journal::Closed;
        let next = self.selected.and_then(|id| self.with_item(id, |store| readable_item(store, id)).ok());
        let revision = |item: &Item| (item.id, item.updated.ts, item.updated.counter, item.updated.actor);
        if self.detail.as_ref().map(revision) != next.as_ref().map(revision) {
            self.revealed.clear();
            self.close_large_type(cx);
            self.attachment_preview = None;
        }
        self.detail = next;
        self.load_timeline(cx);
        self.enforce_collection(cx);
        self.refresh_links(cx);
        self.refresh_wifi_qr(cx);
        cx.notify();
    }

    fn enforce_collection(&mut self, cx: &mut Context<Self>) {
        if self.detail.as_ref().is_none_or(|item| !self.collections.shows(item.vault_id)) {
            self.close_entry(cx);
        }
    }

    fn close_entry(&mut self, cx: &mut Context<Self>) {
        if matches!(self.popover, Some(Popover::Alerts(_) | Popover::Item(_))) { self.popover = None }
        self.attachment_preview = None;
        self.close_large_type(cx);
        self.wifi_qr = entry_views::WifiQr::Hidden;
        self.selected = None;
        self.detail = None;
        self.timeline_request = None;
        self.timeline = None;
        self.last_use = None;
        self.links.reset();
        self.journal = insights::Journal::Closed;
        self.revealed.clear();
    }

    fn refused(&mut self, err: vault_core::Error, cx: &mut Context<Self>) {
        self.show_toast(format!("{} · {err}", crate::language::tr("Action failed")).into(), cx);
    }

    fn toggle_favorite(&mut self, id: Uuid, favorite: bool, cx: &mut Context<Self>) {
        let outcome = self.with_item(id, |store| store.set_favorite(id, favorite));
        match outcome {
            Ok(_) => self.saved_item(id, cx),
            Err(err) => self.refused(err, cx),
        }
    }

    fn set_archived(&mut self, id: Uuid, archived: bool, cx: &mut Context<Self>) {
        let outcome = self.with_item(id, |store| store.archive_item(id, archived));
        match outcome {
            Ok(_) => {
                if archived {
                    self.close_entry(cx);
                    self.show_toast(crate::language::tr("Item archived").into(), cx);
                } else {
                    self.nav = Nav::All;
                    self.show_toast(crate::language::tr("Unarchived").into(), cx);
                }
                if archived {
                    self.record_change(id, "item_archived", "Élément archivé.", cx);
                } else {
                    self.record_change(id, "item_unarchived", "Élément désarchivé.", cx);
                }
                self.saved_item(id, cx);
            }
            Err(err) => self.refused(err, cx),
        }
    }

    fn move_to_trash(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let outcome = self.with_item(id, |store| store.delete_item(id));
        match outcome {
            Ok(()) => {
                self.close_entry(cx);
                self.show_toast(crate::language::tr("Moved to trash").into(), cx);
                self.record_change(id, "item_deleted", "Déplacé vers Récemment supprimé.", cx);
                self.saved_item(id, cx);
            }
            Err(err) => self.refused(err, cx),
        }
    }

    fn restore(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let outcome = self.with_item(id, |store| store.restore_item(id));
        match outcome {
            Ok(_) => {
                self.nav = Nav::All;
                self.show_toast(crate::language::tr("Restored").into(), cx);
                self.record_change(id, "item_restored", "Élément restauré.", cx);
                self.saved_item(id, cx);
            }
            Err(err) => self.refused(err, cx),
        }
    }

    fn purge(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let outcome = self.with_item(id, |store| store.purge_item(id));
        match outcome {
            Ok(()) => {
                self.close_entry(cx);
                self.show_toast("Élément détruit définitivement.".into(), cx);
                self.saved_item(id, cx);
            }
            Err(err) => self.refused(err, cx),
        }
    }

    // ---- Adding and changing an entry -----------------------------------------------------

    fn close_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.modal = None;
        self.creation = None;
        self._modal = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn open_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let initial = self.category.filter(|kind| *kind != Template::Media).unwrap_or(Template::Native(ItemKind::Login));
        self.open_creation(initial, window, cx);
    }

    fn open_creation(&mut self, initial: Template, window: &mut Window, cx: &mut Context<Self>) {
        self.popover = None;
        let picker = cx.new(|cx| ItemPicker::new(initial, window, cx));
        let subscription = cx.subscribe_in(&picker, window, |this, _, event: &PickerEvent, window, cx| {
            match event {
                PickerEvent::Choose(Template::Media) => this.open_media(vec![], window, cx),
                PickerEvent::Choose(kind) => this.choose_draft(*kind, window, cx),
                PickerEvent::Import => this.show_import(None, window, cx),
            }
        });
        self.creation = Some(Creation { picker, drafts: HashMap::new(), _subscription: subscription });
        self.choose_draft(initial, window, cx);
        if !matches!(self.modal, Some(Modal::Editor(_))) { self.creation = None; }
    }

    fn choose_draft(&mut self, kind: Template, window: &mut Window, cx: &mut Context<Self>) {
        let Some(creation) = &self.creation else { return };
        let picker = creation.picker.clone();
        if let Some(editor) = creation.drafts.get(kind.key()).cloned() {
            editor.update(cx, |draft,cx| draft.resume(window,cx));
            self.present_editor(editor, window, cx);
        } else {
            let previous = self.modal.as_ref().and_then(|modal| match modal {
                Modal::Editor(editor) => Some(editor.entity_id()),
                _ => None,
            });
            self.open_editor(kind, None, window, cx);
            let Some(Modal::Editor(editor)) = &self.modal else { return };
            if Some(editor.entity_id()) == previous { return }
            editor.update(cx, |editor,cx| { editor.rail = Some(picker.clone()); cx.notify(); });
            if let Some(creation) = &mut self.creation {
                creation.drafts.insert(kind.key(),editor.clone());
            }
        }
        picker.update(cx, |rail,cx| { rail.selected = kind; cx.notify(); });
    }

    /// Start edits in the current vault. Switching vaults only takes effect on save.
    fn open_editor(&mut self, kind: impl Into<Template>, existing: Option<Item>, window: &mut Window, cx: &mut Context<Self>) {
        self.popover = None;
        if existing.as_ref().is_some_and(|item| self.icons.saving.contains(&item.id)) {
            self.show_toast("Enregistrement du logo…".into(), cx);
            return;
        }
        let selected_vault = match self.nav {
            Nav::Vault(id) => Some(id),
            _ => None,
        };
        let owner = existing.as_ref().and_then(|item| self.origins.items.get(&item.id));
        let allowed = match existing.as_ref() {
            Some(item) => match self.editor_destinations(item) {
                Ok(ids) => Some(ids),
                Err(err) => return self.refused(err, cx),
            },
            None => None,
        };
        let vaults: Vec<EditorVault> = self.visible_vault_indices().into_iter()
            .map(|index| &self.vaults[index])
            .filter(|vault| vault.writable && allowed.as_ref().is_none_or(|ids| ids.contains(&vault.id)))
            .filter(|vault| existing.is_some() || self.nav != Nav::General || self.in_general(vault.id))
            .filter(|vault| existing.is_none() || self.origins.vaults.get(&vault.id) == owner)
            .map(|vault| EditorVault {
                id: vault.id,
                agents: vault.agents,
                name: self.vault_label(vault),
                vault_name: vault.name.clone(),
                shared: vault.shared,
                icon: vault.icon.clone(),
                personal: vault.personal,
            })
            .collect();
        let Some(home) = vaults.iter().find(|vault| Some(vault.id) == selected_vault)
            .or_else(|| vaults.iter().find(|vault| vault.personal && self.origins.vaults.get(&vault.id) == owner))
            .or(vaults.first()).map(|vault| vault.id) else {
            self.show_toast(crate::language::tr("No vault available to save this item.").into(), cx);
            return;
        };
        let editor = cx.new(|cx| {
            let mut editor = ItemEditor::new(kind.into(), existing.as_ref(), vaults, home, window, cx);
            editor.set_icons(self.icons.cache.clone(), self.icons.enabled, existing.as_ref().map_or_else(|| self.engine.clone(), |i| self.item_engine(i.id)));
            editor
        });
        self.present_editor(editor, window, cx);
    }

    fn present_editor(&mut self, editor: Entity<ItemEditor>, window: &mut Window, cx: &mut Context<Self>) {
        self._modal = Some(cx.subscribe_in(&editor, window, |this, editor, event: &EditorEvent, window, cx| {
            match event {
                EditorEvent::Save => this.save_editor(editor.clone(), window, cx),
                EditorEvent::Back => this.open_picker(window, cx),
                EditorEvent::Close => this.close_modal(window, cx),
            }
        }));
        self.modal = Some(Modal::Editor(editor));
        cx.notify();
    }

    fn save_editor(&mut self, editor: Entity<ItemEditor>, window: &mut Window, cx: &mut Context<Self>) {
        let request = editor.read(cx).request(cx);
        let attach = !request.is_edit && request.draft.custom_fields.iter().any(|field| {
            field.kind == MARKER && field.value.as_str() == Template::Document.key()
        });
        let source = self.origins.vaults.get(&request.vault_id).cloned();
        if !self.collections.shows(request.vault_id)
            || !self.vaults.iter().any(|v| v.id == request.vault_id && v.writable)
            || request.draft.id.is_some_and(|id| self.origins.items.get(&id) != source.as_ref() || !self.items.iter().any(|row| row.id == id))
        {
            return editor.update(cx, |editor, cx| editor.fail(crate::language::tr("Item unavailable.").to_owned(), cx));
        }
        let is_edit = request.is_edit;
        let moving = request.origin.is_some_and(|(id, _)| id != request.vault_id);
        let previous = request.draft.id.filter(|_| moving);
        let refresh_autofill = !request.removals.is_empty();
        let displayed = editor.read(cx).displayed_agent_rule();
        // Compare and write under the same store lock, even when resuming an old draft.
        let outcome = self.with_store(source.as_ref(), |store| {
            if let Some(rule) = displayed {
                let current = store.agent_access(request.vault_id)?;
                if current != rule {
                    return Ok(Err(current));
                }
            }
            item_actions::save_draft(store, request).map(Ok)
        });
        match outcome {
            Ok(Err(current)) => editor.update(cx, |editor, cx| editor.refresh_agent_rule(current, cx)),
            Ok(Ok(saved)) => {
                self.close_modal(window, cx);
                if self.category.is_some() && self.category != Some(Template::of(&saved)) {
                    self.category = Some(Template::of(&saved));
                }
                self.selected = Some(saved.id);
                if let Some(source) = source { self.origins.items.insert(saved.id, source); }
                self.persist_logo(saved.id, previous, editor.read(cx).logo_edit(), cx);
                self.revealed.clear();
                if moving && matches!(self.nav, Nav::Vault(_) | Nav::General) {
                    self.nav = Nav::Vault(saved.vault_id);
                }
                self.saved_item(saved.id, cx);
                // AutoFill reads the store again, so refresh only after the save released its lock.
                if refresh_autofill && let Some(engine) = self.item_engine(saved.id) {
                    let refresh = cx.background_spawn(async move {
                        engine.run(vault_desktop_engine::Command::SyncMacosAutofill)
                    });
                    cx.spawn(async move |this, cx| {
                        if let Err(message) = refresh.await {
                            this.update(cx, |this, cx| this.show_toast(message.into(), cx)).ok();
                        }
                    }).detach();
                }
                let done = crate::language::tr(if moving { "Item moved." } else if is_edit { "Item updated." } else { "Item saved." });
                self.show_toast(done.into(), cx);
                if attach && self.engine.is_some() { self.pick_document(saved.id, cx) }
                self.record_change(saved.id, if is_edit { "item_updated" } else { "item_created" }, done, cx);
            }
            Err(err) => editor.update(cx, |editor, cx| editor.fail(err.to_string(), cx)),
        }
    }

    fn toggle_reveal(&mut self, row: SharedString, cx: &mut Context<Self>) {
        if !self.revealed.remove(&row) {
            self.revealed.insert(row);
            self.log_usage("field_view", cx);
        }
        cx.notify();
    }

    /// Copies a value, says so, and empties the clipboard later if it still holds that value.
    fn copy(&mut self, label: &str, value: Zeroizing<String>, cx: &mut Context<Self>) {
        if let Err(message) = copy_concealed(&value, cx) {
            self.show_toast(message.into(), cx);
            return;
        }
        self.log_usage("field_copy", cx);
        self.show_toast(
            crate::language::tr("{field} copied · clears in {seconds} s.")
                .replace("{seconds}", &CLIPBOARD_CLEAR_SECONDS.to_string())
                .replace("{field}", label).into(),
            cx,
        );
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(CLIPBOARD_CLEAR_SECONDS))
                .await;
            cx.update(|cx| {
                let still_there = cx
                    .read_from_clipboard()
                    .and_then(|item| item.text())
                    .is_some_and(|text| text == *value);
                if still_there {
                    cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
                }
            })
        })
        .detach();
    }

    /// Opens the settings over the screen; they close by their own back button.
    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.popover = None;
        // Leave the current draft or tour and its keyboard focus in front.
        if self.welcome.is_some() || self.modal.is_some() || self.collections.is_open() {
            return;
        }
        if self.settings.is_none() {
            let vaults = self.vaults.iter().filter(|v| !self.origins.vaults.contains_key(&v.id)).map(|vault| (vault.id.to_string(), vault.name.clone())).collect();
            let account = self.account_id.clone().map(|id| OpenAccount { id, name: self.account_name.clone() });
            let page = cx.new(|cx| SettingsPage::new(self.engine.clone(), vaults, account, window, cx));
            // The keyboard goes to the settings, and comes back to the screen when they close.
            page.update(cx, |page, cx| page.focus(window, cx));
            let watch = cx.subscribe_in(&page, window, |this, _, event, window, cx| match event {
                SettingsEvent::Close => {
                    this.settings = None;
                    window.focus(&this.focus, cx);
                    cx.notify();
                }
                SettingsEvent::WatchOff(key) => {
                    let mut settings = Settings::load();
                    this.watch.withdraw(key, &mut settings);
                    this.configure_watch(&settings, cx);
                }
                SettingsEvent::RefreshWatchtower => this.watch_refresh(true, cx),
                SettingsEvent::Saved => this.settings_saved(window, cx),
                SettingsEvent::VaultsChanged => this.saved(cx),
                SettingsEvent::ShowVault(id) => {
                    this.settings = None;
                    this.select_nav(Nav::Vault(*id), window, cx);
                }
            });
            self.settings = Some((page, watch));
            self.watch_status(cx);
        }
        cx.notify();
    }

    /// Opens the devices of the account over the screen: its pairing code, its sync folder and
    /// its guardians.
    fn open_devices(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.present_devices(false, window, cx);
    }

    fn present_devices(&mut self, onboarding: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.popover = None;
        if self.modal.is_some() || self.collections.is_open() {
            return;
        }
        if self.devices.is_none() {
            let page = cx.new(|cx| DevicesPage::with_pairing(self.engine.clone(), self.account_id.clone(), onboarding, window, cx));
            page.update(cx, |page, cx| page.focus(window, cx));
            let watch = cx.subscribe_in(&page, window, |this, _, event, window, cx| match event {
                DevicesEvent::ContinueTour => {
                    this.devices = None;
                    window.focus(&this.focus, cx);
                    this.advance_welcome(cx);
                }
                DevicesEvent::Close => {
                    this.devices = None;
                    window.focus(&this.focus, cx);
                    cx.notify();
                }
                DevicesEvent::Toast(text) => this.show_toast(text.clone(), cx),
                DevicesEvent::OpenSecuritySettings => {
                    this.devices = None;
                    this.welcome = None;
                    this.open_settings(window, cx);
                    if let Some((settings, _)) = &this.settings {
                        settings.update(cx, |settings, cx| settings.show(crate::settings_page::Pane::Account, cx));
                    }
                }
            });
            self.devices = Some((page, watch));
        }
        cx.notify();
    }

    /// Opens the accounts of this computer over the screen, on the list, on the open account or
    /// on a new one.
    fn open_accounts(&mut self, start: Start, window: &mut Window, cx: &mut Context<Self>) {
        self.popover = None;
        if self.modal.is_some() || self.collections.is_open() {
            return;
        }
        self.accounts = None;
        let page = cx.new(|cx| AccountsPage::new(self.engine.clone(), self.account_id.clone(), start, window, cx));
        page.update(cx, |page, cx| page.focus(window, cx));
        let watch = cx.subscribe_in(&page, window, |this, _, event, window, cx| match event {
            AccountsEvent::Signup => cx.emit(MainEvent::Signup),
            AccountsEvent::Close => {
                this.accounts = None;
                window.focus(&this.focus, cx);
                cx.notify();
            }
            AccountsEvent::Toast(text) => this.show_toast(text.clone(), cx),
            AccountsEvent::Changed => this.accounts_changed(window, cx),
            AccountsEvent::ShowAccount(account_id) => this.select_registered(account_id, window, cx),
            AccountsEvent::OpenDevices => {
                this.accounts = None;
                this.open_devices(window, cx);
            }
        });
        self.accounts = Some((page, watch));
        cx.notify();
    }

    /// An account was added, renamed or taken off the list: the menu and the name follow.
    fn accounts_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(account_id) = self.account_id.clone() else {
            return;
        };
        if let Some(account) = crate::accounts::accounts().into_iter().find(|account| account.id == account_id) {
            self.account_name = account.name.into();
        }
        self.account_rows = account_scope::rows(Some(&account_id), &Settings::load());
        self.sessions.retain(|id, _| self.account_rows.iter().any(|a| &a.0 == id));
        self.update_scope_hint(window, cx);
        if self.all_accounts { self.reload(cx); }
        cx.emit(MainEvent::AccountsChanged);
        cx.notify();
    }

    /// Apply saved preferences, including network consent changes.
    fn settings_saved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut settings = Settings::load();
        self.watch.respect_withdrawals(&mut settings);
        crate::language::apply(&settings.language);
        self.update_scope_hint(window, cx);
        crate::ui::apply(&settings.theme, window, cx);
        if let Some(id) = &self.account_id {
            self.organization_account = crate::settings::AccountType::load(id).is_organization();
            self.avatar = crate::avatar::Avatar::load(id);
        }
        self.account_rows = account_scope::rows(self.account_id.as_deref(), &settings);
        self.look = crate::look::Look::of(&settings);
        self.apply_shortcuts(settings.sidebar_categories.clone(), window, cx);
        self.markdown_notes = settings.markdown_notes;
        self.mcp_enabled = settings.mcp_enabled;
        self.check_health = settings.check_password_health;
        self.load_icons(settings.show_website_icons, cx);
        self.configure_watch(&settings, cx);
    }

    fn set_leak_check(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if enabled && self.leaks == Leaks::Off {
            self.leaks = Leaks::Ready;
        } else if !enabled && self.leaks != Leaks::Off {
            self.leaks = Leaks::Off;
            self.watch.reset_passwords();
            self.leak_request = None;
            self.checked_revisions.clear();
            self.breached.clear();
            self.reload(cx);
        }
        cx.notify();
    }

    fn show_toast(&mut self, text: SharedString, cx: &mut Context<Self>) {
        self.toast = Some(text);
        self.toast_generation += 1;
        let generation = self.toast_generation;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(2600)).await;
            this.update(cx, |this, cx| {
                if this.toast_generation == generation {
                    this.toast = None;
                    cx.notify();
                }
            })
        })
        .detach();
    }

    // General has no storage or membership of its own. Only use the membership
    // snapshot of the current account, never the merged list or a vault name.
    fn offers_general(&self) -> bool {
        self.organization_account && !self.all_accounts
    }

    fn in_general(&self, id: Uuid) -> bool {
        self.offers_general() && self.collections.shows(id)
            && self.vaults.iter().any(|vault| vault.id == id && !vault.personal)
    }

    /// The entries of the current view before the category and the filter of the list: what
    /// the menu of categories counts.
    fn scope_items(&self, cx: &App) -> Vec<&ItemRow> {
        let query = fold(self.search.read(cx).value().as_ref());
        // General, archive and trash keep their scope when searching.
        let scope = match &self.nav {
            Nav::General | Nav::Quick(_) | Nav::Archived | Nav::Trash => &self.nav,
            _ if !query.is_empty() => &Nav::All,
            other => other,
        };
        self.items
            .iter()
            .filter(|item| {
                if !query.is_empty() && item.search.rank(&query).is_none() {
                    return false;
                }
                let live = !item.archived && !item.deleted;
                match scope {
                    Nav::All => live,
                    Nav::General => live && self.in_general(item.vault_id),
                    Nav::Favorites => item.favorite && live,
                    Nav::Quick(view) => live && self.quick_match(*view, item),
                    Nav::Watchtower => false,
                    Nav::Issue(issue) => live && self.audit.ids(*issue).contains(&item.id.to_string()),
                    Nav::Vault(vault) => item.vault_id == *vault && live,
                    Nav::Tag(tag) => live && item.tags.iter().any(|own| own.as_str() == tag.as_ref()),
                    Nav::Archived => item.archived && !item.deleted,
                    Nav::Trash => item.deleted,
                }
            })
            .collect()
    }

    fn filter_query(&self, cx: &App) -> String {
        self.filter.read(cx).value().trim().to_lowercase()
    }

    /// Relevance first during search. Recency only breaks ties.
    fn visible_items(&self, cx: &App) -> Vec<&ItemRow> {
        let query = fold(&self.search.read(cx).value());
        let filter = self.filter_query(cx);
        let mut rows = self.scope_items(cx);
        rows.retain(|item| {
            self.category.is_none_or(|kind| item.template == kind)
                && (filter.is_empty() || item.filter_text.contains(&filter))
        });
        if query.is_empty() {
            let order = self.list_order();
            rows.sort_by(|a, b| order.compare(a, b));
        } else {
            rows.sort_by_cached_key(|row| (row.search.rank(&query), std::cmp::Reverse(row.updated_at)));
        }
        rows
    }

    fn count(&self, filter: impl Fn(&ItemRow) -> bool) -> usize {
        self.items
            .iter()
            .filter(|item| !item.archived && !item.deleted && filter(item))
            .count()
    }

    // ---- Sidebar ---------------------------------------------------------------------------

    /// `.nav-item`: 34 px high, an icon in a 20 px box, a label, and what follows it.
    fn nav_item(
        &self,
        id: impl Into<ElementId>,
        leading: AnyElement,
        label: SharedString,
        active: bool,
        nav: Nav,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        Self::nav_row(id, leading, label, active)
            .on_click(cx.listener(move |this, _, window, cx| this.select_nav(nav.clone(), window, cx)))
    }

    fn is_pinned(&self, category: Template) -> bool {
        self.sidebar_categories.iter().any(|key| key == category.key())
    }

    fn nav_row(id: impl Into<ElementId>, leading: AnyElement, label: SharedString, active: bool) -> Stateful<Div> {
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
            .text_color(rgb(ink_color()))
            .map(|row| {
                if active {
                    row.bg(neutral_tint(ACTIVE_ALPHA))
                } else {
                    row.hover(|style| style.bg(neutral_tint(HOVER_ALPHA)))
                }
            })
            .child(div().size(px(20.)).flex_none().flex().items_center().justify_center().child(leading))
            .child(div().flex_1().min_w_0().truncate().child(label))
    }

    fn nav_count(count: usize) -> Div {
        div()
            .flex_none()
            .text_size(px(11.5))
            .text_color(rgb(tertiary_color()))
            .child(count.to_string())
    }

    fn hidden_tags_path(id: &str) -> std::path::PathBuf {
        crate::settings::settings_path().with_file_name(format!("hidden-tags-{}", hex::encode(id)))
    }

    fn set_tags_hidden(&mut self, hidden: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.popover = None;
        if let Some(id) = self.account_id.as_deref() {
            let path = Self::hidden_tags_path(id);
            let result = if hidden {
                std::fs::File::create_new(path).map(|_| ())
            } else {
                std::fs::remove_file(path)
            };
            if result.is_err() {
                self.show_toast("Impossible d’enregistrer la visibilité des tags.".into(), cx);
                return;
            }
        }
        self.tags_hidden = hidden;
        if hidden && matches!(self.nav, Nav::Tag(_)) {
            self.select_nav(Nav::All, window, cx);
        }
        cx.notify();
    }

    fn set_shortcut(&mut self, kind: Template, pinned: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.close_popover(cx);
        let patch = serde_json::json!({"sidebar_categories": {kind.key(): pinned}});
        let Some(engine) = self.engine.clone() else {
            // The demo window has no backend and must never write the device settings.
            let current = Settings { sidebar_categories: self.sidebar_categories.clone(), ..Settings::default() };
            match crate::settings_page::logic::merged(serde_json::json!(current), &patch) {
                Ok(settings) => self.apply_shortcuts(settings.sidebar_categories, window, cx),
                Err(message) => self.show_toast(message.into(), cx),
            }
            return;
        };
        let saving = cx.background_spawn(async move { crate::settings_page::save_patch(&engine, &patch) });
        cx.spawn_in(window, async move |this, cx| {
            let saved = saving.await;
            this.update_in(cx, |this, window, cx| match saved {
                Ok(_) => this.apply_shortcuts(Settings::load().sidebar_categories, window, cx),
                Err(message) => this.show_toast(message.into(), cx),
            }).ok();
        }).detach();
    }

    fn apply_shortcuts(&mut self, keys: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let removed_active = self.nav == Nav::All && self.category.is_some_and(|kind| {
            self.is_pinned(kind) && !keys.iter().any(|key| key == kind.key())
        });
        self.sidebar_categories = keys;
        if removed_active {
            self.select_nav(Nav::All, window, cx);
        }
        cx.notify();
    }

    fn sidebar_menu(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tr = crate::language::tr;
        let size = window.viewport_size();
        let choosing = self.popover == Some(Popover::AddShortcut);
        let width = px(290.).min(size.width - px(16.));
        let height = px(if choosing { 408. } else { 132. }).min(size.height - px(16.));
        let left = self.sidebar_position.x.min(size.width - width - px(8.)).max(px(8.));
        let top = self.sidebar_position.y.min(size.height - height - px(8.)).max(px(8.));
        let mut menu = Self::column_popover("sidebar-menu").left(left).top(top).w(width).max_h(height);
        let available = || ALL.into_iter().filter(|kind| !self.is_pinned(*kind));
        if choosing {
            for kind in available() {
                menu = menu.child(Self::column_popover_item((ElementId::from("pin"), kind.key()))
                    .debug_selector(|| format!("pin-{}", kind.key()))
                    .child(kind.art(17.))
                    .child(kind.shortcut_label())
                    .on_click(cx.listener(move |this, _, window, cx| this.set_shortcut(kind, true, window, cx))));
            }
        } else {
            if let Some(Popover::Sidebar(Some(kind))) = self.popover {
                menu = menu.child(Self::column_popover_item("unpin")
                    .debug_selector(|| "unpin".to_string())
                    .child(icon(paths::MINUS_CIRCLE, 14., secondary_color()))
                    .child(tr("Remove from sidebar"))
                    .on_click(cx.listener(move |this, _, window, cx| this.set_shortcut(kind, false, window, cx))));
            }
            if available().next().is_some() {
                menu = menu.child(Self::column_popover_item("add-section")
                    .debug_selector(|| "add-section".to_string())
                    .child(icon(paths::PLUS, 14., secondary_color()))
                    .child(div().flex_1().child(tr("Add a section")))
                    .child(icon(paths::CHEVRON_RIGHT, 12., tertiary_color()))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_popover(Popover::AddShortcut, cx))));
            }
            menu = menu.child(Self::column_popover_item("sidebar-tags-change")
                .child(if self.tags_hidden { tr("Show tags") } else { tr("Hide tags") })
                .on_click(cx.listener(|this, _, window, cx| this.set_tags_hidden(!this.tags_hidden, window, cx))));
        }
        div().absolute().inset_0().occlude()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.close_popover(cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, _, _, cx| this.close_popover(cx)))
            .child(menu)
    }

    fn sidebar(&mut self, searching: bool, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let layout = self.vault_layout(window, cx);
        let is = |nav: Nav| (!searching || nav == Nav::General || matches!(nav, Nav::Quick(_))) && self.nav == nav;
        let all = self.count(|_| true);
        let favorites = self.count(|item| item.favorite);
        let archived = self.items.iter().filter(|item| item.archived && !item.deleted).count();
        let deleted = self.items.iter().filter(|item| item.deleted).count();

        let account = div()
            .id("account")
            .h(px(42.))
            .px(px(9.))
            .rounded(px(10.))
            .flex()
            .items_center()
            .justify_between()
            .hover(|style| style.bg(neutral_tint(HOVER_ALPHA)))
            .when(self.popover == Some(Popover::Account), |trigger| trigger.bg(neutral_tint(HOVER_ALPHA)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, _, cx| this.toggle_popover(Popover::Account, cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .min_w_0()
                    .child(self.scope_badge())
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.scope_name()),
                    ),
            )
            .child(icon(paths::CHEVRON_DOWN, 14., ink_color()));

        let top = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                self.nav_item(
                    "nav-all",
                    icon(paths::GRID, 15., accent_color()).into_any_element(),
                    crate::language::tr("Tous les éléments").into(),
                    is(Nav::All) && !self.category.is_some_and(|kind| self.is_pinned(kind)),
                    Nav::All,
                    cx,
                )
                .debug_selector(|| "nav-all".to_string())
                .gap(px(4.))
                .pr(px(2.))
                .child(Self::nav_count(all))
                .when(ALL.into_iter().any(|kind| !self.is_pinned(kind)), |row| row.child(
                    icon_button("add-shortcut", paths::PLUS, 14., secondary_color())
                        .size(px(22.))
                        .debug_selector(|| "add-shortcut".to_string())
                        .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.sidebar_position = event.position();
                            this.toggle_popover(Popover::AddShortcut, cx);
                        })),
                )),
            )
            .children(crate::templates::ALL.into_iter().filter(|kind| self.is_pinned(*kind)).map(|kind| {
                Self::nav_row(
                    (ElementId::from("nav-shortcut"), kind.key()),
                    kind.art(17.).into_any_element(),
                    kind.shortcut_label().into(),
                    is(Nav::All) && self.category == Some(kind),
                )
                .debug_selector(|| format!("shortcut-{}", kind.key()))
                .on_mouse_down(MouseButton::Right, cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.sidebar_position = event.position;
                    this.popover = Some(Popover::Sidebar(Some(kind)));
                    cx.notify();
                }))
                .child(Self::nav_count(self.count(|item| item.template == kind)))
                .on_click(cx.listener(move |this, _, window, cx| this.select_scope(Nav::All, Some(kind), window, cx)))
            }))
            .child(
                self.nav_item(
                    "nav-favorites",
                    icon(paths::STAR, 15., AMBER).into_any_element(),
                    crate::language::tr("Favoris").into(),
                    is(Nav::Favorites),
                    Nav::Favorites,
                    cx,
                )
                .child(Self::nav_count(favorites)),
            )
            .child(self.quick_row(shortcuts::Quick::Codes, cx))
            .child(self.quick_row(shortcuts::Quick::Agents, cx))
            .child(self.nav_item(
                "nav-watchtower",
                icon(paths::SHIELD, 15., 0x248a3d).into_any_element(),
                "Watchtower".into(),
                matches!(self.nav, Nav::Watchtower | Nav::Issue(_)) && !searching,
                Nav::Watchtower,
                cx,
            ));

        let mut vaults = div().flex_none().flex().flex_col().gap(px(2.)).child(
            div()
                .h(px(34.))
                .pb(px(4.))
                .px(px(8.))
                .flex()
                .items_center()
                .justify_between()
                .child(section_heading(&self.vaults_heading()))
                .child(
                    icon_button("add-vault", paths::PLUS, 14., secondary_color())
                        .on_click(cx.listener(|this, _, window, cx| this.center.update(cx, |center, cx| center.toggle_new_vault(window, cx)))),
                ),
        );
        if self.offers_general() {
            vaults = vaults.child(
                self.nav_item(
                    "nav-general",
                    icon(paths::USERS, 16., accent_color()).into_any_element(),
                    crate::language::tr("General").into(),
                    is(Nav::General),
                    Nav::General,
                    cx,
                ).child(Self::nav_count(self.count(|item| self.in_general(item.vault_id)))),
            );
        }
        let mut list = self.vault_list(layout.len(), cx);
        for (index, top, dragged) in layout {
            let vault = &self.vaults[index];
            if dragged {
                list = list.child(div().absolute().top(top).left_0().right_0().h(px(34.))
                    .rounded(px(8.)).bg(neutral_tint(HOVER_ALPHA)));
                continue;
            }
            let leading = vault_order::leading(vault);
            let mut row = self.nav_item(
                ("vault", vault.id.as_u128() as usize),
                leading,
                self.vault_label(vault),
                is(Nav::Vault(vault.id)),
                Nav::Vault(vault.id),
                cx,
            );
            if vault.shared {
                row = row.child(icon(paths::USERS, 13., tertiary_color()));
            }
            // The web build keeps 26 px at the right of every vault but Personal for the
            // "share" button that appears under the pointer.
            let (id, line) = (vault.id, SharedString::from(format!("vault-line-{}", vault.id)));
            list = list.child(
                div()
                    .absolute().top(top).left_0().right_0()
                    .debug_selector(move || format!("vault-row-{index}"))
                    .group(line.clone())
                    .id(("item-drop", index))
                    .map(|line| self.item_drop_target(line, vault, cx))
                    .flex()
                    .items_center()
                    .on_mouse_down(MouseButton::Right, cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        if this.origins.vaults.contains_key(&id) { return; }
                        this.center.update(cx, |center, cx| center.open_vault_menu(id, event.position, window, cx));
                    }))
                    .child(self.draggable_vault(row, vault, cx).flex_1().min_w_0())
                    .when(!vault.personal && !self.origins.vaults.contains_key(&vault.id), |row| {
                        row.child(
                            icon_button(("share-vault", vault.id.as_u128() as usize), SHARE_ICON, 13., secondary_color())
                                .size(px(26.))
                                .invisible()
                                .group_hover(line, |style| style.visible())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.center.update(cx, |center, cx| center.open_vault_page(id, Tab::People, window, cx));
                                })),
                        )
                    }),
            );
        }
        vaults = vaults.child(list).children(self.center.read(cx).new_vault_form());

        // The tags in use, folded away until asked for; the section is empty without any.
        let known_tags = self.tags();
        let mut tags = div().flex().flex_col().gap(px(2.));
        if !self.tags_hidden && !known_tags.is_empty() {
            tags = tags.child(
                div()
                    .id("tags-toggle")
                    .pt(px(2.))
                    .pb(px(4.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .child(icon(if self.tags_open { paths::CHEVRON_DOWN } else { paths::CHEVRON_RIGHT }, 12., tertiary_color()))
                    .child(section_heading("TAGS"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.tags_open = !this.tags_open;
                        cx.notify();
                    })),
            );
            if self.tags_open {
                for (index, (tag, count)) in known_tags.into_iter().enumerate() {
                    let nav = Nav::Tag(tag.clone());
                    tags = tags.child(
                        self.nav_item(
                            ("tag", index),
                            icon(paths::TAG, 15., SLATE).into_any_element(),
                            tag,
                            is(nav.clone()),
                            nav,
                            cx,
                        )
                        .child(Self::nav_count(count)),
                    );
                }
            }
        }

        let bottom = div()
            .mt(px(6.))
            .pt(px(10.))
            .border_t_1()
            .border_color(neutral_tint(BORDER_ALPHA))
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(self.nav_item(
                "nav-archived",
                icon(paths::ARCHIVE, 15., SLATE).into_any_element(),
                crate::language::tr("Archivé").into(),
                is(Nav::Archived),
                Nav::Archived,
                cx,
            ).when(archived > 0, |row| row.child(Self::nav_count(archived))))
            .child(self.nav_item(
                "nav-trash",
                icon(paths::MINUS_CIRCLE, 15., SLATE).into_any_element(),
                crate::language::tr("Récemment supprimé").into(),
                is(Nav::Trash),
                Nav::Trash,
                cx,
            ).when(deleted > 0, |row| row.child(Self::nav_count(deleted))));

        div()
            .w(px(232.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(rgba_hex(crate::ui::sidebar_color(), 0.86))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, event: &MouseDownEvent, _, cx| {
                this.sidebar_position = event.position;
                this.popover = Some(Popover::Sidebar(None));
                cx.notify();
            }))
            .border_r_1()
            .border_color(neutral_tint(BORDER_ALPHA))
            // The strip under the traffic lights: it moves the window, as a title bar does.
            .child(
                div()
                    .id("sidebar-drag")
                    .h(px(36.))
                    .flex_none()
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move()),
            )
            .child(div().flex_none().pt(px(12.)).px(px(10.)).pb(px(8.)).child(account))
            .child(
                div()
                    .id("sidebar-scroll")
                    .track_scroll(&self.vault_order.scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pt(px(6.))
                    .px(px(10.))
                    .pb(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(top.flex_none())
                    .child(self.deadlines(cx))
                    .child(vaults)
                    .child(tags)
                    .child(bottom),
            )
            .child(
                div()
                    .flex_none()
                    .pt(px(8.))
                    .pb(px(12.))
                    .px(px(10.))
                    .border_t_1()
                    .border_color(neutral_tint(BORDER_ALPHA))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div().id("lock-sidebar").flex().items_center().gap(px(7.)).px(px(7.)).py(px(6.))
                            .rounded(px(7.)).hover(|style| style.bg(neutral_tint(HOVER_ALPHA)))
                            .text_size(px(12.)).text_color(rgb(secondary_color()))
                            .child(icon(paths::LOCK, 15., secondary_color())).child(crate::language::tr("Lock"))
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(MainEvent::Lock))),
                    )
                    .child(
                        icon_button("settings", paths::SETTINGS, 15., secondary_color())
                            .on_click(cx.listener(|this, _, window, cx| this.open_settings(window, cx))),
                    ),
            )
    }

    // ---- Top bar ---------------------------------------------------------------------------

    fn topbar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Only empty space can move the window. An input may consume the press
        // itself and keep receiving mouse moves outside the field.
        let drag_space = || div().on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move());
        let focused = self.search.focus_handle(cx).is_focused(window);
        let mut field = div().debug_selector(|| "main-search".to_string())
            .relative()
            .w_full()
            .h(px(32.))
            .rounded(px(9.))
            .border_1()
            .border_color(if focused { rgb(accent_color()).into() } else { neutral_tint(BORDER_STRONG_ALPHA) })
            .bg(rgb(if focused { surface_color() } else { subtle_color() }))
            .flex()
            .items_center()
            // The field's own text starts 10 px in: with it, the text begins 33 px from the edge.
            .pl(px(22.))
            .text_size(px(13.))
            .text_color(rgb(ink_color()))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.close_popover(cx);
                cx.stop_propagation();
            }))
            .child(
                div()
                    .absolute()
                    .left(px(10.))
                    .top(px(8.))
                    .child(icon(paths::SEARCH, 14., tertiary_color())),
            )
            .child(Input::new(&self.search).appearance(false).w_full());
        if focused {
            field = field.shadow(vec![BoxShadow {
                color: rgba_hex(accent_color(), 0.18),
                offset: point(px(0.), px(0.)),
                blur_radius: px(0.),
                spread_radius: px(3.),
                inset: false,
            }]);
        }
        div()
            .id("topbar")
            .h(px(52.))
            .flex_none()
            .px(px(16.))
            .gap(px(14.))
            .flex()
            .items_center()
            .bg(rgb(crate::ui::panel_color()))
            .border_b_1()
            .border_color(neutral_tint(BORDER_ALPHA))
            .child(self.arrows(cx))
            .child(
                div().flex_1().min_w_0().h_full().flex().flex_col()
                    .child(drag_space().flex_1())
                    .child(div().w_full().flex()
                        .child(drag_space().flex_1().h(px(32.)))
                        .child(div().w(px(440.)).max_w_full().min_w_0().child(field))
                        .child(drag_space().flex_1().h(px(32.))))
                    .child(drag_space().flex_1()),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                        this.close_popover(cx);
                        cx.stop_propagation();
                    }))
                    .child(
                        div()
                            .relative()
                            .child(
                                div()
                                    .id("help")
                                    .h(px(34.))
                                    .px(px(10.))
                                    .rounded(px(9.))
                                    .flex()
                                    .items_center()
                                    .text_size(px(13.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(accent_color()))
                                    .hover(|style| style.bg(neutral_tint(HOVER_ALPHA)))
                                    .child(crate::language::tr("Aide"))
                                    .on_click(cx.listener(|this, _, _, cx| this.toggle_popover(Popover::Help, cx))),
                            )
                            .when(self.popover == Some(Popover::Help), |wrap| {
                                let mut menu = Self::column_popover("help-menu").right_0().w(px(350.))
                                    .child(Self::help_action("help-tutorials", "Tutoriels")
                                        .on_click(cx.listener(|this, _, w, cx| this.open_tutorials(w, cx))));
                                for (index, (label, url)) in HELP_LINKS.into_iter().enumerate() {
                                    menu = menu.child(
                                        Self::help_action(("help-link", index), label)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.close_popover(cx);
                                                cx.open_url(url);
                                            })),
                                    );
                                }
                                // What the keyboard does in this window, then which build this is.
                                menu = menu
                                    .child(div().flex_none().h(px(1.)).mx(px(10.)).my(px(5.)).bg(neutral_tint(BORDER_ALPHA)))
                                    .child(div().flex_none().px(px(10.)).pt(px(4.)).child(section_heading(&crate::language::tr("Keyboard shortcuts").to_uppercase())));
                                for (label, keys) in SHORTCUTS {
                                    menu = menu.child(
                                        div()
                                            .flex_none()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .py(px(6.))
                                            .px(px(10.))
                                            .text_size(px(13.5))
                                            .child(crate::language::tr(label))
                                            .child(div().text_color(rgb(secondary_color())).child(keys)),
                                    );
                                }
                                menu = menu
                                    .child(div().flex_none().h(px(1.)).mx(px(10.)).my(px(5.)).bg(neutral_tint(BORDER_ALPHA)))
                                    .child(
                                        div()
                                            .flex_none()
                                            .py(px(6.))
                                            .px(px(10.))
                                            .text_size(px(12.))
                                            .text_color(rgb(secondary_color()))
                                            .child(concat!("LocalVault ", env!("CARGO_PKG_VERSION"), ", fenêtre Rust")),
                                    );
                                wrap.child(deferred(menu).with_priority(1))
                            }),
                    )
                    .child(
                        div()
                            .id("new-item")
                            .h(px(34.))
                            .px(px(13.))
                            .gap(px(6.))
                            .rounded(px(10.))
                            .bg(rgb(accent_color()))
                            .shadow(shadow(1., 2., 0.12))
                            .flex()
                            .items_center()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(0xffffff))
                            .hover(|style| style.bg(rgb(accent_hover_color())))
                            .child(icon(paths::PLUS, 14., 0xffffff))
                            .child(crate::language::tr("Nouvel élément"))
                            .on_click(cx.listener(|this, _, window, cx| this.open_picker(window, cx))),
                    ),
            )
    }

    // ---- Watchtower ------------------------------------------------------------------------

    /// The security page: the score, four figures, what to do first, how strong the passwords
    /// are and how each vault stands, then one count per kind of problem.
    fn watchtower_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let audit = &self.audit;
        let report = &audit.report;
        let score_color = |score: u32| match score {
            90.. => 0x248a3d,
            70..=89 => 0x68b92e,
            50..=69 => AMBER,
            _ => 0xff3b30,
        };
        let verdict = match report.score {
            90.. => "Excellent",
            70..=89 => "Bon",
            50..=69 => "À améliorer",
            _ => "Fragile",
        };
        let header = card_shell()
            .p(px(22.))
            .flex_row()
            .items_center()
            .gap(px(22.))
            .child(
                div()
                    .flex_none()
                    .size(px(118.))
                    .rounded_full()
                    .border_8()
                    .border_color(rgb(score_color(report.score)))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .child(div().text_size(px(36.)).line_height(relative(1.05)).font_weight(FontWeight::BOLD).child(report.score.to_string()))
                    .child(div().text_size(px(12.)).text_color(rgb(secondary_color())).child(verdict)),
            )
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .flex_1()
                    .child(div().text_size(px(22.)).font_weight(FontWeight::BOLD).child("Sécurité de vos comptes"))
                    .child(div().text_size(px(13.5)).text_color(rgb(secondary_color())).child(match report.alerts.len() + audit.incidents.len() {
                        0 => "Aucune alerte dans les contrôles effectués.".to_string(),
                        1 => "1 alerte à traiter. Analysé à l'instant, sur cet ordinateur.".to_string(),
                        count => format!("{count} alertes à traiter. Analysé à l'instant, sur cet ordinateur."),
                    }))
                    .when(report.dismissed_count > 0, |column| {
                        column.child(div().text_size(px(12.5)).text_color(rgb(secondary_color())).child(match report.dismissed_count {
                            1 => "1 alerte ignorée n'est pas comptée.".to_string(),
                            count => format!("{count} alertes ignorées ne sont pas comptées."),
                        }))
                    })
                    .child(self.leaks_line(cx)),
            )
            .child(self.score_history());

        let figure = |label: &'static str, value: String| {
            div()
                .flex_1()
                .min_w(px(150.))
                .rounded(px(12.))
                .bg(neutral_tint(HOVER_ALPHA))
                .py(px(12.))
                .px(px(14.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(div().text_size(px(12.)).text_color(rgb(secondary_color())).child(label))
                .child(div().text_size(px(22.)).font_weight(FontWeight::BOLD).child(value))
        };
        let share = |value: Option<u32>| value.map_or("Aucun".to_string(), |value| format!("{value} %"));
        let figures = div()
            .flex()
            .flex_wrap()
            .gap(px(12.))
            .child(figure("Mots de passe", audit.strengths.iter().sum::<usize>().to_string()))
            .child(figure("Uniques", share(audit.unique_percent)))
            .child(figure("Avec 2FA", share(audit.two_factor_percent)))
            .child(figure(
                "Dernier changement moyen",
                match audit.average_age_days {
                    None => "Aucun".to_string(),
                    Some(0) => "Aujourd'hui".to_string(),
                    Some(days @ 1..=59) => format!("{days} j"),
                    Some(days) => format!("{} mois", days / 30),
                },
            ));

        let heading = |text: &'static str| div().text_size(px(14.5)).font_weight(FontWeight::BOLD).child(text);
        let mut first = card_shell().py(px(16.)).px(px(18.)).gap(px(4.)).child(heading("À corriger en premier"));
        if audit.actions.is_empty() {
            first = first.child(div().pt(px(6.)).text_size(px(13.)).text_color(rgb(secondary_color())).child("Rien à corriger pour le moment."));
        }
        for (index, action) in audit.actions.iter().enumerate() {
            let (issue, item) = (action.issue, action.item);
            first = first.child(
                div()
                    .id(("action", index))
                    .py(px(10.))
                    .border_t_1()
                    .border_color(neutral_tint(BORDER_ALPHA))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .size(px(32.))
                            .flex_none()
                            .rounded(px(9.))
                            .bg(rgba_hex(issue.tint(), 0.12))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(issue.icon(), 16., issue.tint())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).child(action.title.clone()))
                            .child(div().truncate().text_size(px(12.5)).text_color(rgb(secondary_color())).child(action.detail.clone())),
                    )
                    .child(
                        div()
                            .flex_none()
                            .py(px(3.))
                            .px(px(9.))
                            .rounded_full()
                            .bg(rgba_hex(0x248a3d, 0.12))
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(0x248a3d))
                            .child(if action.gain >= 1. { format!("+{:.0} pts", action.gain) } else { "moins de 1 pt".to_string() }),
                    )
                    .child(
                        div()
                            .flex_none()
                            .py(px(5.))
                            .px(px(12.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(neutral_tint(BORDER_ALPHA))
                            .text_size(px(13.))
                            .child("Voir"),
                    )
                    .hover(|style| style.bg(neutral_tint(HOVER_ALPHA)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_nav(Nav::Issue(issue), window, cx);
                        if let Some(item) = item {
                            this.select_item(item, cx);
                        }
                    })),
            );
        }

        let total: usize = audit.strengths.iter().sum();
        let mut bar = div().h(px(12.)).rounded_full().overflow_hidden().flex().bg(neutral_tint(BORDER_ALPHA));
        for (count, color) in audit.strengths.iter().zip([0x248a3d, 0x68b92e, AMBER, 0xff3b30]) {
            if *count > 0 {
                bar = bar.child(div().h_full().w(relative(*count as f32 / total.max(1) as f32)).bg(rgb(color)));
            }
        }
        let [strong, good, medium, weak] = audit.strengths;
        let strength = card_shell().flex_1().min_w(px(300.)).py(px(16.)).px(px(18.)).gap(px(12.)).child(heading("Robustesse")).child(if total == 0 {
            div().text_size(px(13.)).text_color(rgb(secondary_color())).child("Aucun mot de passe enregistré pour le moment.")
        } else {
            div().flex().flex_col().gap(px(10.)).child(bar).child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(secondary_color()))
                    .child(format!("{strong} forts · {good} bons · {medium} moyens · {weak} faibles")),
            )
        });

        let mut by_vault = card_shell().flex_1().min_w(px(300.)).py(px(16.)).px(px(18.)).gap(px(10.)).child(heading("Par coffre"));
        if audit.vault_scores.is_empty() {
            by_vault = by_vault.child(div().text_size(px(13.)).text_color(rgb(secondary_color())).child("Aucun identifiant enregistré pour le moment."));
        }
        for (vault, score) in &audit.vault_scores {
            let Some(name) = self.vaults.iter().find(|row| row.id == *vault).map(|row| row.name.clone()) else {
                continue;
            };
            by_vault = by_vault.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .text_size(px(12.5))
                    .child(div().w(px(110.)).flex_none().truncate().child(name))
                    .child(
                        div().flex_1().h(px(8.)).rounded_full().overflow_hidden().bg(neutral_tint(BORDER_ALPHA)).child(
                            div().h_full().w(relative(*score as f32 / 100.)).rounded_full().bg(rgb(score_color(*score))),
                        ),
                    )
                    .child(div().w(px(28.)).flex_none().text_right().child(score.to_string())),
            );
        }

        let mut counters = div().flex().flex_wrap().gap(px(12.));
        for (index, issue) in ISSUES.into_iter().enumerate() {
            let count = audit.ids(issue).len();
            let disabled = (issue == Issue::Leaked && self.leaks == Leaks::Off)
                || (issue == Issue::Incident && !self.watch.incidents_enabled());
            let unknown = (issue == Issue::Leaked && self.leaks != Leaks::Checked)
                || (issue == Issue::Incident && !self.watch.incidents_available());
            counters = counters.child(
                card_shell()
                    .id(("issue", index))
                    .flex_1()
                    .min_w(px(170.))
                    .py(px(14.))
                    .px(px(16.))
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(24.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(if count == 0 { secondary_color() } else { issue.tint() }))
                            .child(if disabled { "—".to_owned() } else if unknown { "?".to_string() } else { count.to_string() }),
                    )
                    .child(div().text_size(px(12.5)).text_color(rgb(secondary_color())).child(issue.title()))
                    .when(count > 0, |card| {
                        card.hover(|style| style.bg(rgb(crate::ui::hover_color())))
                            .on_click(cx.listener(move |this, _, window, cx| this.select_nav(Nav::Issue(issue), window, cx)))
                    }),
            );
        }

        div().id("watchtower").flex_1().min_h_0().overflow_y_scroll().bg(rgb(window_color())).child(
            div()
                .max_w(px(940.))
                .p(px(24.))
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(header)
                .child(figures)
                .child(first)
                .child(div().flex().flex_wrap().gap(px(14.)).child(strength).child(by_vault))
                .child(counters)
                .when_some(self.watch.notice.clone(), |d, text| d.child(div().text_size(px(13.)).child(text)))
                .when(self.watch.incidents_enabled(), |d| d.child(div().text_size(px(12.5)).text_color(rgb(secondary_color()))
                    .child("Comptes à vérifier · Une fuite sur un site ne signifie pas que votre compte a été touché.")))
                .children(self.watch.summary().into_iter().map(|line| div().text_size(px(12.)).text_color(rgb(secondary_color())).child(line)))
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(secondary_color()))
                        .child("Fuites : Have I Been Pwned (haveibeenpwned.com). Sites à clés d'accès : Passkeys Directory, par 2factorauth (CC BY 4.0). Sites à 2FA : 2FA Directory, par 2factorauth (licence MIT)."),
                ),
        )
    }

    /// Where the search for leaked passwords stands, with the one thing to do about it.
    fn leaks_line(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (text, action): (SharedString, Option<&'static str>) = match &self.leaks {
            Leaks::Off => (
                "Recherche de mots de passe divulgués désactivée dans Réglages › Confidentialité.".into(),
                Some("Réglages"),
            ),
            Leaks::Ready => ("Recherche de fuites prête.".into(), Some("Vérifier")),
            Leaks::Checking => ("Recherche de fuites en cours…".into(), None),
            Leaks::Checked => ("Recherche de mots de passe divulgués terminée.".into(), Some("Vérifier à nouveau")),
            Leaks::Failed(message) => (format!("Fuites non vérifiées : {message}").into(), Some("Réessayer")),
        };
        let off = self.leaks == Leaks::Off;
        div()
            .pt(px(6.))
            .flex()
            .items_center()
            .gap(px(12.))
            .child(div().flex_1().min_w_0().text_size(px(12.5)).text_color(rgb(secondary_color())).child(text))
            .when_some(action, |row, label| {
                row.child(
                    div()
                        .id("leaks-action")
                        .flex_none()
                        .py(px(5.))
                        .px(px(12.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(neutral_tint(BORDER_ALPHA))
                        .text_size(px(13.))
                        .hover(|style| style.bg(neutral_tint(HOVER_ALPHA)))
                        .child(label)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if off {
                                this.open_settings(window, cx);
                                if let Some((page, _)) = &this.settings {
                                    page.update(cx, |page, cx| page.show(crate::settings_page::Pane::Privacy, cx));
                                }
                            } else {
                                this.check_leaks(cx);
                            }
                        })),
                )
            })
    }

    /// The score of the last days, one bar a day it was kept for, and how far it moved.
    fn score_history(&self) -> impl IntoElement {
        let history = &self.audit.history;
        let column = div().flex_none().w(px(210.)).flex().flex_col().gap(px(8.));
        let (Some((first_day, first)), Some((last_day, last))) = (history.first(), history.last()) else {
            return column;
        };
        if history.len() < 2 {
            return column.child(div().text_size(px(12.5)).text_color(rgb(secondary_color())).child("Le suivi du score commence aujourd'hui."));
        }
        let mut bars = div().h(px(56.)).flex().items_end().gap(px(3.));
        for (_, score) in history {
            bars = bars.child(div().flex_1().h(relative((*score as f32 / 100.).max(0.04))).rounded(px(2.)).bg(rgb(0x68b92e)));
        }
        let days = last_day - first_day;
        let moved = match last.cmp(first) {
            std::cmp::Ordering::Greater => format!("+{} points en {days} j", last - first),
            std::cmp::Ordering::Less => format!("-{} points en {days} j", first - last),
            std::cmp::Ordering::Equal => format!("Stable depuis {days} j"),
        };
        column.child(bars).child(div().text_size(px(12.5)).text_color(rgb(secondary_color())).child(moved))
    }

    // ---- List ------------------------------------------------------------------------------

    fn items_column(&self, searching: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.visible_items(cx);
        let filter = self.filter_query(cx);
        let filtering = self.filter_open || !filter.is_empty();
        let (trigger_icon, trigger_label) = match self.category {
            None => (crate::templates::all_art(17.), crate::language::tr("Toutes les catégories")),
            Some(kind) => (kind.art(17.), kind.shortcut_label()),
        };
        let categories = div()
            .relative()
            .min_w_0()
            .child(
                div()
                    .id("categories")
                    .h(px(30.))
                    .px(px(10.))
                    .gap(px(8.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .bg(rgba_hex(0x1a6dff, 0.08))
                    .map(|trigger| if self.category.is_some() {
                        trigger.bg(rgb(0x6754d9)).text_color(rgb(0xffffff))
                    } else { trigger.hover(|style| style.bg(rgba_hex(0x1a6dff, 0.14))) })
                    .child(trigger_icon)
                    .child(div().min_w_0().truncate().text_size(px(13.5)).child(trigger_label))
                    .child(icon(paths::CHEVRON_DOWN, 13., if self.category.is_some() { 0xffffff } else { secondary_color() }))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_popover(Popover::Categories, cx))),
            )
            .when(self.popover == Some(Popover::Categories), |wrap| {
                let mut menu = Self::column_popover("categories-menu").left_0().w(px(279.)).max_h(px(424.));
                menu = menu.child(
                    Self::column_popover_item("category-all")
                        .child(crate::templates::all_art(20.))
                        .child(div().flex_1().min_w_0().truncate().child(crate::language::tr("Toutes les catégories")))
                        .when(self.category.is_none(), |item| item.child(icon(paths::CHECK, 14., accent_color())))
                        .on_click(cx.listener(|this, _, _, cx| this.choose_category(None, cx))),
                );
                for (index, kind) in ALL.into_iter().enumerate() {
                    if index > 0 && ALL[index - 1].primary() && !kind.primary() {
                        menu = menu.child(div().flex_none().h(px(1.)).mx(px(10.)).my(px(5.)).bg(neutral_tint(BORDER_ALPHA)));
                    }
                    menu = menu.child(
                        Self::column_popover_item(("category", index))
                            .child(kind.art(20.))
                            .child(div().flex_1().min_w_0().truncate().child(kind.shortcut_label()))
                            .when(self.category == Some(kind), |item| item.child(icon(paths::CHECK, 14., accent_color())))
                            .on_click(cx.listener(move |this, _, _, cx| this.choose_category(Some(kind), cx))),
                    );
                }
                wrap.child(deferred(menu).with_priority(1))
            });

        let filter_button = icon_button("filter", paths::FILTER_LIST, 15., if filtering { accent_color() } else { secondary_color() })
            .when(filtering, |button| button.bg(rgba_hex(0x1a6dff, 0.12)))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_filter(window, cx)));
        let sort = div()
            .relative()
            .child(
                icon_button("sort", paths::SORT, 15., secondary_color())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_popover(Popover::Sort, cx))),
            )
            .when(self.popover == Some(Popover::Sort), |wrap| {
                let mut menu = Self::column_popover("sort-menu").right_0().w(px(300.4)).child(
                    div()
                        .pt(px(5.))
                        .px(px(9.))
                        .pb(px(4.))
                        .text_size(px(11.))
                        .font_weight(FontWeight::BOLD)
                        .child(tracked("TRIER PAR", 0.44)),
                );
                for (index, (mode, label)) in SORT_MODES.into_iter().enumerate() {
                    let active = self.list_order() == mode;
                    menu = menu.child(
                        Self::column_popover_item(("sort-mode", index))
                            .child(div().flex_1().min_w_0().truncate().child(crate::language::tr(label)))
                            .when(active, |item| item.child(icon(paths::CHECK, 13., accent_color())))
                            .on_click(cx.listener(move |this, _, _, cx| this.choose_sort(mode, cx))),
                    );
                }
                wrap.child(deferred(menu).with_priority(1))
            });
        let bar = div()
            .h(px(47.))
            .flex_none()
            .px(px(10.))
            .flex()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(neutral_tint(BORDER_ALPHA))
            .child(categories)
            .child(div().flex().flex_none().gap(px(2.)).child(filter_button).child(sort));

        // `.inline-filter-row`: the field that narrows the list shown, under the bar.
        let filter_row = filtering.then(|| {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.))
                .py(px(6.))
                .px(px(10.))
                .border_b_1()
                .border_color(neutral_tint(BORDER_ALPHA))
                .bg(rgb(subtle_color()))
                .on_action(cx.listener(|this, _: &Escape, window, cx| {
                    if this.popover.is_some() {
                        this.close_popover(cx);
                    } else {
                        this.close_filter(window, cx);
                    }
                }))
                .child(icon(paths::SEARCH, 13., ink_color()))
                .child(div().flex_1().min_w_0().child(bare_input(&self.filter, 12.5, 20.1)))
                .when(!self.filter.read(cx).value().is_empty(), |row| {
                    row.child(
                        div()
                            .id("filter-clear")
                            .size(px(20.))
                            .flex_none()
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|style| style.bg(neutral_tint(HOVER_ALPHA)))
                            .child(icon(paths::CLOSE, 12., ink_color()))
                            .on_click(cx.listener(|this, _, window, cx| this.clear_filter(window, cx))),
                    )
                })
        });

        // `.trash-bar`: the bin empties itself after 30 days, or at once from here.
        let trash_bar = (self.nav == Nav::Trash && self.items.iter().any(|item| item.deleted)).then(|| {
            div()
                .flex_none()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .py(px(8.))
                .px(px(12.))
                .border_b_1()
                .border_color(neutral_tint(BORDER_ALPHA))
                .bg(rgb(subtle_color()))
                .text_size(px(12.))
                .text_color(rgb(secondary_color()))
                .child("Purge auto après 30 jours")
                .child(
                    small_button("empty-trash", "Vider la corbeille", ButtonTone::Danger)
                        .on_click(cx.listener(|this, _, _, cx| this.empty_trash(cx))),
                )
        });

        let mut list = div()
            .id("items-list")
            .track_scroll(&self.results_scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .py(px(6.))
            .px(px(8.))
            .flex()
            .flex_col()
            .gap(px(2.));
        if rows.is_empty() {
            list = list.child(
                div()
                    .py(px(28.))
                    .px(px(16.))
                    .text_center()
                    .text_size(px(13.))
                    .text_color(rgb(secondary_color()))
                    .child(if searching || !filter.is_empty() {
                        SharedString::from("Aucun résultat.")
                    } else {
                        match &self.nav {
                            Nav::General => crate::language::tr("Items from your shared vaults appear here.").into(),
                            Nav::Quick(_) => crate::language::tr("No matching items.").into(),
                            Nav::Favorites => "Aucun favori pour le moment.".into(),
                            Nav::Archived => "Aucun élément archivé.".into(),
                            Nav::Trash => "Aucun élément récemment supprimé.".into(),
                            Nav::Tag(tag) => format!("Aucun élément avec le tag « {tag} ».").into(),
                            Nav::Issue(_) => "Plus rien à signaler ici.".into(),
                            Nav::All | Nav::Vault(_) | Nav::Watchtower => "Aucun élément ici.".into(),
                        }
                    }),
            );
        }
        let total = rows.len();
        if total > 0 && !searching && self.list_order() == SortMode::Expiration {
            list = list.child(div().flex_none().pt(px(8.)).px(px(10.)).pb(px(4.))
                .child(section_heading(crate::language::tr("By expiration date"))));
        }
        let mut last_month = None;
        let mut last_favorite = None;
        for row in rows {
            if !searching && self.list_order() == SortMode::FavoritesFirst && last_favorite != Some(row.favorite) {
                let title = crate::language::tr(if row.favorite { "Favorites" } else { "Items" });
                list = list.child(div().flex_none().pt(px(8.)).px(px(10.)).pb(px(4.)).child(section_heading(title)));
                last_favorite = Some(row.favorite);
            }
            if !searching && self.list_order().groups_by_month() {
                let month = month_bucket(self.list_order().date(row));
                if last_month.as_ref() != Some(&month) {
                    list = list.child(
                        div()
                            .flex_none()
                            .pt(px(8.))
                            .px(px(10.))
                            .pb(px(4.))
                            .when(last_month.is_some(), |header| header.mt(px(2.)))
                            .text_size(px(11.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(ink_color()))
                            .child(tracked(&month, 0.55)),
                    );
                    last_month = Some(month);
                }
            }
            list = list.child(self.item_row(row, cx));
        }
        if total > 0 {
            let count = if total == 1 { "1 élément".into() } else { format!("{total} éléments") };
            list = list.child(div().flex_none().py(px(14.)).text_center().text_size(px(12.)).text_color(rgb(secondary_color())).child(count));
        }
        div()
            .w(px(304.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(rgb(crate::ui::panel_color()))
            .border_r_1()
            .border_color(neutral_tint(BORDER_ALPHA))
            .child(bar)
            .children(filter_row)
            .children(trash_bar)
            .child(list)
    }

    /// `.col-popover`: a menu hung 6 px under its button in the bar of the list.
    fn column_popover(id: &'static str) -> Stateful<Div> {
        div()
            .id(id)
            .absolute()
            .top(px(36.))
            .overflow_y_scroll()
            .occlude()
            .p(px(6.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .rounded(px(12.))
            .bg(rgb(surface_color()))
            .border_1()
            .border_color(neutral_tint(BORDER_ALPHA))
            .shadow(column_popover_shadow())
            .text_color(rgb(ink_color()))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    }

    /// A quiet row: the chosen one is told by its check mark alone, never by a tinted band.
    fn column_popover_item(id: impl Into<ElementId>) -> Stateful<Div> {
        div()
            .id(id)
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .py(px(7.))
            .px(px(10.))
            .rounded(px(8.))
            .text_size(px(13.5))
            .hover(|style| style.bg(neutral_tint(HOVER_ALPHA)))
    }

    fn help_action(id: impl Into<ElementId>, label: &'static str) -> Stateful<Div> {
        Self::column_popover_item(id)
            .child(div().flex_1().min_w_0().truncate().child(crate::language::tr(label)))
            .child(icon(paths::ARROW_RIGHT, 13., secondary_color()))
    }

    /// `drawAccountMenu()`: the accounts, then what concerns them, the settings and the lock.
    fn account_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let row = |id: ElementId| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(10.))
                .py(px(7.))
                .px(px(10.))
                .rounded(px(9.))
                .text_size(px(13.5))
                .font_weight(FontWeight::MEDIUM)
                .hover(|style| style.bg(neutral_tint(HOVER_ALPHA)))
        };
        let round = |path: &str| {
            div()
                .size(px(28.))
                .flex_none()
                .rounded_full()
                .bg(rgb(surface_color()))
                .border_2()
                .border_color(rgb(accent_color()))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(path, 14., accent_color()))
        };
        let label = |text: SharedString| div().flex_1().min_w_0().truncate().child(text);
        let separator = || div().flex_none().h(px(1.)).my(px(4.)).mx(px(6.)).bg(neutral_tint(BORDER_ALPHA));
        let entry = |id: &'static str, text: &'static str, keys: &'static str| {
            div()
                .id(id)
                .group(id)
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .py(px(8.))
                .px(px(10.))
                .rounded(px(8.))
                .text_size(px(13.))
                .hover(|style| style.bg(rgb(accent_color())).text_color(rgb(0xffffff)))
                .child(text)
                .when(!keys.is_empty(), |entry| {
                    entry.child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(tertiary_color()))
                            .group_hover(id, |style| style.text_color(rgba_hex(0xffffff, 0.85)))
                            .child(keys),
                    )
                })
        };
        let choose = |all: bool| {
            cx.listener(move |this: &mut Self, _: &ClickEvent, window, cx| {
                this.leave_collection(window, cx);
                this.choose_account(all, cx);
                this.update_scope_hint(window, cx);
            })
        };
        let narrowed = self.collections.active().is_some();
        let accounts = |start: Start| cx.listener(move |this: &mut Self, _: &ClickEvent, window, cx| this.open_accounts(start.clone(), window, cx));
        div()
            .id("account-menu")
            .absolute()
            .left(px(12.))
            .top(px(96.))
            .w(px(296.))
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
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                row("menu-all".into())
                    .child(round(paths::USERS))
                    .child(label(crate::language::tr(account_scope::ALL).into()))
                    .when(self.all_accounts && !narrowed, |row| row.child(icon(paths::CHECK, 15., accent_color())))
                    .on_click(choose(true)),
            )
            .children(self.menu_rows().into_iter().enumerate().map(|(index, (id, name, avatar))| {
                let current = id == self.account_id;
                row(("menu-account", index).into())
                    .child(avatar.draw(28.))
                    .child(label(name))
                    .when(current && !self.all_accounts && !narrowed, |row| row.child(icon(paths::CHECK, 15., accent_color())))
                    .child(if self.account_unlocked(id.as_deref()) {
                        icon(paths::LOCK_OPEN, 17., secondary_color())
                    } else {
                        icon(paths::LOCK, 17., ink_color())
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(id) = &id {
                            this.select_registered(id, window, cx);
                        } else {
                            this.leave_collection(window, cx);
                            this.choose_account(false, cx);
                            this.update_scope_hint(window, cx);
                        }
                    }))
            }))
            .child(
                row("menu-add-account".into())
                    .text_color(rgb(accent_color()))
                    .child(round(paths::PLUS))
                    .child(label(crate::language::tr("Ajouter ou rejoindre un compte…").into()))
                    .on_click(accounts(Start::Add)),
            )
            .children(self.collections_menu(cx))
            .child(separator())
            .child(entry("menu-profile", crate::language::tr("Profil…"), "").on_click(accounts(Start::Profile)))
            .child(entry("menu-collection", crate::language::tr("Créer une collection…"), "").on_click(cx.listener(|this, _, window, cx| this.open_collections(window, cx))))
            .when(self.organization_account && !self.all_accounts, |menu| menu.child(entry("menu-organisation", crate::language::tr("Organisation…"), "").on_click(cx.listener(|this, _, window, cx| {
                this.close_popover(cx);
                this.center.update(cx, |center, cx| center.open_organisation(window, cx));
            }))))
            .child(entry("menu-accounts", crate::language::tr("Gérer les comptes…"), "").on_click(accounts(Start::List)))
            .child(entry("menu-pair", crate::language::tr("Configurer un autre appareil…"), "").on_click(cx.listener(|this, _, window, cx| this.open_devices(window, cx))))
            .child(separator())
            .child(entry("menu-settings", crate::language::tr("Réglages…"), "⌘,").on_click(cx.listener(|this, _, window, cx| this.open_settings(window, cx))))
            .child(entry("menu-lock", crate::language::tr("Lock"), "⇧⌘L").on_click(cx.listener(|this, _, _, cx| {
                this.close_popover(cx);
                cx.emit(MainEvent::Lock);
            })))
    }

    /// `.item-row`: 56 px high, the badge, two lines of text, then the star and the 2FA mark.
    fn item_row(&self, row: &ItemRow, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.selected == Some(row.id);
        let in_trash = self.nav == Nav::Trash && row.deleted;
        let subtitle = if in_trash {
            format!("Expire dans {} j", days_left_in_trash(row.deleted_at))
        } else if !row.subtitle.is_empty() {
            row.subtitle.clone()
        } else {
            String::new()
        };
        let title = if row.title.is_empty() { "Sans titre".to_string() } else { row.title.clone() };
        let mut trailing = div().flex_none().flex().items_center().gap(px(5.));
        let mut has_trailing = false;
        if row.favorite && !in_trash {
            trailing = trailing.child(icon(paths::STAR, 13., if active { 0xfde68a } else { AMBER }));
            has_trailing = true;
        }
        if row.has_passkey && !in_trash {
            trailing = trailing.child(crate::ui::passkey_glyph(17., if active { 0xffffff } else { passkeys::VIOLET }));
            has_trailing = true;
        }
        if !row.deleted && !row.archived && let Some(date) = row.expiry
            && let Some(badge) = self.expiry_badge(date, active) {
            trailing = trailing.child(badge);
            has_trailing = true;
        }
        if row.has_totp && !in_trash {
            trailing = trailing.child(
                div()
                    .py(px(2.))
                    .px(px(6.))
                    .rounded(px(6.))
                    .text_size(px(10.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .map(|badge| {
                        if active {
                            badge.bg(rgba_hex(0xffffff, 0.22)).text_color(rgb(0xffffff))
                        } else {
                            badge.bg(rgba_hex(0x20ae70, 0.13)).text_color(rgb(if crate::ui::is_dark() { 0x62da99 } else { 0x14734c }))
                        }
                    })
                    .child("2FA"),
            );
            has_trailing = true;
        }
        let id = row.id;
        div()
            .id(("item", row.id.as_u128() as usize))
            .h(px(self.look.row_height()))
            .flex_none()
            .px(px(10.))
            .gap(px(self.look.row_gap()))
            .rounded(px(9.))
            .flex()
            .items_center()
            .map(|line| {
                if active {
                    line.bg(rgb(accent_color()))
                } else {
                    line.hover(|style| style.bg(neutral_tint(HOVER_ALPHA)))
                }
            })
            .child(self.badge(row.id, row.kind, &row.title, &row.hosts, BadgeSize::of_row(self.look)).unwrap_or_else(|| match row.card_network {
                Some(network) => card_network_badge(network, BadgeSize::of_row(self.look)),
                None => item_badge(row.template, &row.title, &row.first_url, BadgeSize::of_row(self.look)),
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(if active { 0xffffff } else { ink_color() }))
                            .child(title),
                    )
                    .when(!subtitle.is_empty(), |labels| labels.child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(if active {
                                rgba_hex(0xffffff, 0.84)
                            } else {
                                rgb(secondary_color()).into()
                            })
                            .child(subtitle),
                    )),
            )
            .when(has_trailing, |line| line.child(trailing))
            .when(active, |row| row.debug_selector(|| "active-entry-row".to_owned()))
            .map(|line| self.draggable_item(line, row, cx))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                this.open_item_actions(id, event.position, window, cx);
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.selected != Some(id) { this.remember_place(cx) }
                this.select_item(id, cx);
            }))
    }

    // ---- Detail ----------------------------------------------------------------------------

    fn detail_column(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let column = div()
            .id("detail")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .bg(rgb(detail_color()))
            .pt(px(26.))
            .px(px(32.))
            .pb(px(48.));
        let media = self.category == Some(Template::Media) && !matches!(self.nav, Nav::Archived | Nav::Trash);
        let Some(item) = &self.detail else {
            if media {
                return column.child(div().max_w(px(480.)).mx_auto().pt(px(48.)).child(self.media_zone(false, cx)));
            }
            // `.empty-state`: the drawing sits in the middle of the window height less 140 px.
            let height = (window.viewport_size().height - px(140.)).max(px(240.));
            return column.child(
                div().h(height).flex().items_center().justify_center().child(
                    img(self.empty_art.clone()).size(px(240.)).flex_none(),
                ),
            );
        };
        let mut inner = div()
            .w_full()
            .max_w(px(660.))
            .mx_auto()
            .flex()
            .flex_col()
            .gap(px(18.))
            .when(item.deleted || item.archived, |inner| inner.child(self.status_banner(item, cx)))
            .child(self.detail_head(item, cx))
            .when(item.deleted || item.archived, |inner| inner.children(self.journal_card()))
            .when_some(self.linked_banner(cx), |column, banner| column.child(banner));

        let mut card = Card::default();
        let template = Template::of(item);
        if matches!(template, Template::Document | Template::Media) && (!item.attachments.is_empty() || !item.deleted) {
            inner = inner.child(self.attachments_card(item, cx));
            if media { inner = inner.child(self.media_zone(false, cx)); }
        }
        let fields = |slot| item.custom_fields.iter().enumerate().filter(move |(_, field)| {
            field_slot(&field.kind, &field.name, !field.section.trim().is_empty()) == slot
        });
        for (index, field) in fields(FieldSlot::Email) {
            if field.value.trim().is_empty() { continue; }
            let label = if field.name.is_empty() { crate::language::tr("Email address") } else { &field.name };
            card.push(self.value_row(("field", index), label.to_owned(), &field.value, RowKind::Plain, cx));
        }
        if !item.username.trim().is_empty() {
            card.push(self.value_row("username", "Nom d'utilisateur", &item.username, RowKind::Plain, cx));
        }
        if !item.password.is_empty() {
            card.push(self.value_row("password", "Mot de passe", &item.password, RowKind::Password, cx));
        }
        if let Some(uri) = &item.totp_uri {
            card.push(self.totp_row(item.id, uri, cx));
        }
        for (index, url) in item.urls.iter().filter(|url| !url.is_empty()).enumerate() {
            let label = if index == 0 { "Site web".to_string() } else { format!("Site web {}", index + 1) };
            card.push(self.value_row(("url", index), label, url, RowKind::Link, cx));
        }
        for (index, field) in fields(FieldSlot::Website) {
            if field.value.trim().is_empty() { continue; }
            let label = if field.name.is_empty() { crate::language::tr("Website") } else { &field.name };
            card.push(self.value_row(("field", index), label.to_owned(), &field.value, RowKind::Link, cx));
        }
        for passkey in &item.passkeys {
            card.push(passkeys::passkey_row(passkey, &item.tags));
        }
        let mut recovery = Card::default();
        let mut access = Card::default();
        let mut sections: Vec<(&str, Card)> = Vec::new();
        for (index, field) in fields(FieldSlot::Other) {
            if field.kind == MARKER || field.kind == "strict_host_match" || (field.name.is_empty() && field.value.is_empty()) {
                continue;
            }
            if field.section.trim().is_empty() && let Some(date) = crate::expiry::field_date(field) {
                access.push(self.expiry_row(index, field, date, cx));
                continue;
            }
            if field.kind == "recovery_codes" {
                let codes = crate::editor::parse_recovery_codes(&field.value);
                if !codes.is_empty() {
                    let name = if field.name.is_empty() { crate::language::tr("Recovery codes") } else { &field.name };
                    let title = if field.section.is_empty() { name.to_owned() } else { format!("{} · {name}", field.section) };
                    recovery.push(self.recovery_row(item.id, index, title, codes, cx));
                    continue;
                }
            }
            let secret = matches!(field.kind.as_str(), "password" | "security" | "concealed" | "recovery_codes");
            let name = if field.name.is_empty() { "Champ" } else { field.name.as_str() };
            let row = self.value_row(
                ("field", index),
                name.to_string(),
                &field.value,
                if secret { RowKind::Secret } else { RowKind::Plain },
                cx,
            );
            let section = field.section.trim();
            if section.is_empty() {
                card.push(row);
            } else if let Some((_, existing)) = sections.iter_mut().find(|(name, _)| *name == section) {
                existing.push(row);
            } else {
                let mut created = Card::default();
                created.push(row);
                sections.push((section, created));
            }
        }
        if !card.is_empty() {
            if matches!(item.kind, ItemKind::Login | ItemKind::Api) {
                let title = if item.kind == ItemKind::Api { "API key" } else { "Sign-in" };
                inner = inner.child(div().mb(px(-8.)).text_size(px(14.)).font_weight(FontWeight::SEMIBOLD)
                    .child(crate::language::tr(title)));
            }
            inner = inner.child(card.build());
        }
        if !recovery.is_empty() {
            inner = inner.child(div().mb(px(-8.)).text_size(px(14.)).font_weight(FontWeight::SEMIBOLD)
                .child(crate::language::tr("Recovery"))).child(recovery.build());
        }
        if !item.archived && !item.deleted && (matches!(item.kind, ItemKind::Api | ItemKind::Ssh)
            || self.nav == Nav::Quick(shortcuts::Quick::Agents))
            && let Some(vault) = self.vaults.iter().find(|v| v.id == item.vault_id) {
            access.push(self.agent_rule(vault, cx));
        }
        if !access.is_empty() {
            inner = inner.child(div().mb(px(-8.)).text_size(px(14.)).font_weight(FontWeight::SEMIBOLD)
                .child(crate::language::tr("Access and expiration"))).child(access.build());
        }
        for (name, section) in sections {
            inner = inner
                .child(
                    div()
                        .mt(px(4.))
                        .mb(px(-8.))
                        .ml(px(4.))
                        .text_size(px(12.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(tertiary_color()))
                        .child(tracked(&name.to_uppercase(), 0.36)),
                )
                .child(section.build());
        }
        if !item.notes.is_empty() {
            let mut notes = Card::default();
            notes.push(
                div().py(px(13.)).px(px(16.)).flex().flex_col().gap(px(2.)).child(row_label("Remarques")).child(
                    if self.markdown_notes {
                        markdown::note(&item.notes)
                    } else {
                        div().text_size(px(14.)).text_color(rgb(ink_color())).child(item.notes.to_string())
                    },
                ),
            );
            inner = inner.child(notes.build());
        }
        if !item.deleted
            && let Some(card) = self.wifi_qr_card(item, cx)
        {
            inner = inner.child(card);
        }
        if !matches!(template, Template::Document | Template::Media) && (!item.attachments.is_empty() || !item.deleted) {
            inner = inner.child(self.attachments_card(item, cx));
        }
        if !item.deleted && !item.archived {
            inner = inner.child(div().flex().flex_wrap().justify_between().gap(px(8.))
                .child(small_button("link", crate::language::tr("Add to another vault…"), ButtonTone::Ghost)
                    .on_click(cx.listener(|this, _, window, cx| this.open_transfer(transfer::Kind::Copy, window, cx))))
                .child(self.journal_button(cx))).children(self.journal_card());
        }
        column.child(inner.children(self.last_use_note()))
    }

    /// `.item-status-banner`: what happened to an entry of the bin or of the archive, and the
    /// two ways out.
    fn status_banner(&self, item: &Item, cx: &mut Context<Self>) -> Div {
        let id = item.id;
        let banner = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .py(px(11.))
            .px(px(14.))
            .rounded(px(12.))
            .border_1()
            .text_size(px(13.));
        let actions = div().flex().flex_wrap().items_center().gap(px(8.))
            .child(self.journal_button(cx));
        if item.deleted {
            let days = days_left_in_trash(item.deleted_at);
            return banner
                .bg(rgba_hex(danger_color(), 0.1))
                .border_color(rgba_hex(0xff3b30, 0.22))
                .text_color(rgb(danger_color()))
                .child(div().flex_1().min_w_0().child(format!(
                    "Dans la corbeille · suppression définitive dans {days} jour{}.",
                    if days > 1 { "s" } else { "" }
                )))
                .child(
                    actions
                        .child(
                            small_button("restore", "Restaurer", ButtonTone::Primary)
                                .on_click(cx.listener(move |this, _, _, cx| this.restore(id, cx))),
                        )
                        .child(
                            small_button("purge", "Supprimer définitivement", ButtonTone::Danger)
                                .on_click(cx.listener(move |this, _, _, cx| this.purge(id, cx))),
                        ),
                );
        }
        banner
            .bg(rgb(subtle_color()))
            .border_color(neutral_tint(BORDER_ALPHA))
            .text_color(rgb(secondary_color()))
            .child(div().flex_1().min_w_0().child("Cet élément est archivé et masqué des vues courantes."))
            .child(
                actions
                    .child(
                        small_button("unarchive", "Désarchiver", ButtonTone::Primary)
                            .on_click(cx.listener(move |this, _, _, cx| this.set_archived(id, false, cx))),
                    )
                    .child(
                        small_button("trash", "Supprimer", ButtonTone::Danger)
                            .on_click(cx.listener(move |this, _, _, cx| this.move_to_trash(id, cx))),
                    ),
            )
    }

    /// `.detail-head`: the large badge, the title, where it lives, then the row of actions.
    fn detail_head(&self, item: &Item, cx: &mut Context<Self>) -> impl IntoElement {
        let id = item.id;
        let favorite = item.favorite;
        let kind = item.kind;
        let first_url = item.urls.first().cloned().unwrap_or_default();
        let subtitle = crate::site_icons::normalize_host(&first_url)
            .unwrap_or_else(|| Template::of(item).label().to_string());
        let vault = self.vaults.iter().find(|vault| vault.id == item.vault_id);
        let mut identity_text = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .items_start()
            .child(
                div()
                    .text_size(px(22.))
                    .line_height(px(26.4))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(ink_color()))
                    .child(if item.title.is_empty() { "Sans titre".to_string() } else { item.title.clone() }),
            )
            .child(
                div()
                    .mt(px(2.))
                    .text_size(px(13.))
                    .text_color(rgb(secondary_color()))
                    .child(subtitle),
            );
        let mut chips = div().flex().flex_wrap().items_center().gap(px(6.)).mt(px(3.));
        if let Some(vault) = vault {
            chips = chips.child(
                div()
                    .my(px(2.))
                    .py(px(2.))
                    .px(px(8.))
                    .rounded_full()
                    .bg(rgb(subtle_color()))
                    .text_color(rgb(secondary_color()))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.vault_label(vault)),
            );
        }
        if !item.tags.is_empty() && !item.deleted {
            let mut tags = div().flex().flex_wrap().gap(px(6.)).py(px(2.));
            for (index, tag) in item.tags.iter().enumerate() {
                let chosen = SharedString::from(tag.clone());
                tags = tags.child(
                    div()
                        .id(("detail-tag", index))
                        .on_click(cx.listener(move |this, _, _, cx| this.show_tag(chosen.clone(), cx)))
                        .py(px(2.))
                        .px(px(8.))
                        .rounded_full()
                        .bg(rgba_hex(accent_color(), 0.13))
                        .text_color(rgb(accent_color()))
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(tag.clone()),
                );
            }
            chips = chips.child(tags);
        }
        identity_text = identity_text.child(chips);
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(16.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .min_w_0()
                    .flex_1().min_w(px(180.))
                    .child(self.badge(item.id, item.kind, &item.title, &crate::site_icons::hosts(&item.urls), BadgeSize::Large).unwrap_or_else(|| match list_line(item).card_network {
                        Some(network) => card_network_badge(network, BadgeSize::Large),
                        None => item_badge(Template::of(item), &item.title, &first_url, BadgeSize::Large),
                    }))
                    .child(identity_text)
                    .when_some(self.entry_alerts(item, cx), |header, bell| header.child(bell)),
            )
            .when(!item.deleted && !item.archived, |head| {
                head.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            icon_button("favorite", paths::STAR, 16., if favorite { AMBER } else { secondary_color() })
                                .on_click(cx.listener(move |this, _, _, cx| this.toggle_favorite(id, !favorite, cx))),
                        )
                        .child(small_button("edit", crate::language::tr("Edit item"), ButtonTone::Secondary).on_click(cx.listener(
                            move |this, _, window, cx| {
                                let existing = this.detail.clone();
                                this.open_editor(kind, existing, window, cx);
                            },
                        )))
                        .child(small_button("item-actions", "•••", ButtonTone::Ghost)
                            .debug_selector(|| "detail-actions".into())
                            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                                this.open_item_actions(id, event.position(), window, cx);
                            }))),
                )
            })
    }

    /// `makeDetailRow()`: a label over its value, and at the right what can be done with it.
    fn value_row(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        value: &str,
        kind: RowKind,
        cx: &mut Context<Self>,
    ) -> Div {
        let label: SharedString = label.into();
        let id: ElementId = id.into();
        let key: SharedString = format!("{id:?}").into();
        let masked = matches!(kind, RowKind::Password | RowKind::Secret);
        let revealed = self.revealed.contains(&key);
        let shown = if masked && !revealed { MASK.to_string() } else { value.to_string() };
        let mut text = div().truncate().text_color(rgb(ink_color()));
        text = match kind {
            RowKind::Password | RowKind::Secret => text.font_family(FONT_MONO).text_size(px(13.5)),
            RowKind::Link => text.text_size(px(14.)).text_color(rgb(accent_color())).underline(),
            RowKind::Plain => text.text_size(px(14.)),
        };
        let mut actions = div().flex_none().flex().items_center().gap(px(8.));
        if kind == RowKind::Password
            && let Some(strength) = password_strength(value)
        {
            actions = actions.child(
                div()
                    .mr(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(secondary_color()))
                    .child(strength.label)
                    .child(ring(strength.ratio, strength.color, secondary_color(), 16.)),
            );
        }
        if masked {
            if kind == RowKind::Password {
                let large_label = label.clone();
                let large_text = Zeroizing::new(value.to_string());
                actions = actions.child(
                    icon_button((ElementId::from(key.clone()), "large"), paths::LARGE_TYPE, 15., secondary_color()).on_click(
                        cx.listener(move |this, _, _, cx| this.open_large_type(large_label.clone(), large_text.clone(), cx)),
                    ),
                );
            }
            let toggle_key = key.clone();
            actions = actions.child(
                icon_button(
                    (ElementId::from(key.clone()), "eye"),
                    if revealed { paths::EYE_OFF } else { paths::EYE },
                    16.,
                    secondary_color(),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_reveal(toggle_key.clone(), cx))),
            );
        }
        let copied = Zeroizing::new(value.to_string());
        let copy_label = label.clone();
        actions = actions.child(
            small_button(
                (ElementId::from(key), "copy"),
                "Copier",
                if kind == RowKind::Password { ButtonTone::Primary } else { ButtonTone::Secondary },
            )
            .on_click(cx.listener(move |this, _, _, cx| this.copy(&copy_label, copied.clone(), cx))),
        );
        div()
            .py(px(13.))
            .px(px(16.))
            .gap(px(14.))
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(row_label(label))
                    .child(text.child(shown)),
            )
            .child(actions)
    }

    // A code may roll over between rendering and clicking. Resolve the same entry again.
    fn current_totp(&mut self, id: Uuid, cx: &mut Context<Self>) -> Option<Zeroizing<String>> {
        let item = self.detail.as_ref().filter(|item| item.id == id)?;
        match totp_now(item.totp_uri.as_ref()?) {
            Ok(code) => Some(Zeroizing::new(code.code)),
            Err(err) => {
                self.show_toast(format!("Code indisponible : {err}").into(), cx);
                None
            }
        }
    }

    fn enlarge_totp(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if let Some(code) = self.current_totp(id, cx) {
            self.open_large_type("Mot de passe à usage unique".into(), Zeroizing::new(format_totp(&code)), cx);
        }
    }

    /// `.totp-row`: the current code, the seconds it has left, and the copy button.
    fn totp_row(&self, id: Uuid, uri: &str, cx: &mut Context<Self>) -> Div {
        let copy = div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(row_label(crate::language::tr("Verification code")));
        let mut actions = div().flex_none().flex().items_center().gap(px(8.));
        let copy = match totp_now(uri) {
            Ok(code) => {
                let seconds = code.seconds_remaining;
                let period = code.period.max(1);
                let ring_color = if seconds <= 5 {
                    0xff3b30
                } else if seconds <= 10 {
                    AMBER
                } else {
                    accent_color()
                };
                actions = actions
                    .child(icon_button("totp-large", paths::LARGE_TYPE, 15., secondary_color())
                        .on_click(cx.listener(move |this, _, _, cx| this.enlarge_totp(id, cx))))
                    .when(self.detail.as_ref().is_some_and(|item| !item.archived && !item.deleted), |actions| {
                        actions.child(small_button("totp-move", "Déplacer", ButtonTone::Secondary)
                            .on_click(cx.listener(|this, _, window, cx| this.open_transfer(transfer::Kind::MoveCode, window, cx))))
                    })
                    .child(
                        small_button("totp-copy", crate::language::tr("Copy"), ButtonTone::Secondary).on_click(
                            cx.listener(move |this, _, _, cx| {
                                if let Some(code) = this.current_totp(id, cx) {
                                    this.copy("Code 2FA", code, cx);
                                }
                            }),
                        ),
                    );
                copy.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(18.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(accent_color()))
                                .child(tracked(&format_totp(&code.code), 0.72)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .child(ring(seconds as f32 / period as f32, ring_color, secondary_color(), 17.))
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(secondary_color()))
                                        .child(seconds.to_string()),
                                ),
                        ),
                )
            }
            Err(err) => copy.child(
                div()
                    .text_size(px(14.))
                    .text_color(rgb(crate::ui::danger_color()))
                    .child(format!("Code indisponible : {err}")),
            ),
        };
        div()
            .py(px(13.))
            .px(px(16.))
            .gap(px(14.))
            .flex()
            .items_center()
            .justify_between()
            .child(copy)
            .child(actions)
    }
}

impl Render for MainScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let searching = !self.search.read(cx).value().trim().is_empty();
        div()
            .size_full()
            .relative()
            .flex()
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &LockVault, _, cx| cx.emit(MainEvent::Lock)))
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| this.open_settings(window, cx)))
            // A click anywhere else, or Escape, closes the menu that is open.
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.close_popover(cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && matches!(this.modal, Some(Modal::Item(_))) {
                    this.close_modal(window, cx);
                    cx.stop_propagation();
                    return;
                }
                if event.keystroke.key == "escape" && this.vault_order.cancel(window, cx) {
                    cx.stop_propagation();
                    return;
                }
                if event.keystroke.key == "escape" && !this.cancel_media(window, cx) && !this.cancel_transfer(window, cx) && !this.close_large_type(cx) {
                    if this.devices.is_none() && !this.center.read(cx).is_open() && this.welcome.take().is_some() {
                        cx.notify();
                    }
                    else if this.tutorials.is_some() && this.popover.is_none() {
                        this.navigate(false, window, cx);
                    }
                    this.close_popover(cx);
                }
            }))
            .font_family(FONT_SANS)
            .text_size(px(self.look.base_text()))
            .line_height(relative(1.45))
            .bg(rgb(window_color()))
            .text_color(rgb(ink_color()))
            .when_some(self.tutorials, |root, guide| root.child(self.tutorial_page(guide, cx)))
            .when(self.tutorials.is_none(), |root| root
                .child(self.sidebar(searching, window, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .flex_col()
                        .child(self.topbar(window, cx))
                        .map(|column| {
                            if self.nav == Nav::Watchtower && !searching {
                                column.child(self.watchtower_page(cx))
                            } else {
                                column.child(
                                    div()
                                        .flex_1()
                                        .min_h_0()
                                        .flex()
                                        .child(self.items_column(searching, cx))
                                        .child(self.detail_column(window, cx)),
                                )
                            }
                        }),
                )
            )
            .when(self.popover == Some(Popover::Account), |root| root.child(self.account_menu(cx)))
            .when(matches!(self.popover, Some(Popover::Sidebar(_) | Popover::AddShortcut)), |root| {
                root.child(self.sidebar_menu(window, cx))
            })
            .map(|root| match self.popover {
                Some(Popover::Item(target)) => root.child(self.item_actions(target, window, cx)),
                _ => root,
            })
            .when_some(self.modal.as_ref(), |root, modal| match modal {
                Modal::Item(dialog) => root.child(self.item_dialog(dialog, cx)),
                Modal::Media(form) => root.child(self.media_layer(form, cx)),
                Modal::Editor(editor) => root.child(editor.clone()),
                Modal::Transfer(dialog) => root.child(self.transfer_layer(dialog, cx)),
            })
            .when_some(self.attachment_preview_layer(cx), |root, layer| root.child(layer))
            .when_some(self.large_type_layer(cx), |root, layer| root.child(layer))
            .when_some(self.otp_link_layer(cx), |root, layer| root.child(layer))
            .when_some(self.collections_layer(cx), |root, layer| root.child(layer))
            .when_some(self.welcome_layer(cx), |root, layer| root.child(layer))
            .child(self.center.clone())
            .when_some(self.settings.as_ref(), |root, (page, _)| {
                root.child(div().absolute().inset_0().occlude().child(page.clone()))
            })
            .when_some(self.devices.as_ref(), |root, (page, _)| {
                root.child(div().absolute().inset_0().occlude().child(page.clone()))
            })
            .when_some(self.accounts.as_ref(), |root, (page, _)| {
                root.child(div().absolute().inset_0().occlude().child(page.clone()))
            })
            .when_some(self.toast.clone(), |root, text| {
                root.child(
                    div()
                        .absolute()
                        .right(px(22.))
                        .bottom(px(22.))
                        .py(px(10.))
                        .px(px(16.))
                        .rounded_full()
                        .bg(rgba_hex(ink_color(), 0.92))
                        .shadow(shadow(10., 28., 0.22))
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(surface_color()))
                        .child(text),
                )
            })
    }
}

// ---- Pieces without state ------------------------------------------------------------------

/// Ask compatible clipboard managers to exclude sensitive copies from history.
#[cfg(target_os = "macos")]
fn copy_concealed(text: &str, _cx: &mut App) -> Result<(), String> {
    use objc2_app_kit::NSPasteboard;
    use objc2_foundation::{NSData, NSString};

    let pasteboard = NSPasteboard::generalPasteboard();
    pasteboard.clearContents();
    let empty = NSData::new();
    for marker in [
        "org.nspasteboard.TransientType",
        "org.nspasteboard.ConcealedType",
        "org.nspasteboard.AutoGeneratedType",
    ] {
        if !pasteboard.setData_forType(Some(&empty), &NSString::from_str(marker)) {
            return Err("Impossible de marquer la copie comme secrète.".into());
        }
    }
    // Write the secret last so a failed marker never leaves it on the pasteboard.
    let content = NSString::from_str(text);
    if !pasteboard.setString_forType(&content, &NSString::from_str("public.utf8-plain-text")) {
        return Err("Impossible d'écrire dans le presse-papiers.".into());
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn copy_concealed(text: &str, cx: &mut App) -> Result<(), String> {
    cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RowKind {
    Plain,
    Link,
    Password,
    Secret,
}

/// `.group-card`: white, rounded, a hairline between its rows.
#[derive(Default)]
struct Card {
    rows: Vec<Div>,
}

impl Card {
    fn push(&mut self, row: Div) {
        self.rows.push(row);
    }

    fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    fn build(self) -> Div {
        let mut card = card_shell();
        for (index, row) in self.rows.into_iter().enumerate() {
            card = card.child(if index == 0 {
                row
            } else {
                row.border_t_1().border_color(neutral_tint(BORDER_ALPHA))
            });
        }
        card
    }
}

fn card_shell() -> Div {
    div()
        .flex_none()
        .flex()
        .flex_col()
        .rounded(px(14.))
        .bg(rgb(surface_color()))
        .border_1()
        .border_color(neutral_tint(BORDER_ALPHA))
        .shadow(shadow(1., 3., 0.05))
}

fn row_label(label: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(11.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(secondary_color()))
        .child(label.into())
}

/// `.nav-heading span`: 11 px bold capitals, spaced by 0.66 px.
fn section_heading(text: &str) -> Div {
    div()
        .text_size(px(11.))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(tertiary_color()))
        .child(tracked(text, 0.66))
}

pub(crate) struct Category {
    pub label: &'static str,
    pub plural: &'static str,
}

/// `CATEGORIES`.
pub(crate) fn category(kind: ItemKind) -> Category {
    let (label, plural) = match kind {
        ItemKind::Login => ("Identifiant", "Identifiants"),
        ItemKind::SecureNote => ("Note sécurisée", "Notes sécurisées"),
        ItemKind::Card => ("Carte de crédit", "Cartes de crédit"),
        ItemKind::Identity => ("Identité", "Identités"),
        ItemKind::Api => ("Identifiants de l'API", "Identifiants de l'API"),
        ItemKind::Ssh => ("Clé SSH", "Clés SSH"),
        ItemKind::Server => ("Serveur", "Serveurs"),
        ItemKind::Database => ("Base de données", "Bases de données"),
        ItemKind::Wifi => ("Routeur Wi-Fi", "Routeurs Wi-Fi"),
        ItemKind::Bank => ("Compte bancaire", "Comptes bancaires"),
        ItemKind::License => ("Licence logicielle", "Licences logicielles"),
    };
    Category { label, plural }
}

#[derive(Clone, Copy)]
pub(crate) enum BadgeSize {
    /// `--avatar-size` of a compact list.
    Compact,
    Medium,
    Large,
}

impl BadgeSize {
    /// The badge of a line of the list, at the density the settings ask for.
    fn of_row(look: crate::look::Look) -> Self {
        if look.compact { Self::Compact } else { Self::Medium }
    }
}

/// `makeItemIcon()`: a login shows the two letters of its name on a pastel, any other kind the
/// picture of its category.
pub(crate) fn item_badge(kind: impl Into<Template>, title: &str, first_url: &str, size: BadgeSize) -> Div {
    let (side, radius, font) = match size {
        BadgeSize::Compact => (28., 8., 12.5),
        BadgeSize::Medium => (34., 8., 12.5),
        BadgeSize::Large => (46., 12., 16.),
    };
    let badge = div().size(px(side)).flex_none().flex().items_center().justify_center();
    let template = kind.into();
    if template != Template::Native(ItemKind::Login) {
        return badge.child(template.art(side));
    }
    let label = if title.trim().is_empty() { "?" } else { title.trim() };
    let seed = if first_url.is_empty() { label } else { first_url };
    let (background, foreground) = MONOGRAM_PALETTES[(hash_string(&seed.to_lowercase()) as usize) % MONOGRAM_PALETTES.len()];
    badge
        .rounded(px(radius))
        .bg(rgb(background))
        .border_1()
        .border_color(neutral_tint(0.06))
        .text_size(px(font))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(foreground))
        .child(tracked(&monogram_letters(label), -0.02 * font))
}

/// The badge of a payment card whose network is known, in the sizes of [`item_badge`]: the
/// network's name on its colour, or its two discs. The same marks as the other apps draw.
pub(crate) fn card_network_badge(network: CardNetwork, size: BadgeSize) -> Div {
    let (side, radius, font) = match size {
        BadgeSize::Compact => (28., 9., 9.),
        BadgeSize::Medium => (34., 9., 9.),
        BadgeSize::Large => (46., 12., 12.),
    };
    let badge = || div().size(px(side)).flex_none().flex().items_center().justify_center().rounded(px(radius));
    let named = |background: u32, text: &'static str, scale: f32| {
        badge()
            .bg(rgb(background))
            .text_color(rgb(0xffffff))
            .text_size(px(font * scale))
            .font_weight(FontWeight::EXTRA_BOLD)
            .child(text)
    };
    match network {
        CardNetwork::Visa => named(0x1434cb, "VISA", 1.15).italic(),
        CardNetwork::Amex => named(0x016fd0, "AMEX", 1.),
        CardNetwork::Discover => named(0xff6000, "DISCOVER", 0.62),
        CardNetwork::Diners => named(0x0079be, "DINERS", 0.62),
        CardNetwork::Jcb => named(0x0b4ea2, "JCB", 1.),
        CardNetwork::UnionPay => named(0xd10429, "UnionPay", 0.62),
        CardNetwork::Mastercard => badge().bg(rgb(0xf0f0f2)).child(card_discs(0xf79e1b, 0xff5f00, side * 0.68)),
        CardNetwork::Maestro => badge().bg(rgb(0xf0f0f2)).child(card_discs(0x00a2e5, 0x7375cf, side * 0.68)),
    }
}

const MONOGRAM_PALETTES: [(u32, u32); 8] = [
    (0xece6d8, 0x5c4b2c),
    (0xe5e2f5, 0x463b8a),
    (0xdff0e6, 0x1f5d3a),
    (0xf4e2d8, 0x7a3b20),
    (0xdceaf7, 0x1d4e89),
    (0xf3dfe8, 0x7e2b53),
    (0xe3ede1, 0x365b32),
    (0xeae5df, 0x4d463f),
];

/// The web build's `hashString()`: FNV-1a over the UTF-16 units, as JavaScript sees the string.
fn hash_string(text: &str) -> u32 {
    let mut hash: u32 = 2_166_136_261;
    for unit in text.encode_utf16() {
        hash ^= u32::from(unit);
        hash = hash.wrapping_mul(16_777_619);
    }
    hash
}

/// The two letters of a monogram: the initials of the first two words, else of the two capitals
/// of a CamelCase name, else the first two letters.
fn monogram_letters(label: &str) -> String {
    let lower = label.to_lowercase();
    let mut clean = label;
    for prefix in ["https://", "http://"] {
        if lower.starts_with(prefix) {
            clean = &label[prefix.len()..];
            if clean.to_lowercase().starts_with("www.") {
                clean = &clean[4..];
            }
            break;
        }
    }
    let upper = |character: char| character.to_uppercase().collect::<String>();
    let words: Vec<&str> = clean
        .split(|character: char| character.is_whitespace() || matches!(character, '.' | '_' | '-'))
        .filter(|word| !word.is_empty())
        .collect();
    if words.len() >= 2 {
        return words[..2]
            .iter()
            .filter_map(|word| word.chars().next())
            .map(upper)
            .collect();
    }
    let capitals: Vec<char> = clean.chars().filter(char::is_ascii_uppercase).collect();
    if capitals.len() >= 2 {
        return capitals[..2].iter().collect();
    }
    let mut characters = clean.chars();
    match (characters.next(), characters.next()) {
        (Some(first), Some(second)) => format!("{}{}", upper(first), second.to_lowercase()),
        (Some(first), None) => upper(first),
        _ => "LV".to_string(),
    }
}

/// Retain the compatibility check for legacy profile initials.
#[cfg(test)]
pub(crate) fn initials(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().collect();
    if words.len() >= 2 {
        return words[..2]
            .iter()
            .filter_map(|word| word.chars().next())
            .flat_map(char::to_uppercase)
            .collect();
    }
    name.trim().chars().take(2).flat_map(char::to_uppercase).collect()
}

pub(crate) fn vault_icon(chosen: &str, id: Uuid, personal: bool) -> Option<Arc<Image>> {
    let slug = vault_core::vault_icon_slug(chosen, id, personal);
    VAULT_ICONS
        .get_file(format!("{slug}.webp"))
        .map(|file| Arc::new(Image::from_bytes(ImageFormat::Webp, file.contents().to_vec())))
}

fn item_row(item: Item, created_at: Option<u64>) -> ItemRow {
    let line = list_line(&item);
    let first_url = item.urls.first().cloned().unwrap_or_default();
    let search = search::Search::new(&item.title, &item.username, &first_url);
    let filter_text =
        format!("{} {} {} {}", item.title, item.username, item.urls.join(" "), item.tags.join(" ")).to_lowercase();
    ItemRow {
        revision: (item.updated.ts, item.updated.counter, item.updated.actor),
        template: Template::of(&item),
        hosts: crate::site_icons::hosts(&item.urls),
        password_revision: password_revision(&item),
        subtitle: match Template::of(&item) {
            Template::Password => chrono::DateTime::from_timestamp_millis(item.updated.ts as i64)
                .map(|t| t.with_timezone(&Local).format("%d/%m/%Y %H:%M:%S").to_string()).unwrap_or_default(),
            Template::Media => item.attachments.first().map(|a| attachments::format_size(a.size)).unwrap_or_default(),
            Template::Document => item.attachments.first().map(|a| a.name.clone()).unwrap_or_default(),
            Template::Passport => item.custom_fields.iter().find(|f| f.name == "Numéro" && f.kind == "text")
                .map(|f| f.value.to_string()).unwrap_or_default(),
            Template::Native(ItemKind::Login) | Template::Email => item.custom_fields.iter()
                .find(|field| field_slot(&field.kind, &field.name, !field.section.trim().is_empty()) == FieldSlot::Email
                    && !field.value.trim().is_empty())
                .map(|field| field.value.trim().to_owned())
                .unwrap_or(line.subtitle),
            Template::Native(ItemKind::SecureNote) => item.notes.lines().next().unwrap_or_default().chars().take(72).collect(),
            _ => line.subtitle,
        },
        card_network: line.card_network,
        filter_text,
        tags: item.tags,
        id: item.id,
        vault_id: item.vault_id,
        kind: item.kind,
        has_passkey: !item.passkeys.is_empty(),
        has_totp: item.totp_uri.as_ref().is_some_and(|uri| !uri.is_empty()),
        expiry: crate::expiry::earliest(&item.custom_fields),
        title: item.title,
        first_url,
        search,
        favorite: item.favorite,
        archived: item.archived,
        deleted: item.deleted,
        deleted_at: item.deleted_at,
        updated_at: item.updated.ts,
        created_at: created_at.unwrap_or(item.updated.ts),
    }
}

/// Lower case without accents, for the search and for the order of titles.
pub(crate) fn fold(text: &str) -> String {
    text.trim()
        .chars()
        .flat_map(char::to_lowercase)
        .map(|character| match character {
            'à' | 'â' | 'ä' | 'á' | 'ã' => 'a',
            'ç' => 'c',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' | 'í' | 'ì' => 'i',
            'ñ' => 'n',
            'ô' | 'ö' | 'ó' | 'ò' | 'õ' => 'o',
            'ù' | 'û' | 'ü' | 'ú' => 'u',
            'ÿ' => 'y',
            other => other,
        })
        .collect()
}

const MONTHS: [&str; 12] = [
    "JANVIER", "FÉVRIER", "MARS", "AVRIL", "MAI", "JUIN", "JUILLET", "AOÛT", "SEPTEMBRE", "OCTOBRE",
    "NOVEMBRE", "DÉCEMBRE",
];

/// `formatMonthBucket()`: the month an entry was last changed in, in this computer's time zone.
fn month_bucket(timestamp_ms: u64) -> String {
    let date = i64::try_from(timestamp_ms)
        .ok()
        .filter(|&ms| ms > 0)
        .and_then(|ms| Local.timestamp_millis_opt(ms).single());
    match date {
        Some(date) => format!("{} {}", MONTHS[date.month0() as usize], date.year()),
        None => "SANS DATE".to_string(),
    }
}

fn days_left_in_trash(deleted_at_ms: Option<u64>) -> u64 {
    let Some(deleted_at) = deleted_at_ms.filter(|&ms| ms > 0) else {
        return TRASH_DAYS;
    };
    let now = u64::try_from(Local::now().timestamp_millis()).unwrap_or(deleted_at);
    let elapsed_days = now.saturating_sub(deleted_at) / 86_400_000;
    TRASH_DAYS.saturating_sub(elapsed_days).max(1)
}

/// `formatTotp()`: "482 • 913".
fn format_totp(code: &str) -> String {
    let clean: String = code.chars().filter(|character| !character.is_whitespace()).collect();
    match clean.len() {
        6 => format!("{} • {}", &clean[..3], &clean[3..]),
        8 => format!("{} • {}", &clean[..4], &clean[4..]),
        _ => clean,
    }
}

struct Strength {
    label: &'static str,
    color: u32,
    ratio: f32,
}

/// `evaluatePasswordStrength()` and the colours of its ring.
fn password_strength(password: &str) -> Option<Strength> {
    if password.is_empty() {
        return None;
    }
    let length = password.chars().count();
    let has = |test: fn(char) -> bool| password.chars().any(test);
    let score = usize::from(length >= 8)
        + usize::from(length >= 12)
        + usize::from(length >= 16)
        + usize::from(has(|c| c.is_ascii_lowercase()) && has(|c| c.is_ascii_uppercase()))
        + usize::from(has(|c| c.is_ascii_digit()))
        + usize::from(has(|c| !c.is_ascii_alphanumeric()));
    Some(match score {
        5.. => Strength { label: "Fort", color: 0x248a3d, ratio: 1. },
        4 => Strength { label: "Bon", color: 0x68b92e, ratio: 0.78 },
        3 => Strength { label: "Moyen", color: AMBER, ratio: 0.52 },
        _ => Strength { label: "Faible", color: 0xff3b30, ratio: 0.25 },
    })
}

#[cfg(test)]
mod tests {
    use super::{
        MONOGRAM_PALETTES, days_left_in_trash, fold, format_totp, hash_string, initials,
        monogram_letters, month_bucket, password_strength,
    };

    #[gpui_kit::test]
    fn dragging_in_search_selects_text(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::*;
        cx.update(gpui_kit::component::init);
        let dir = tempfile::tempdir().unwrap();
        let store = crate::demo::open_demo_vault(&dir.path().join("vault.db"), "correct horse").unwrap();
        let snapshot = super::Snapshot::read(store).unwrap();
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let capture = slot.clone();
        let (_root, cx) = cx.add_window_view(move |window, cx| {
            let screen = cx.new(|cx| super::MainScreen::new(snapshot, window, cx));
            *capture.borrow_mut() = Some(screen.clone());
            gpui_kit::component::Root::new(screen, window, cx)
        });
        let screen = slot.borrow().clone().unwrap();
        let query = "abcdefghijklmno";
        screen.update_in(cx, |screen, window, cx| {
            screen.search.update(cx, |search, cx| search.set_value(query, window, cx));
        });
        cx.run_until_parked();
        let field = cx.debug_bounds("main-search").unwrap();
        let start = point(field.origin.x + px(42.), field.center().y);
        let end = start + point(px(48.), px(0.));
        cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
        cx.simulate_keystrokes("backspace");
        cx.run_until_parked();
        let text = screen.read_with(cx, |s, cx| s.search.read(cx).value().to_string());
        assert!(text.starts_with('a') && text.ends_with('o') && text.len() < query.len() - 1);
    }

    #[gpui_kit::test]
    fn the_lists_follow_the_sidebar_the_search_and_the_selection(cx: &mut gpui_kit::TestAppContext) {
        use super::{LockVault, MainEvent, MainScreen, Nav, Snapshot};
        use gpui_kit::AppContext as _;
        use std::cell::{Cell, RefCell};
        use std::rc::Rc;

        cx.update(gpui_kit::component::init);
        let dir = std::env::temp_dir().join(format!("localvault-gpui-main-{}", std::process::id()));
        let store = crate::demo::open_demo_vault(&dir.join("vault.db"), "correct horse").unwrap();
        let snapshot = Snapshot::read(store).unwrap();
        let slot = Rc::new(RefCell::new(None));
        let slot_for_window = slot.clone();
        let (_root, cx) = cx.add_window_view(move |window, cx| {
            let screen = cx.new(|cx| MainScreen::new(snapshot, window, cx));
            *slot_for_window.borrow_mut() = Some(screen.clone());
            gpui_kit::component::Root::new(screen, window, cx)
        });
        let screen = slot.borrow().clone().unwrap();
        cx.run_until_parked();

        let titles = |cx: &mut gpui_kit::VisualTestContext| {
            screen.read_with(cx, |screen, cx| {
                let mut titles: Vec<String> =
                    screen.visible_items(cx).iter().map(|row| row.title.clone()).collect();
                titles.sort();
                titles
            })
        };
        // A shortcut changes the filter only. Both ways to pin a section share the same list.
        let click = |cx: &mut gpui_kit::VisualTestContext, name: &'static str| {
            let at = cx.debug_bounds(name).expect(name).center();
            cx.simulate_click(at, gpui_kit::Modifiers::none());
            cx.run_until_parked();
        };
        let right_click = |cx: &mut gpui_kit::VisualTestContext, name: &'static str| {
            let at = cx.debug_bounds(name).expect(name).center();
            cx.simulate_mouse_down(at, gpui_kit::MouseButton::Right, gpui_kit::Modifiers::none());
            cx.simulate_mouse_up(at, gpui_kit::MouseButton::Right, gpui_kit::Modifiers::none());
            cx.run_until_parked();
        };
        screen.update(cx, |screen, cx| {
            screen.sidebar_categories = vec!["card".into()];
            cx.notify();
        });
        cx.run_until_parked();
        click(cx, "shortcut-card");
        assert!(titles(cx).len() < 8);
        right_click(cx, "shortcut-card");
        click(cx, "unpin");
        assert!(cx.debug_bounds("shortcut-card").is_none());
        assert_eq!(titles(cx).len(), 8);
        right_click(cx, "nav-all");
        click(cx, "add-section");
        click(cx, "pin-card");
        click(cx, "shortcut-card");
        let filtered = titles(cx);
        click(cx, "add-shortcut");
        assert!(cx.debug_bounds("pin-card").is_none());
        assert_eq!(titles(cx), filtered);
        click(cx, "pin-password");
        assert!(cx.debug_bounds("shortcut-password").is_some());
        assert_eq!(titles(cx), filtered);
        click(cx, "nav-all");
        assert_eq!(titles(cx).len(), 8);
        screen.update_in(cx, |screen, window, cx| {
            use super::{ItemKind, Template};
            screen.select_scope(Nav::All, Some(Template::Native(ItemKind::Card)), window, cx);
            let cards = screen.visible_items(cx);
            assert!(!cards.is_empty());
            assert!(cards.iter().all(|row| row.template == Template::Native(ItemKind::Card)));
            screen.select_nav(Nav::All, window, cx);
        });
        assert_eq!(titles(cx).len(), 8);
        screen.update_in(cx, |screen, window, cx| screen.select_nav(Nav::Favorites, window, cx));
        assert_eq!(titles(cx), ["Boulangerie en ligne", "Vidéo à la demande"]);
        let restaurant = screen.read_with(cx, |screen, _| {
            screen.vaults.iter().find(|vault| vault.name.as_ref() == "Restaurant").unwrap().id
        });
        screen.update_in(cx, |screen, window, cx| screen.select_nav(Nav::Vault(restaurant), window, cx));
        assert_eq!(titles(cx), ["Fournisseur légumes", "Wi-Fi de la salle"]);
        // The search looks through every vault and ignores accents and case.
        let search = |cx: &mut gpui_kit::VisualTestContext, text: &'static str| {
            screen.update_in(cx, |screen, window, cx| {
                screen.search.update(cx, |state, cx| state.set_value(text, window, cx));
            });
        };
        screen.update_in(cx, |s, w, cx| {
            assert!(!s.offers_general());
            s.organization_account = true;
            s.select_nav(Nav::General, w, cx);
            assert!(s.offers_general() && s.in_general(restaurant));
            assert!(s.vaults.iter().filter(|v| v.personal).all(|v| !s.in_general(v.id)));
            s.all_accounts = true;
            assert!(!s.offers_general() && !s.in_general(restaurant));
            s.all_accounts = false;
        });
        assert!(titles(cx).contains(&"Fournisseur légumes".to_string()));
        search(cx, "Messagerie");
        assert!(titles(cx).is_empty());
        screen.update_in(cx, |s, w, cx| {
            s.organization_account = false;
            s.select_nav(Nav::Vault(restaurant), w, cx);
        });
        search(cx, "VIDEO");
        assert_eq!(titles(cx), ["Vidéo à la demande"]);
        // A recent unrelated tag, secondary URL or redirect cannot outrank the service.
        screen.update(cx, |s, _| {
            let id = s.items[0].id;
            for (index, (title, url)) in [
                ("www.instagram.com", "https://instagram.com"),
                ("Compte Instagram", "https://exemple.fr"),
                ("Global", "https://exemple.fr/installation"),
                ("http://exemple.fr", "https://exemple.fr/?redirect=instagram.com"),
            ].into_iter().enumerate() {
                let mut item = s.vault.store().get_item_any(id).unwrap();
                item.id = uuid::Uuid::new_v4();
                item.title = title.into();
                item.username = "camille".into();
                item.updated.ts = index as u64;
                item.urls = vec![url.into(), "https://instagram.com".into()];
                item.tags = vec!["Instagram".into()];
                s.items.push(super::item_row(item, None));
            }
        });
        search(cx, "INSTA");
        screen.read_with(cx, |s, cx| {
            let results = s.visible_items(cx);
            let visible: Vec<_> = results.iter().map(|r| r.title.as_str()).collect();
            assert_eq!(visible, ["www.instagram.com", "Compte Instagram"]);
        });
        screen.update(cx, |s, _| s.items.truncate(8));
        // A click in the sidebar ends the search; from the bin, a search stays in the bin.
        screen.update_in(cx, |screen, window, cx| screen.select_nav(Nav::Trash, window, cx));
        assert!(titles(cx).is_empty());
        search(cx, "VIDEO");
        assert!(titles(cx).is_empty());
        screen.update_in(cx, |screen, window, cx| screen.select_nav(Nav::All, window, cx));
        assert_eq!(titles(cx).len(), 8);

        let bakery = screen.read_with(cx, |screen, _| {
            screen.items.iter().find(|row| row.title == "Boulangerie en ligne").unwrap().id
        });
        screen.update(cx, |screen, cx| screen.select_item(bakery, cx));
        screen.read_with(cx, |screen, _| {
            let detail = screen.detail.as_ref().expect("the selected entry is read");
            assert_eq!(detail.username, "camille@exemple.fr");
            assert!(detail.totp_uri.is_some());
            assert!(!detail.password.is_empty());
        });
        screen.update(cx, |screen, cx| {
            screen.enlarge_totp(bakery, cx);
            assert!(screen.large_type.is_some());
            assert!(screen.close_large_type(cx));
            assert!(screen.current_totp(bakery, cx).unwrap().chars().all(|digit| digit.is_ascii_digit()));
        });
        // Opening a vault closes the entry that was shown; "all" and the favourites keep it.
        screen.update_in(cx, |screen, window, cx| screen.select_nav(Nav::Favorites, window, cx));
        assert!(screen.read_with(cx, |screen, _| screen.detail.is_some()));
        screen.update_in(cx, |screen, window, cx| screen.select_nav(Nav::Vault(restaurant), window, cx));
        assert!(screen.read_with(cx, |screen, _| screen.detail.is_none() && screen.selected.is_none()));

        screen.update(cx, |screen, cx| {
            screen.enlarge_totp(bakery, cx);
            assert!(screen.large_type.is_none());
            assert!(screen.current_totp(bakery, cx).is_none());
        });

        let locked = Rc::new(Cell::new(false));
        let locked_by_event = locked.clone();
        let _subscription = cx.update(|_, cx| {
            cx.subscribe(&screen, move |_, event: &MainEvent, _| match event {
                MainEvent::Lock => locked_by_event.set(true),
                MainEvent::ShowAccount(_) | MainEvent::Signup | MainEvent::AccountsChanged => {}
            })
        });
        cx.dispatch_action(LockVault);
        cx.run_until_parked();
        assert!(locked.get(), "the lock shortcut reaches the screen");
        // Opening settings must not bury an unfinished collection.
        screen.update_in(cx, |screen, window, cx| screen.open_collections(window, cx));
        cx.run_until_parked();
        cx.dispatch_action(super::OpenSettings);
        cx.run_until_parked();
        assert!(screen.read_with(cx, |screen, _| screen.collections.is_open() && screen.settings.is_none()));
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(screen.read_with(cx, |screen, _| !screen.collections.is_open()));
        // The settings shortcut opens them over the screen; their back button closes them.
        cx.dispatch_action(super::OpenSettings);
        cx.run_until_parked();
        let page = screen.read_with(cx, |screen, _| screen.settings.as_ref().map(|(page, _)| page.clone())).expect("the settings open");
        page.update(cx, |_, cx| cx.emit(crate::settings_page::SettingsEvent::Close));
        cx.run_until_parked();
        assert!(screen.read_with(cx, |screen, _| screen.settings.is_none()));
        // The keyboard is theirs while they are open: Escape closes them.
        cx.dispatch_action(super::OpenSettings);
        cx.run_until_parked();
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(screen.read_with(cx, |screen, _| screen.settings.is_none()), "Escape closes the settings");
        // Windows keeps the database file locked until the window releases its store.
        drop((screen, slot, _root));
        cx.update(|window, _| window.remove_window());
        cx.run_until_parked();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[gpui_kit::test]
    fn the_devices_and_the_accounts_open_over_the_screen_and_hand_back_what_they_ask(cx: &mut gpui_kit::TestAppContext) {
        use super::{MainEvent, MainScreen, Snapshot};
        use crate::accounts_page::{AccountsEvent, Start};
        use crate::devices_page::DevicesEvent;
        use gpui_kit::AppContext as _;
        use std::cell::RefCell;
        use std::rc::Rc;

        cx.update(gpui_kit::component::init);
        let dir = std::env::temp_dir().join(format!("localvault-gpui-pages-{}", std::process::id()));
        let store = crate::demo::open_demo_vault(&dir.join("vault.db"), "correct horse").unwrap();
        let snapshot = Snapshot::read(store).unwrap();
        let slot = Rc::new(RefCell::new(None));
        let slot_for_window = slot.clone();
        let (_root, cx) = cx.add_window_view(move |window, cx| {
            let screen = cx.new(|cx| MainScreen::new(snapshot, window, cx));
            *slot_for_window.borrow_mut() = Some(screen.clone());
            gpui_kit::component::Root::new(screen, window, cx)
        });
        let screen: gpui_kit::Entity<MainScreen> = slot.borrow().clone().unwrap();
        cx.run_until_parked();
        // The demo vault belongs to no account: nothing of this computer's accounts is listed.
        assert!(screen.read_with(cx, |screen, _| screen.account_id.is_none() && screen.account_rows.is_empty()));

        // The devices take the keyboard: Escape closes them.
        screen.update_in(cx, |screen, window, cx| screen.open_devices(window, cx));
        cx.run_until_parked();
        assert!(screen.read_with(cx, |screen, _| screen.devices.is_some() && screen.popover.is_none()));
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(screen.read_with(cx, |screen, _| screen.devices.is_none()), "Escape closes the devices");
        // What they did is said by the screen; the two-factor code they want is set in the settings.
        screen.update_in(cx, |screen, window, cx| screen.open_devices(window, cx));
        let devices = screen.read_with(cx, |screen, _| screen.devices.as_ref().map(|(page, _)| page.clone())).unwrap();
        devices.update(cx, |_, cx| cx.emit(DevicesEvent::Toast("Appareil révoqué.".into())));
        cx.run_until_parked();
        assert_eq!(screen.read_with(cx, |screen, _| screen.toast.clone()).as_deref(), Some("Appareil révoqué."));
        devices.update(cx, |_, cx| cx.emit(DevicesEvent::OpenSecuritySettings));
        cx.run_until_parked();
        assert!(screen.read_with(cx, |screen, _| screen.devices.is_none() && screen.settings.is_some()));
        screen.update(cx, |screen, _| screen.settings = None);

        // The accounts: the pairing code they ask for opens the devices, another account to show
        // is handed to the window.
        let shown = Rc::new(RefCell::new(None));
        let shown_by_event = shown.clone();
        let _subscription = cx.update(|_, cx| {
            cx.subscribe(&screen, move |_, event: &MainEvent, _| match event {
                MainEvent::ShowAccount(account_id) => *shown_by_event.borrow_mut() = Some(account_id.clone()),
                MainEvent::Signup => *shown_by_event.borrow_mut() = Some("signup".into()),
                MainEvent::Lock | MainEvent::AccountsChanged => {}
            })
        });
        screen.update_in(cx, |screen, window, cx| screen.open_accounts(Start::List, window, cx));
        cx.run_until_parked();
        let accounts = screen.read_with(cx, |screen, _| screen.accounts.as_ref().map(|(page, _)| page.clone())).unwrap();
        accounts.update(cx, |_, cx| cx.emit(AccountsEvent::Signup));
        cx.run_until_parked();
        assert_eq!(shown.borrow().as_deref(), Some("signup"));
        accounts.update(cx, |_, cx| cx.emit(AccountsEvent::ShowAccount("acc-1".into())));
        cx.run_until_parked();
        assert_eq!(shown.borrow().as_deref(), Some("acc-1"));
        accounts.update(cx, |_, cx| cx.emit(AccountsEvent::OpenDevices));
        cx.run_until_parked();
        assert!(screen.read_with(cx, |screen, _| screen.accounts.is_none() && screen.devices.is_some()));
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        screen.update_in(cx, |screen, window, cx| screen.open_accounts(Start::Add, window, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(screen.read_with(cx, |screen, _| screen.accounts.is_none() && screen.devices.is_none()), "Escape closes the accounts");
        // Windows keeps the database file locked until the window releases its store.
        drop((screen, slot, _root));
        cx.update(|window, _| window.remove_window());
        cx.run_until_parked();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[gpui_kit::test]
    fn entries_are_starred_archived_binned_added_and_changed(cx: &mut gpui_kit::TestAppContext) {
        use super::{MainScreen, Modal, Nav, Snapshot};
        use crate::editor::{ItemEditor, PickerEvent};
        use gpui_kit::{AppContext as _, Entity};
        use std::cell::RefCell;
        use std::rc::Rc;
        use vault_core::ItemKind;

        cx.update(gpui_kit::component::init);
        let dir = std::env::temp_dir().join(format!("localvault-gpui-edit-{}", std::process::id()));
        let store = crate::demo::open_demo_vault(&dir.join("vault.db"), "correct horse").unwrap();
        let snapshot = Snapshot::read(store).unwrap();
        let slot = Rc::new(RefCell::new(None));
        let slot_for_window = slot.clone();
        let (_root, cx) = cx.add_window_view(move |window, cx| {
            let screen = cx.new(|cx| MainScreen::new(snapshot, window, cx));
            *slot_for_window.borrow_mut() = Some(screen.clone());
            gpui_kit::component::Root::new(screen, window, cx)
        });
        let screen: Entity<MainScreen> = slot.borrow().clone().unwrap();
        cx.run_until_parked();

        let id_of = |cx: &mut gpui_kit::VisualTestContext, title: &str| {
            screen.read_with(cx, |screen, _| screen.items.iter().find(|row| row.title == title).unwrap().id)
        };
        let shown = |cx: &mut gpui_kit::VisualTestContext, nav: Nav| {
            screen.update_in(cx, |screen, window, cx| {
                screen.select_nav(nav, window, cx);
                screen.visible_items(cx).len()
            })
        };
        let toast = |cx: &mut gpui_kit::VisualTestContext| {
            screen.read_with(cx, |screen, _| screen.toast.clone().unwrap_or_default().to_string())
        };
        let editor = |cx: &mut gpui_kit::VisualTestContext| -> Entity<ItemEditor> {
            screen.read_with(cx, |screen, _| match &screen.modal {
                Some(Modal::Editor(editor)) => editor.clone(),
                _ => panic!("the editor is not open"),
            })
        };

        use super::shortcuts::Quick;
        assert_eq!(shown(cx, Nav::Quick(Quick::Codes)), 2);
        screen.read_with(cx, |s, cx| {
            assert_eq!(s.selected, Some(s.visible_items(cx)[0].id));
            assert!(s.detail.as_ref().unwrap().totp_uri.is_some());
        });
        screen.update_in(cx, |s, w, cx| {
            s.search.update(cx, |state, cx| state.replace_all("Messagerie", w, cx));
        });
        cx.run_until_parked();
        screen.read_with(cx, |s, cx| {
            assert!(s.visible_items(cx).is_empty());
            assert!(s.detail.is_none());
        });
        assert_eq!(shown(cx, Nav::Quick(Quick::Codes)), 2);
        screen.update_in(cx, |s, w, cx| {
            s.toggle_filter(w, cx);
            s.filter.update(cx, |state, cx| state.replace_all("Messagerie", w, cx));
        });
        cx.run_until_parked();
        screen.update_in(cx, |s, w, cx| {
            assert!(s.visible_items(cx).is_empty() && s.detail.is_none());
            s.close_filter(w, cx);
        });
        assert_eq!(shown(cx, Nav::All), 8);
        screen.update_in(cx, |s, w, cx| {
            for v in &mut s.vaults { v.agents = vault_core::AgentAccess::None; }
            s.select_nav(Nav::Quick(Quick::Agents), w, cx);
            assert!(s.visible_items(cx).is_empty());
            let vault = s.items[0].vault_id;
            s.vaults.iter_mut().find(|v| v.id == vault).unwrap().agents = vault_core::AgentAccess::Read;
            assert!(!s.visible_items(cx).is_empty());
            assert!(s.visible_items(cx).iter().all(|i| i.vault_id == vault));
            s.reload(cx);
            s.select_nav(Nav::All, w, cx);
        });
        // The star.
        let mail = id_of(cx, "Messagerie");
        screen.update(cx, |screen, cx| {
            screen.select_item(mail, cx);
            screen.toggle_favorite(mail, true, cx);
        });
        assert!(screen.read_with(cx, |screen, _| screen.detail.as_ref().unwrap().favorite));
        assert_eq!(shown(cx, Nav::Favorites), 3);

        // The archive, there and back.
        let bank = id_of(cx, "Banque Démo");
        screen.update(cx, |screen, cx| {
            screen.select_item(bank, cx);
            screen.set_archived(bank, true, cx);
        });
        assert_eq!(toast(cx), crate::language::tr("Item archived"));
        assert!(screen.read_with(cx, |screen, _| screen.detail.is_none()));
        assert_eq!(shown(cx, Nav::Quick(Quick::Codes)), 1);
        assert_eq!((shown(cx, Nav::All), shown(cx, Nav::Archived)), (7, 1));
        screen.update(cx, |screen, cx| screen.set_archived(bank, false, cx));
        assert_eq!((shown(cx, Nav::Archived), shown(cx, Nav::All)), (0, 8));

        // The bin: back from it, then destroyed for good.
        screen.update(cx, |screen, cx| screen.move_to_trash(bank, cx));
        assert_eq!(toast(cx), crate::language::tr("Moved to trash"));
        assert_eq!((shown(cx, Nav::All), shown(cx, Nav::Trash)), (7, 1));
        screen.update(cx, |screen, cx| screen.restore(bank, cx));
        assert_eq!(shown(cx, Nav::All), 8);
        screen.update(cx, |screen, cx| {
            screen.move_to_trash(bank, cx);
            screen.purge(bank, cx);
        });
        assert_eq!(toast(cx), "Élément détruit définitivement.");
        assert_eq!((shown(cx, Nav::Trash), shown(cx, Nav::All)), (0, 7));

        // A new login without a site is asked for twice, then saved and opened.
        screen.update_in(cx, |screen, window, cx| screen.open_editor(ItemKind::Login, None, window, cx));
        let form = editor(cx);
        form.update_in(cx, |form, window, cx| {
            form.type_in("title", "Site d'essai", window, cx);
            form.type_in("username", "  camille  ", window, cx);
            form.submit(cx);
        });
        cx.run_until_parked();
        assert!(form.read_with(cx, |form, _| form.shown_error()).unwrap().starts_with("Aucun site web"));
        assert_eq!(shown(cx, Nav::All), 7);
        form.update(cx, |form, cx| form.submit(cx));
        cx.run_until_parked();
        assert_eq!(toast(cx), crate::language::tr("Item saved."));
        screen.read_with(cx, |screen, _| {
            assert!(screen.modal.is_none());
            let saved = screen.detail.as_ref().expect("the new entry is open");
            assert_eq!((saved.title.as_str(), saved.username.as_str()), ("Site d'essai", "camille"));
            assert!(saved.urls.is_empty() && saved.totp_uri.is_none());
        });
        assert_eq!(shown(cx, Nav::All), 8);

        // Changing it keeps the same entry, in the same vault.
        let created = id_of(cx, "Site d'essai");
        screen.update_in(cx, |screen, window, cx| {
            let existing = screen.detail.clone();
            screen.open_editor(ItemKind::Login, existing, window, cx);
        });
        let form = editor(cx);
        form.update_in(cx, |form, window, cx| {
            form.type_in("title", "Site d'essai 2", window, cx);
            form.type_in("url", " https://essai.exemple.fr ", window, cx);
            form.submit(cx);
        });
        cx.run_until_parked();
        assert_eq!(toast(cx), crate::language::tr("Item updated."));
        screen.read_with(cx, |screen, _| {
            let saved = screen.detail.as_ref().unwrap();
            assert_eq!(saved.id, created);
            assert_eq!(saved.title, "Site d'essai 2");
            assert_eq!(saved.urls, ["https://essai.exemple.fr"]);
        });
        assert_eq!(shown(cx, Nav::All), 8);

        // An entry written elsewhere, with what one line cannot show: opened and saved without
        // a keystroke, it keeps every character. Escape closes the form.
        let key = "-----BEGIN-----\nAAAA\nBBBB\n-----END-----";
        let stored = screen.update(cx, |screen, _| {
            let vault = screen.vaults.iter().find(|vault| vault.personal).unwrap().id;
            let field = |name: &str, value: &str, kind: &str, section: &str| vault_core::CustomField {
                name: name.into(),
                value: zeroize::Zeroizing::new(value.into()),
                kind: kind.into(),
                section: section.into(),
            };
            let draft = vault_core::ItemDraft {
                id: None,
                kind: ItemKind::Ssh,
                title: "Serveur d'essai".into(),
                urls: vec!["https://ssh.exemple.fr".into()],
                username: "root".into(),
                password: zeroize::Zeroizing::new(" a b ".into()),
                totp_uri: None,
                notes: zeroize::Zeroizing::new("ligne 1\nligne 2".into()),
                custom_fields: vec![
                    field("Clé privée", key, "password", ""),
                    field("Codes", "abc", "recovery_codes", "Secours"),
                    field("Autres codes", r#"[{"code":"abcd-efgh","used":true}]"#, "recovery_codes", "Secours"),
                    field("Ancien", "valeur", "inconnu", "Secours"),
                ],
                tags: vec!["essai".into()],
                favorite: false,
                attachments: Vec::new(),
                passkeys: Vec::new(),
            };
            screen.vault.store().put_item(vault, draft).unwrap()
        });
        screen.update_in(cx, |screen, window, cx| {
            screen.reload(cx);
            screen.select_item(stored.id, cx);
            let existing = screen.detail.clone();
            screen.open_editor(ItemKind::Ssh, existing, window, cx);
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("escape");
        assert!(screen.read_with(cx, |screen, _| screen.modal.is_none()), "Escape closes the form");
        screen.update_in(cx, |screen, window, cx| {
            let existing = screen.detail.clone();
            screen.open_editor(ItemKind::Ssh, existing, window, cx);
        });
        let form = editor(cx);
        form.update(cx, |form, cx| form.submit(cx));
        cx.run_until_parked();
        screen.read_with(cx, |screen, _| {
            let saved = screen.detail.as_ref().unwrap();
            assert_eq!(saved.id, stored.id);
            assert_eq!(saved.custom_fields, stored.custom_fields);
            assert_eq!((saved.password.as_str(), saved.notes.as_str()), (" a b ", "ligne 1\nligne 2"));
            assert_eq!((saved.urls.clone(), saved.tags.clone()), (stored.urls.clone(), stored.tags.clone()));
        });

        cx.run_until_parked();
        let toggle = cx.debug_bounds("recovery-toggle-2").expect("recovery codes").center();
        cx.simulate_click(toggle, gpui_kit::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(screen.read_with(cx, |s, _| s.revealed.len()), 1);
        screen.update_in(cx, |s,w,cx| {
            s.vault.store().set_favorite(stored.id, true).unwrap();
            s.reload(cx);
            assert!(s.revealed.is_empty(), "a different revision must never inherit revealed fields");
            s.select_item(mail, cx);
            assert!(s.revealed.is_empty());
            s.open_editor(ItemKind::Api, None, w, cx);
        });
        let api = editor(cx);
        api.update_in(cx, |form,w,cx| {
            form.type_in("title", "Temporary access", w, cx);
            form.type_in(crate::language::tr("Expiration date"), "2026-02-31", w, cx);
            form.submit(cx);
            assert!(form.shown_error().is_some());
        });
        let destination = api.read_with(cx, |form, cx| form.request(cx).vault_id);
        screen.update(cx, |s, _| {
            s.vault.store().set_vault_access(destination, vault_core::VaultAccess {
                agents: vault_core::AgentAccess::None, ..Default::default()
            }).unwrap();
        });
        let tomorrow = screen.read_with(cx, |s,_| s.today.succ_opt().unwrap());
        api.update_in(cx, |form,w,cx| {
            form.type_in(crate::language::tr("Expiration date"), &tomorrow.to_string(), w, cx);
            form.submit(cx);
        });
        cx.run_until_parked();
        api.read_with(cx, |form, _| {
            assert_eq!(form.displayed_agent_rule(), Some(vault_core::AgentAccess::None));
            assert!(form.shown_error().is_some());
        });
        screen.read_with(cx, |s,_| assert!(!s.vault.store().list_all_items().unwrap()
            .iter().any(|i| i.title == "Temporary access")));
        api.update(cx, |form,cx| form.submit(cx));
        cx.run_until_parked();
        assert_eq!(shown(cx, Nav::Quick(Quick::Upcoming)), 1);
        screen.read_with(cx, |s, cx| {
            assert_eq!(s.visible_items(cx)[0].expiry, Some(tomorrow));
            assert_eq!(s.detail.as_ref().unwrap().title, "Temporary access");
        });
        screen.update_in(cx, |s,w,cx| {
            s.today = tomorrow.succ_opt().unwrap();
            s.reload(cx);
            assert!(s.detail.is_none());
            assert!(s.visible_items(cx).is_empty());
            s.select_nav(Nav::Quick(Quick::Expired), w, cx);
            assert!(s.visible_items(cx).iter().any(|i| i.title == "Temporary access"));
            s.today = chrono::Local::now().date_naive();
            s.select_nav(Nav::All,w,cx);
        });

        // Escape also closes a new form, where the caret is in the title, and the choice of a kind.
        screen.update_in(cx, |screen, window, cx| screen.open_editor(ItemKind::Login, None, window, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("escape");
        assert!(screen.read_with(cx, |screen, _| screen.modal.is_none()), "Escape closes a new form");
        screen.update_in(cx, |screen, window, cx| screen.open_picker(window, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("escape");
        assert!(screen.read_with(cx, |screen, _| screen.modal.is_none()), "Escape closes the choice of a kind");

        // "Nouvel élément": the kind is chosen first; a card keeps its fields in their sections.
        screen.update_in(cx, |screen, window, cx| screen.open_picker(window, cx));
        let picker = screen.read_with(cx, |screen, cx| {
            let rail = screen.creation.as_ref().expect("the category rail is open").picker.clone();
            assert_eq!(rail.read(cx).selected, Template::Native(ItemKind::Login));
            rail
        });
        let login = editor(cx);
        login.update_in(cx, |form, window,cx| form.type_in("title","Unsaved example",window,cx));
        picker.update(cx, |_, cx| cx.emit(PickerEvent::Choose(ItemKind::Api.into())));
        cx.run_until_parked();
        assert_ne!(editor(cx).entity_id(), login.entity_id());
        for kind in [Template::Outdoor, Template::Passport, Template::Native(ItemKind::License)] {
            picker.update(cx, |_, cx| cx.emit(PickerEvent::Choose(kind)));
            cx.run_until_parked();
            editor(cx).read_with(cx, |form, cx| assert_eq!(form.expiry_count(cx), 1));
        }
        picker.update(cx, |_, cx| cx.emit(PickerEvent::Choose(ItemKind::Login.into())));
        cx.run_until_parked();
        assert_eq!(editor(cx).entity_id(), login.entity_id());
        login.read_with(cx, |form,cx| assert_eq!(form.request(cx).draft.title, "Unsaved example"));
        picker.update(cx, |_, cx| cx.emit(PickerEvent::Choose(Template::Media)));
        cx.run_until_parked();
        screen.update_in(cx, |s,w,cx| assert!(s.cancel_media(w, cx)));
        cx.run_until_parked();
        assert_eq!(editor(cx).entity_id(), login.entity_id());
        picker.update(cx, |_, cx| cx.emit(PickerEvent::Choose(ItemKind::Card.into())));
        cx.run_until_parked();
        let form = editor(cx);
        form.update_in(cx, |form, window, cx| {
            form.type_in("Banque émettrice", "Banque Démo", window, cx);
            form.submit(cx);
        });
        cx.run_until_parked();
        screen.read_with(cx, |screen, _| {
            let saved = screen.detail.as_ref().unwrap();
            assert_eq!((saved.kind, saved.title.as_str()), (ItemKind::Card, "Carte de crédit"));
            assert_eq!(saved.custom_fields.len(), 1, "empty fields are not stored");
            let field = &saved.custom_fields[0];
            assert_eq!((field.name.as_str(), field.value.as_str(), field.section.as_str()), ("Banque émettrice", "Banque Démo", "Coordonnées"));
        });
        use crate::templates::Template;
        screen.update_in(cx, |s, w, cx| s.open_editor(Template::Passport, None, w, cx));
        editor(cx).update_in(cx, |form, w, cx| {
            form.type_in("Numéro", "ESSAI", w, cx);
            form.submit(cx);
        });
        cx.run_until_parked();
        let saved = screen.read_with(cx, |s, _| s.detail.clone().unwrap());
        assert_eq!(Template::of(&saved), Template::Passport);
        screen.update_in(cx, |s, w, cx| s.open_editor(ItemKind::Identity, Some(saved), w, cx));
        editor(cx).update_in(cx, |form, w, cx| {
            form.type_in("Nationalité", "Exemple", w, cx);
            form.submit(cx);
        });
        cx.run_until_parked();
        screen.read_with(cx, |s, _| {
            let item = s.detail.as_ref().unwrap();
            assert_eq!(Template::of(item), Template::Passport);
            for expected in ["ESSAI", "Exemple"] {
                assert_eq!(item.custom_fields.iter().filter(|f| f.value.as_str() == expected).count(), 1);
            }
        });
        // A drop is staged until confirmed. A failed file must not create an empty entry.
        let photo = dir.join("test.heic");
        let movie = dir.join("test.mov");
        let bad = dir.join("invalid.png");
        std::fs::write(&photo, b"\0\0\0\x14ftypheicdemo").unwrap();
        std::fs::write(&movie, b"\0\0\0\x14ftypqt  demo").unwrap();
        std::fs::write(&bad, b"text").unwrap();
        let before = screen.read_with(cx, |s, _| s.items.len());
        screen.update_in(cx, |s, w, cx| {
            s.open_media(vec![photo.clone()], w, cx);
            assert!(s.cancel_media(w, cx));
            assert_eq!(s.items.len(), before);
            s.open_media(vec![photo.clone(), bad, movie.clone()], w, cx);
            assert_eq!(s.items.len(), before);
            s.secure_media(w, cx);
        });
        cx.run_until_parked();
        screen.update_in(cx, |s, w, cx| {
            assert_eq!(s.items.len(), before + 2);
            assert_eq!(s.category, Some(Template::Media));
            assert_eq!(s.visible_items(cx).len(), 2);
            let item = s.detail.as_ref().unwrap();
            assert!(s.vaults.iter().any(|v| v.personal && v.id == item.vault_id));
            assert_eq!(item.attachments[0].decode_bytes().unwrap().as_slice(), std::fs::read(movie).unwrap());
            assert!(photo.exists());
            let vault = item.vault_id;
            assert!(s.cancel_media(w, cx));
            s.open_media(vec![photo], w, cx);
            s.vault.store().set_vault_access(vault, vault_core::VaultAccess {
                desktop: false, ..Default::default()
            }).unwrap();
            s.secure_media(w, cx);
        });
        cx.run_until_parked();
        screen.update_in(cx, |s, w, cx| {
            assert_eq!(s.vault.store().list_all_items().unwrap().iter()
                .filter(|item| Template::of(item) == Template::Media).count(), 2);
            assert!(s.cancel_media(w, cx));
        });
        // Windows keeps the database file locked until the window releases its store.
        drop((screen, slot, _root));
        cx.update(|window, _| window.remove_window());
        cx.run_until_parked();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[gpui_kit::test]
    fn the_list_follows_its_category_its_order_its_filter_and_the_tags(cx: &mut gpui_kit::TestAppContext) {
        use super::{MainScreen, Nav, Popover, Snapshot, SortMode};
        use gpui_kit::{AppContext as _, Entity};
        use std::cell::RefCell;
        use std::rc::Rc;
        use vault_core::ItemKind;

        cx.update(gpui_kit::component::init);
        let dir = std::env::temp_dir().join(format!("localvault-gpui-menus-{}", std::process::id()));
        let store = crate::demo::open_demo_vault(&dir.join("vault.db"), "correct horse").unwrap();
        let snapshot = Snapshot::read(store).unwrap();
        let slot = Rc::new(RefCell::new(None));
        let slot_for_window = slot.clone();
        let (_root, cx) = cx.add_window_view(move |window, cx| {
            let screen = cx.new(|cx| MainScreen::new(snapshot, window, cx));
            *slot_for_window.borrow_mut() = Some(screen.clone());
            gpui_kit::component::Root::new(screen, window, cx)
        });
        let screen: Entity<MainScreen> = slot.borrow().clone().unwrap();
        cx.run_until_parked();
        let titles = |cx: &mut gpui_kit::VisualTestContext| -> Vec<String> {
            screen.read_with(cx, |screen, cx| screen.visible_items(cx).iter().map(|row| row.title.clone()).collect())
        };

        // A category keeps its kind only; the menu counts the whole view, not what is left.
        screen.update_in(cx, |s, w, cx| {
            let id = s.visible_items(cx)[0].id;
            s.select_item(id, cx);
            s.check_welcome_routes(w, cx);
            assert_eq!(s.selected, Some(id));
            let passport = Some(crate::templates::Template::Passport);
            s.choose_category(passport, cx);
            assert!(s.visible_items(cx).is_empty());
            s.navigate(false, w, cx);
            assert_eq!(s.selected, Some(id));
            s.navigate(true, w, cx);
            assert_eq!(s.category, passport);
            s.navigate(false, w, cx);
            s.close_entry(cx);
        });
        let everything = titles(cx);
        assert_eq!(everything.len(), 8);
        screen.update(cx, |screen, cx| {
            screen.toggle_popover(Popover::Categories, cx);
            screen.choose_category(Some(ItemKind::Login.into()), cx);
        });
        screen.read_with(cx, |screen, cx| {
            assert!(screen.popover.is_none(), "choosing closes the menu");
            assert!(screen.visible_items(cx).iter().all(|row| row.kind == ItemKind::Login));
            assert_eq!(screen.scope_items(cx).len(), 8);
        });
        let logins = titles(cx);
        assert!(!logins.is_empty() && logins.len() < 8);

        // The order: by title both ways, then the favourites first.
        screen.update(cx, |screen, cx| {
            screen.choose_category(None, cx);
            screen.choose_sort(SortMode::TitleAsc, cx);
        });
        let ascending = titles(cx);
        let mut sorted = ascending.clone();
        sorted.sort_by_key(|title| super::fold(title));
        assert_eq!(ascending, sorted);
        screen.update(cx, |screen, cx| screen.choose_sort(SortMode::TitleDesc, cx));
        sorted.reverse();
        assert_eq!(titles(cx), sorted);
        screen.update(cx, |screen, cx| screen.choose_sort(SortMode::FavoritesFirst, cx));
        screen.read_with(cx, |screen, cx| {
            let rows = screen.visible_items(cx);
            let stars = rows.iter().filter(|row| row.favorite).count();
            assert_eq!(stars, 2);
            assert!(rows[..stars].iter().all(|row| row.favorite));
        });
        screen.update(cx, |screen, cx| screen.choose_sort(SortMode::UpdatedAsc, cx));
        let oldest_first = titles(cx);
        screen.update(cx, |screen, cx| screen.choose_sort(SortMode::UpdatedDesc, cx));
        assert_eq!(titles(cx), everything);
        assert_eq!(oldest_first.len(), 8);

        // The filter narrows the list shown and closing it forgets what was typed.
        screen.update_in(cx, |screen, window, cx| {
            screen.toggle_filter(window, cx);
            screen.filter.update(cx, |state, cx| state.set_value("BANQUE", window, cx));
        });
        assert_eq!(titles(cx), ["Banque Démo"]);
        screen.update_in(cx, |screen, window, cx| screen.toggle_filter(window, cx));
        screen.read_with(cx, |screen, cx| assert!(!screen.filter_open && screen.filter_query(cx).is_empty()));
        assert_eq!(titles(cx).len(), 8);

        // Escape closes the menu that is open, and a window opened over the screen closes it too.
        screen.update(cx, |screen, cx| screen.toggle_popover(Popover::Account, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("escape");
        assert!(screen.read_with(cx, |screen, _| screen.popover.is_none()));
        screen.update_in(cx, |screen, window, cx| {
            screen.toggle_popover(Popover::Sort, cx);
            screen.open_picker(window, cx);
            assert!(screen.popover.is_none());
            screen.close_modal(window, cx);
        });

        // An entry changed after the others stays where it was created in the order by creation.
        let oldest = screen.read_with(cx, |screen, _| {
            screen.items.iter().filter(|row| !row.deleted && !row.archived).min_by_key(|row| row.created_at).unwrap().id
        });
        screen.update(cx, |screen, cx| {
            screen.toggle_favorite(oldest, true, cx);
            screen.choose_sort(SortMode::CreatedAsc, cx);
        });
        screen.read_with(cx, |screen, cx| {
            let created = screen.visible_items(cx);
            assert_eq!(created[0].id, oldest);
            assert!(created[0].updated_at > created[0].created_at);
            assert!(created.windows(2).all(|pair| pair[0].created_at <= pair[1].created_at));
        });
        screen.update(cx, |screen, cx| screen.choose_sort(SortMode::UpdatedDesc, cx));
        assert_eq!(screen.read_with(cx, |screen, cx| screen.visible_items(cx)[0].id), oldest);
        screen.update(cx, |screen, cx| screen.toggle_favorite(oldest, false, cx));

        // A tag of the open entry shows its list and keeps the entry open; the menu of the
        // account closes it and leaves the view of a tag.
        let tagged_entry = screen.read_with(cx, |screen, _| screen.items.iter().find(|row| row.tags.iter().any(|tag| tag == "perso")).unwrap().id);
        screen.update(cx, |screen, cx| {
            screen.select_item(tagged_entry, cx);
            screen.show_tag("perso".into(), cx);
            assert!(screen.nav == Nav::Tag("perso".into()) && screen.selected == Some(tagged_entry));
            screen.choose_account(false, cx);
            assert!(screen.nav == Nav::All && screen.selected.is_none() && !screen.all_accounts);
            screen.choose_account(true, cx);
        });

        // A tag shows its entries; when the last one goes to the bin, the list is everything again.
        let tags = screen.read_with(cx, |screen, _| screen.tags());
        let (tag, count) = tags.iter().find(|(tag, _)| tag.as_ref() == "perso").cloned().expect("the demo vault has this tag");
        screen.update_in(cx, |screen, window, cx| {
            screen.select_nav(Nav::Tag(tag.clone()), window, cx);
            screen.set_tags_hidden(true, window, cx);
            assert!(screen.tags_hidden && screen.nav == Nav::All);
            screen.set_tags_hidden(false, window, cx);
            assert!(!screen.tags_hidden);
            assert_eq!(screen.tags(), tags);
        });
        let mut folded: Vec<String> = tags.iter().map(|(tag, _)| super::fold(tag)).collect();
        let in_order = folded.clone();
        folded.sort();
        assert_eq!(in_order, folded);
        screen.update_in(cx, |screen, window, cx| screen.select_nav(Nav::Tag(tag.clone()), window, cx));
        let tagged: Vec<_> = screen.read_with(cx, |screen, cx| screen.visible_items(cx).iter().map(|row| row.id).collect());
        assert_eq!(tagged.len(), count);
        screen.update(cx, |screen, cx| {
            for id in &tagged {
                screen.move_to_trash(*id, cx);
            }
        });
        screen.read_with(cx, |screen, _| {
            assert!(screen.nav == Nav::All);
            assert!(!screen.tags().iter().any(|(known, _)| *known == tag));
        });

        // A collection cannot expose or permanently remove entries of another vault.
        screen.update(cx, |screen, cx| {
            let outside = screen.items.iter().find(|row| row.id == tagged_entry).unwrap().vault_id;
            let inside = screen.items.iter().find(|row| !row.deleted && row.vault_id != outside).unwrap();
            let (inside_id, inside_vault) = (inside.id, inside.vault_id);
            screen.move_to_trash(inside_id, cx);
            screen.select_item(tagged_entry, cx);
            assert!(screen.detail.is_some());
            let settings = crate::settings::Settings {
                active_collection_id: "one".into(),
                collections: vec![crate::settings::VaultCollection {
                    id: "one".into(), name: "Travail".into(), vault_ids: vec![inside_vault.to_string()], include_new_vaults: false,
                }],
                ..Default::default()
            };
            screen.open_large_type("Code 2FA".into(), zeroize::Zeroizing::new("123456".to_owned()), cx);
            assert!(screen.large_type.is_some());
            screen.collections.follow(&settings);
            screen.enforce_collection(cx);
            assert!(screen.large_type.is_none());
            assert!(screen.detail.is_none() && screen.selected.is_none());
            screen.select_item(tagged_entry, cx);
            assert!(screen.detail.is_none());
            screen.empty_trash(cx);
            let store = screen.vault.store();
            assert!(store.get_item_any(inside_id).is_err());
            assert!(store.get_item_any(tagged_entry).unwrap().deleted);
        });

        // The bin is emptied at once.
        screen.update_in(cx, |screen, window, cx| {
            screen.select_nav(Nav::Trash, window, cx);
            assert_eq!(screen.visible_items(cx).len(), count);
            screen.empty_trash(cx);
            assert!(screen.visible_items(cx).is_empty());
        });
        assert_eq!(
            screen.read_with(cx, |screen, _| screen.toast.clone().unwrap_or_default().to_string()),
            "Corbeille vidée définitivement."
        );
        // Windows keeps the database file locked until the window releases its store.
        drop((screen, slot, _root));
        cx.update(|window, _| window.remove_window());
        cx.run_until_parked();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn monograms_and_their_colours_match_the_web_build() {
        assert_eq!(monogram_letters("Boulangerie en ligne"), "BE");
        assert_eq!(monogram_letters("Banque Démo"), "BD");
        assert_eq!(monogram_letters("Messagerie"), "Me");
        assert_eq!(monogram_letters("Vidéo à la demande"), "VÀ");
        assert_eq!(monogram_letters("LocalVault"), "LV");
        assert_eq!(monogram_letters("https://www.exemple.fr"), "EF");
        // The colours the web build draws for these addresses (measured in its page).
        let palette = |seed: &str| MONOGRAM_PALETTES[(hash_string(seed) as usize) % 8].0;
        assert_eq!(palette("https://boulangerie.exemple.fr"), 0xe5e2f5);
        assert_eq!(palette("https://banque.exemple.fr"), 0xe3ede1);
        assert_eq!(palette("https://mail.exemple.fr"), 0xe5e2f5);
        assert_eq!(palette("https://legumes.exemple.fr"), 0xe3ede1);
    }

    #[test]
    fn the_security_page_counts_weak_and_reused_passwords() {
        let dir = std::env::temp_dir().join(format!("localvault-gpui-audit-{}", std::process::id()));
        let mut store = crate::demo::open_demo_vault(&dir.join("vault.db"), "correct horse").unwrap();
        let clean = super::read_audit(&store, &super::HashMap::new(), true).unwrap();
        assert!(clean.ids(super::Issue::Weak).is_empty());
        assert_eq!(clean.report.score, 100);

        let personal = store.list_vaults().unwrap()[0].id;
        for (title, url) in [("Forum", "http://forum.exemple.fr"), ("Journal", "https://journal.exemple.fr")] {
            store
                .put_item(
                    personal,
                    vault_core::ItemDraft {
                        id: None,
                        kind: vault_core::ItemKind::Login,
                        title: title.into(),
                        urls: vec![url.into()],
                        username: "camille".into(),
                        password: "abc".to_string().into(),
                        totp_uri: None,
                        notes: String::new().into(),
                        custom_fields: Vec::new(),
                        tags: Vec::new(),
                        favorite: false,
                        attachments: Vec::new(),
                        passkeys: Vec::new(),
                    },
                )
                .unwrap();
        }
        let audit = super::read_audit(&store, &super::HashMap::new(), true).unwrap();
        assert_eq!(audit.ids(super::Issue::Weak).len(), 2);
        assert_eq!(audit.ids(super::Issue::Reused).len(), 2);
        assert_eq!(audit.ids(super::Issue::Http).len(), 1);
        let mut feeds = super::watch::Feeds::default();
        feeds.totp.sites.insert("forum.exemple.fr".into(), String::new());
        feeds.passkeys.sites.insert("journal.exemple.fr".into(), String::new());
        for domain in ["forum.exemple.fr", "journal.exemple.fr"] {
            feeds.incidents.sites.insert(domain.into(), "2025-03-10".into());
        }
        let refreshed = super::read_audit_with(&store, &super::HashMap::new(), false, &feeds).unwrap();
        assert_eq!(refreshed.ids(super::Issue::Incident).len(), 2);
        assert_eq!(refreshed.ids(super::Issue::Passkey).len(), 1);
        assert_eq!(refreshed.ids(super::Issue::TwoFactor).len(), 1);
        assert!(refreshed.ids(super::Issue::Leaked).is_empty());
        assert_eq!(audit.strengths[3], clean.strengths[3] + 2);
        assert!(audit.report.score < 100);
        // The two entries share one password: one thing to do, which gives points back.
        let first = &audit.actions[0];
        assert!(first.issue == super::Issue::Reused && first.item.is_none());
        assert_eq!(first.title.as_ref(), "Forum, Journal");
        assert!(first.gain > 0.);
        assert!(audit.unique_percent.unwrap() < 100 && clean.unique_percent == Some(100));
        assert!(audit.vault_scores.iter().any(|(vault, score)| *vault == personal && *score < 100));
        assert!(audit.ids(super::Issue::Old).is_empty());
        assert!(audit.ids(super::Issue::Passkey).is_empty());

        // A password the search found in a leak comes first and costs the most.
        let forum = store.list_all_items().unwrap().into_iter().find(|item| item.title == "Forum").unwrap().id;
        // A reading made while the leaks are unknown leaves the history alone.
        let unrecorded = super::read_audit(&store, &super::HashMap::from([(forum, 3)]), false).unwrap();
        assert_eq!(unrecorded.history[0].1, audit.report.score);
        let leaked = super::read_audit(&store, &super::HashMap::from([(forum, 3)]), true).unwrap();
        assert_eq!(leaked.ids(super::Issue::Leaked).len(), 1);
        assert!(leaked.actions[0].issue == super::Issue::Leaked && leaked.actions[0].item == Some(forum));
        assert!(leaked.report.score < audit.report.score);
        // Two leaked passwords both stay worth fixing: the capped cost is shared between them.
        let other = store.list_all_items().unwrap().into_iter().find(|item| item.id != forum && !item.password.is_empty()).unwrap().id;
        let both = super::read_audit(&store, &super::HashMap::from([(forum, 3), (other, 1)]), false).unwrap();
        let leaks: Vec<_> = both.actions.iter().filter(|action| action.issue == super::Issue::Leaked).collect();
        assert_eq!(leaks.len(), 2);
        assert!(leaks.iter().all(|action| action.gain >= 1.));
        // One score a day: the recorded readings of today left one line.
        assert_eq!(leaked.history.len(), 1);
        assert_eq!(leaked.history[0].1, leaked.report.score);
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn login_list_prefers_the_first_visible_email_and_falls_back_to_the_username() {
        let dir = tempfile::tempdir().unwrap();
        let store = crate::demo::open_demo_vault(&dir.path().join("vault.db"), "correct horse").unwrap();
        let mut login = store.list_all_items().unwrap().into_iter()
            .find(|item| item.kind == super::ItemKind::Login).unwrap();
        login.username = "user42".into();
        let field = |kind: &str, section: &str, value: &str| vault_core::CustomField {
            name: "E-mail".into(), kind: kind.into(), section: section.into(),
            value: zeroize::Zeroizing::new(value.into()),
        };
        login.custom_fields = vec![
            field("email", "Recovery", "backup@example.org"),
            field("password", "", "hidden"),
            field("email", "", "  "),
        ];
        assert_eq!(super::item_row(login.clone(), None).subtitle, "user42");
        login.custom_fields.push(field("text", "", "second@example.org"));
        assert_eq!(super::item_row(login.clone(), None).subtitle, "second@example.org");
        login.custom_fields.insert(0, field("email", "", " first@example.org "));
        assert_eq!(super::item_row(login, None).subtitle, "first@example.org");
    }

    #[test]
    fn a_card_of_the_list_shows_its_network_and_its_masked_number() {
        let dir = std::env::temp_dir().join(format!("localvault-gpui-cards-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = crate::demo::open_demo_vault(&dir.join("vault.db"), "correct horse").unwrap();
        let rows = super::read_items(&store).unwrap();
        let card = rows.iter().find(|row| row.kind == super::ItemKind::Card).unwrap();
        assert_eq!(card.subtitle, "5555 **** 4444");
        assert_eq!(card.card_network, Some(super::CardNetwork::Mastercard));
        // A login keeps its user name, and no entry but a card names a network.
        assert!(rows.iter().filter(|row| row.kind != super::ItemKind::Card).all(|row| row.card_network.is_none()));
        assert!(rows.iter().any(|row| row.kind == super::ItemKind::Login && row.subtitle == "camille@exemple.fr"));
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn strength_follows_the_same_six_points() {
        assert!(password_strength("").is_none());
        assert_eq!(password_strength("abc").unwrap().label, "Faible");
        assert_eq!(password_strength("exemple-de-mot-de-passe").unwrap().label, "Bon");
        assert_eq!(password_strength("Exemple-de-mot-2-passe").unwrap().label, "Fort");
    }

    #[test]
    fn codes_months_and_search_text_read_like_the_web_build() {
        assert_eq!(format_totp("482913"), "482 • 913");
        assert_eq!(format_totp("12345678"), "1234 • 5678");
        assert_eq!(month_bucket(0), "SANS DATE");
        assert!(month_bucket(1_797_200_000_000).ends_with("2026"));
        assert_eq!(fold("  Vidéo À la Demande "), "video a la demande");
        assert_eq!(initials("Démonstration"), "DÉ");
        assert_eq!(days_left_in_trash(None), 30);
    }
}
