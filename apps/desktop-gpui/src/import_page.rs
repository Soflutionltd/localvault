//! "Importer des mots de passe", the shipped app's `drawImportView()`: a source to pick, the
//! way to export from it, the file found in Downloads or chosen by hand, what it holds, then
//! the import and its report. The files are read, previewed and imported by the backend.

use std::time::Duration;

use gpui_kit::component::input::{Escape, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::Value;
use vault_desktop_engine::Command;

use crate::language::tr;
use crate::share_data::{Backend, VaultInfo, vaults_of};
use crate::share_ui::{
    actions_row, area_box, button, field_label, in_background, note, page, page_header, problem, section_card, select_face, select_list,
    select_option, tick_row,
};
use crate::ui::{accent_color, surface_color, subtle_color, BORDER_ALPHA, BORDER_STRONG_ALPHA, ButtonTone, FONT_MONO, ink_color, secondary_color, neutral_tint, icon, paths, rgba_hex};

mod authenticator;

pub enum ImportEvent {
    Close,
    /// Entries were written: the lists of the window are out of date.
    Imported,
    /// tr("View entries"): back to the list of everything.
    ViewItems,
    Toast(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Source {
    Authenticator,
    Chrome,
    Apple,
    Firefox,
    OnePassword,
    Managers,
    Cxf,
}

impl Source {
    /// Fixed local illustrations. Selecting a source does not fetch its icon over the network.
    pub(crate) fn logo(self, size: f32) -> Img {
        let artwork = match self {
            Self::Chrome => include_str!("../assets/import/chrome.svg"),
            Self::Apple => include_str!("../assets/import/safari.svg"),
            Self::Firefox => include_str!("../assets/import/firefox.svg"),
            Self::OnePassword => include_str!("../assets/import/onepassword.svg"),
            Self::Authenticator => include_str!("../assets/import/authenticator.svg"),
            Self::Managers => include_str!("../assets/import/files.svg"),
            Self::Cxf => include_str!("../assets/import/passkey.svg"),
        };
        img(crate::share_ui::svg_picture(artwork)).size(px(size)).flex_none()
    }
}

const SOURCES: [(Source, &str, &str); 7] = [
    (Source::Chrome, "Google Chrome", "Brave, Edge, Arc"),
    (Source::Apple, "Safari", "Mots de passe Apple"),
    (Source::Firefox, "Firefox", "Mots de passe"),
    (Source::OnePassword, "1Password", "Archive .1pux ou CSV"),
    (Source::Managers, "Autres sources", "CSV ou archive ZIP"),
    (Source::Cxf, "Clés d’accès", "Fichier CXF"),
    (Source::Authenticator, "Google Authenticator", "Transférer mes codes de vérification par QR"),
];

/// `CHROMIUM_VARIANTS`: what the backend calls the browser, its name, the page of its exports.
const CHROMIUM_VARIANTS: [(&str, &str, &str); 4] = [
    ("chrome", "Google Chrome", "chrome://password-manager/settings"),
    ("brave", "Brave", "brave://password-manager/settings"),
    ("edge", "Edge", "edge://wallet/passwords"),
    ("arc", "Arc", "arc://settings/passwords"),
];

/// The three ways a file is read: a CSV of logins, a full 1Password export, or passkeys.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Csv,
    OnePux,
    Cxf,
}

/// What a file may be, from its name.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FileKind {
    Known(Format),
    /// An archive holds passkeys or a CSV: both are tried, passkeys first.
    Archive,
}

pub const UNKNOWN_FORMAT: &str = "Format non reconnu. Sélectionnez un fichier .csv, .1pux, .cxf, .json ou .zip.";

pub fn file_kind(path: &str) -> Option<FileKind> {
    let lower = path.to_lowercase();
    if lower.ends_with(".1pux") {
        Some(FileKind::Known(Format::OnePux))
    } else if lower.ends_with(".cxf") || lower.ends_with(".json") {
        Some(FileKind::Known(Format::Cxf))
    } else if lower.ends_with(".zip") {
        Some(FileKind::Archive)
    } else if lower.ends_with(".csv") {
        Some(FileKind::Known(Format::Csv))
    } else {
        None
    }
}

/// `fileBaseName()`.
pub fn file_base_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().filter(|name| !name.is_empty()).unwrap_or(path)
}

/// Reads what a file holds, the way its name says, and tells which way worked.
fn preview(backend: &Backend, path: &str) -> Result<(Format, Value), String> {
    let path = path.to_string();
    match file_kind(&path).ok_or(UNKNOWN_FORMAT)? {
        FileKind::Known(Format::OnePux) => Ok((Format::OnePux, backend(Command::Preview1Pux { path })?)),
        FileKind::Known(Format::Cxf) => Ok((Format::Cxf, backend(Command::PreviewCxf { path })?)),
        FileKind::Known(Format::Csv) => Ok((Format::Csv, backend(Command::PreviewCsv { path: Some(path), csv: None })?)),
        FileKind::Archive => match backend(Command::PreviewCxf { path: path.clone() }) {
            Ok(found) => Ok((Format::Cxf, found)),
            Err(_) => Ok((Format::Csv, backend(Command::PreviewCsv { path: Some(path), csv: None })?)),
        },
    }
}

fn count(value: &Value, key: &str) -> u64 {
    value[key].as_u64().unwrap_or(0)
}

fn names(value: &Value, key: &str) -> Vec<String> {
    value[key].as_array().map(|names| names.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
}

fn joined(parts: impl IntoIterator<Item = Option<String>>) -> String {
    parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// The first names of a list, then "…" when there are more.
fn first_names(names: &[String], shown: usize) -> String {
    format!("{}{}", names.iter().take(shown).cloned().collect::<Vec<_>>().join(", "), if names.len() > shown { "…" } else { "" })
}

/// The line under the name of a file found in Downloads.
pub fn detected_meta(file: &Value) -> String {
    joined([
        Some(file["source_label"].as_str().filter(|label| !label.is_empty()).unwrap_or("Export détecté").to_string()),
        Some(format!("{} élément(s)", count(file, "total_items"))),
        (count(file, "with_totp") > 0).then(|| format!("{} code(s) 2FA", count(file, "with_totp"))),
        (count(file, "passkeys_count") > 0).then(|| format!("{} passkey(s)", count(file, "passkeys_count"))),
    ])
}

/// The line under the name of a file whose content was read.
pub fn preview_meta(format: Format, found: &Value) -> String {
    let named = |key: &str, label: &str| found[key].as_str().filter(|name| !name.is_empty()).map(|name| format!("{label} : {name}"));
    match format {
        Format::OnePux => joined([
            named("account_name", "Compte 1Password"),
            Some(format!("{} élément(s)", count(found, "total_items"))),
            (count(found, "attachments_count") > 0).then(|| format!("{} pièce(s) jointe(s)", count(found, "attachments_count"))),
        ]),
        Format::Cxf => joined([
            named("exporter", "Source"),
            Some(format!("{} passkey(s)", count(found, "passkeys_count"))),
            Some(format!("{} élément(s)", count(found, "total_items"))),
        ]),
        Format::Csv => joined([
            named("source_label", "Source"),
            Some(format!("{} élément(s)", count(found, "total_items"))),
            (count(found, "with_totp") > 0).then(|| format!("{} code(s) 2FA", count(found, "with_totp"))),
            (count(found, "favorites_count") > 0).then(|| format!("{} favori(s)", count(found, "favorites_count"))),
        ]),
    }
}

/// One vault of a 1Password export: its name, what becomes of it, whether that is a new vault,
/// and how many entries it brings. A vault without entries is not shown.
pub fn one_pux_vaults(found: &Value, existing: &[String]) -> Vec<(String, &'static str, bool, String)> {
    let known: Vec<String> = existing.iter().map(|name| name.trim().to_lowercase()).collect();
    found["vaults"]
        .as_array()
        .map(|vaults| {
            vaults
                .iter()
                .filter(|vault| count(vault, "active_count") + count(vault, "archived_count") > 0)
                .map(|vault| {
                    let name = vault["name"].as_str().unwrap_or_default();
                    let lower = name.trim().to_lowercase();
                    let personal = vault["vault_type"].as_str().unwrap_or_default().eq_ignore_ascii_case("P")
                        || ["personal", "personnel", "private", "privé"].contains(&lower.as_str());
                    let (badge, new) = if personal {
                        ("Fusionné dans Personnel", false)
                    } else if known.contains(&lower) {
                        ("Coffre existant", false)
                    } else {
                        ("Nouveau coffre", true)
                    };
                    let entries = if count(vault, "archived_count") > 0 {
                        format!("{} actif(s) · {} archivé(s)", count(vault, "active_count"), count(vault, "archived_count"))
                    } else {
                        format!("{} élément(s)", count(vault, "active_count"))
                    };
                    (if name.is_empty() { "Sans nom".to_string() } else { name.to_string() }, badge, new, entries)
                })
                .collect()
        })
        .unwrap_or_default()
}

fn passkey_report(report: &Value) -> String {
    let repeated = count(report, "passkeys_repeated");
    let deferred = count(report, "passkeys_deferred");
    let unmatched = count(report, "passkeys_unmatched");
    let vaults = count(report, "passkeys_vault_deferred");
    let rows = [
        (tr("Passkeys received"), count(report, "passkeys_count"), true),
        (tr("Passkeys added"), count(report, "passkeys_imported"), true),
        (tr("Already saved"), count(report, "passkeys_skipped").saturating_sub(repeated), true),
        (tr("Creation dates corrected"), count(report, "passkey_dates_repaired"), false),
        (tr("Repeated in the transfer"), repeated, false),
        (tr("Passkeys not imported"), deferred, true),
        (tr("No unique editable login"), unmatched, false),
        (tr("Destination unavailable"), vaults, false),
        (tr("Other transfer issues"), deferred.saturating_sub(unmatched + vaults), false),
        (tr("Entries created"), count(report, "items_created"), false),
        (tr("Updated"), count(report, "items_updated"), false),
    ];
    rows.into_iter()
        .filter(|(_, number, always)| *always || *number > 0)
        .map(|(label, number, _)| format!("{label} {number}"))
        .collect::<Vec<_>>().join(" · ")
}

/// What an import did, in one line; `None` when it changed nothing.
pub fn report_summary(format: Format, report: &Value) -> String {
    let some = |key: &str, text: &str| (count(report, key) > 0).then(|| format!("{} {text}", count(report, key)));
    let (summary, nothing) = match format {
        Format::OnePux => {
            let created = names(report, "vaults_created");
            (
                joined([
                    some("imported", "nouveau(x) élément(s)"),
                    some("items_updated", "fiche(s) complétée(s)"),
                    some("items_skipped", "doublon(s) ignoré(s)"),
                    some("attachments_imported", "pièce(s) jointe(s) chiffrée(s)"),
                    some("archived", "archivé(s)"),
                    (!created.is_empty()).then(|| format!("{} coffre(s) créé(s) : {}", created.len(), created.join(", "))),
                    some("skipped_trashed", "élément(s) de la corbeille 1Password ignoré(s)"),
                ]),
                "Aucune modification nécessaire (tout était déjà présent).",
            )
        }
        Format::Cxf if report["passkeys_count"].is_number() => return passkey_report(report),
        Format::Cxf => (
            joined([
                some("passkeys_imported", "passkey(s) importée(s)"),
                some("items_updated", "fiche(s) enrichie(s)"),
                some("items_created", "nouvelle(s) fiche(s)"),
                some("passkeys_skipped", "déjà présente(s)"),
            ]),
            "Aucune nouvelle passkey à importer.",
        ),
        Format::Csv => (
            joined([
                some("imported", "nouveau(x) élément(s)"),
                some("items_updated", "fiche(s) complétée(s)"),
                some("items_skipped", "doublon(s) ignoré(s)"),
                some("with_totp", "code(s) 2FA"),
            ]),
            "Tout était déjà à jour dans ce coffre.",
        ),
    };
    if summary.is_empty() { nothing.to_string() } else { summary }
}

/// What the person reads the moment an import ends.
pub fn import_toast(format: Format, attach_only: bool, report: &Value) -> String {
    match format {
        Format::OnePux if attach_only => {
            format!("{} fiche(s) complétée(s) · {} déjà à jour.", count(report, "items_updated"), count(report, "items_skipped"))
        }
        Format::OnePux => format!(
            "{} nouveau(x) · {} complétée(s) · {} doublon(s) ignoré(s).",
            count(report, "imported"),
            count(report, "items_updated"),
            count(report, "items_skipped")
        ),
        Format::Cxf => format!("{} passkey(s) importée(s).", count(report, "passkeys_imported")),
        Format::Csv => {
            let updated = count(report, "items_updated");
            format!("{} importé(s){}.", count(report, "imported"), if updated > 0 { format!(" · {updated} complété(s)") } else { String::new() })
        }
    }
}

/// What became of the file the entries came from, and whether that is good news. A report
/// with nothing to say about a file (a pasted text) answers `None`.
pub fn source_note(format: Format, report: &Value, from_file: bool) -> Option<(String, bool)> {
    if format == Format::Cxf && from_file && count(report, "passkeys_deferred") > 0 {
        return Some((tr("Check these matches before removing the source file.").to_owned(), false));
    }
    if format == Format::OnePux {
        let review = count(report, "items_ambiguous") + count(report, "items_conflicting");
        if review > 0 || !names(report, "attachments_skipped").is_empty() {
            return Some((format!("{} {} · {} {}. {}", tr("Review required"), review,
                tr("Attachments not imported"), names(report, "attachments_skipped").len(), tr("Check these matches before removing the source file.")), false));
        }
    }
    let deleted = report["source_deleted"].as_bool().unwrap_or(false);
    let failed = report["delete_error"].as_str().filter(|problem| !problem.is_empty());
    match format {
        Format::OnePux => Some(if deleted {
            ("Le fichier .1pux non chiffré a bien été supprimé du disque.".to_string(), true)
        } else if let Some(problem) = failed {
            (format!("Impossible de supprimer automatiquement le fichier .1pux ({problem}). Pensez à le supprimer manuellement."), false)
        } else {
            ("Pensez à supprimer le fichier .1pux et à vider la Corbeille macOS : ce fichier contient vos données en clair.".to_string(), false)
        }),
        Format::Cxf => None,
        Format::Csv => {
            if deleted {
                Some(("Le fichier d'export en clair a été supprimé du disque.".to_string(), true))
            } else if let Some(problem) = failed {
                Some((format!("Impossible de supprimer automatiquement le fichier ({problem}). Supprimez-le manuellement."), false))
            } else {
                from_file.then(|| ("Pensez à supprimer votre fichier CSV de Téléchargements : il contient vos mots de passe en clair.".to_string(), false))
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Preserve,
    Single,
    AttachOnly,
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Mode::Preserve => "preserve",
            Mode::Single => "single",
            Mode::AttachOnly => "attach_only",
        }
    }
}

fn can_import(vault: &VaultInfo) -> bool {
    vault.access.desktop && vault_core::Role::parse(&vault.role).is_some_and(|role| role.can_write())
}

pub struct ImportPage {
    qr: Option<zeroize::Zeroizing<String>>,
    backend: Option<Backend>,
    vaults: Vec<VaultInfo>,
    multi_allowed: bool,
    source: Source,
    variant: usize,
    format: Format,
    file_path: String,
    preview: Option<Value>,
    loading: bool,
    importing: bool,
    mode: Mode,
    target: String,
    delete_source: bool,
    csv: Entity<TextareaState>,
    paste_open: bool,
    select_open: bool,
    error: Option<SharedString>,
    report: Option<Value>,
    /// Whether the report is about a file, not a pasted text.
    report_from_file: bool,
    detected: Vec<Value>,
    dismissed: Vec<String>,
    url_hint: String,
    focus: FocusHandle,
}

impl EventEmitter<ImportEvent> for ImportPage {}

impl ImportPage {
    /// `selected` is the vault the window shows, where a CSV goes unless another is chosen.
    pub fn new(backend: Option<Backend>, selected: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let csv = cx.new(|cx| {
            TextareaState::new(window, cx).rows(5).placeholder("Collez ici le contenu CSV (Chrome, Firefox, Safari, Bitwarden, 1Password…)")
        });
        let page = Self {
            qr: None,
            backend: backend.clone(),
            vaults: Vec::new(),
            multi_allowed: false,
            source: Source::Chrome,
            variant: 0,
            format: Format::Csv,
            file_path: String::new(),
            preview: None,
            loading: false,
            importing: false,
            mode: Mode::Single,
            target: selected.unwrap_or_default(),
            delete_source: true,
            csv,
            paste_open: false,
            select_open: false,
            error: None,
            report: None,
            report_from_file: false,
            detected: Vec::new(),
            dismissed: Vec::new(),
            url_hint: String::new(),
            focus: cx.focus_handle(),
        };
        in_background(backend.clone(), window, cx, |backend| backend(Command::ListVaults), |this, vaults, _, _| match vaults {
            Ok(vaults) => {
                let listed = vaults_of(&vaults);
                this.vaults = listed.into_iter().filter(can_import).collect();
                // Never fall back to an arbitrary shared vault.
                if !this.vaults.iter().any(|vault| vault.id == this.target) {
                    this.target =
                        this.vaults.iter().find(|vault| vault.personal).map(|vault| vault.id.clone()).unwrap_or_default();
                }
            }
            Err(message) => this.error = Some(message.into()),
        });
        if let Some(backend) = backend {
            // Downloads is looked at every two seconds while the page waits for a file.
            cx.spawn_in(window, async move |this, cx| {
                loop {
                    let Ok(waiting) = this.update(cx, |this, _| this.waits_for_a_file()) else {
                        break;
                    };
                    if waiting {
                        let backend = backend.clone();
                        let found = cx.background_spawn(async move { backend(Command::ScanDownloadsImports { since_ms: None }) }).await;
                        // A file the browser is still writing fails to read: the next look finds it.
                        if let Ok(found) = found
                            && this.update(cx, |this, cx| this.show_detected(&found, cx)).is_err()
                        {
                            break;
                        }
                    }
                    cx.background_executor().timer(Duration::from_secs(2)).await;
                }
            })
            .detach();
        }
        page
    }

    /// Gives the keyboard to the page.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }

    fn waits_for_a_file(&self) -> bool {
        self.source != Source::Authenticator && !self.importing && !self.loading && self.preview.is_none() && self.report.is_none()
    }

    fn show_detected(&mut self, found: &Value, cx: &mut Context<Self>) {
        let files: Vec<Value> = found["candidates"]
            .as_array()
            .map(|files| files.iter().filter(|file| file["path"].as_str().is_some_and(|path| !self.dismissed.iter().any(|gone| gone == path))).cloned().collect())
            .unwrap_or_default();
        if files != self.detected && self.waits_for_a_file() {
            self.detected = files;
            cx.notify();
        }
    }

    /// Back to the first step, on the same source when asked.
    fn start_over(&mut self, keep_source: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.file_path.clear();
        self.preview = None;
        self.report = None;
        self.error = None;
        self.loading = false;
        self.mode = Mode::Single;
        self.delete_source = true;
        self.paste_open = false;
        self.select_open = false;
        self.url_hint.clear();
        self.csv.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        if !keep_source {
            self.source = Source::Chrome;
            self.variant = 0;
            self.format = Format::Csv;
        }
        cx.notify();
    }

    pub(crate) fn begin(&mut self, source: Source, window: &mut Window, cx: &mut Context<Self>) {
        self.choose_source(source, cx);
        match source {
            Source::Chrome if cfg!(target_os = "macos") => self.open_source("chrome", CHROMIUM_VARIANTS[0].2, String::new(), window, cx),
            Source::Apple if cfg!(target_os = "macos") => self.open_source("apple", "", String::new(), window, cx),
            Source::OnePassword if cfg!(target_os = "macos") => self.open_source("1password", "", String::new(), window, cx),
            _ => {}
        }
    }

    fn choose_source(&mut self, source: Source, cx: &mut Context<Self>) {
        self.qr = None;
        self.source = source;
        self.mode = Mode::Single;
        self.select_open = false;
        self.error = None;
        self.report = None;
        self.preview = None;
        self.file_path.clear();
        self.url_hint.clear();
        self.format = match source {
            Source::OnePassword => Format::OnePux,
            Source::Cxf => Format::Cxf,
            _ => Format::Csv,
        };
        cx.notify();
    }

    /// `handleImportFileSelected()`: reads what a file holds, whichever source was picked.
    pub fn use_file(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if path.is_empty() || self.loading || self.importing {
            return;
        }
        self.mode = Mode::Single;
        self.multi_allowed = false;
        self.error = None;
        self.report = None;
        match file_kind(&path) {
            None => {
                self.error = Some(UNKNOWN_FORMAT.into());
                cx.notify();
                return;
            }
            Some(FileKind::Known(Format::OnePux)) => {
                self.delete_source = false;
                self.source = Source::OnePassword;
                self.format = Format::OnePux;
            }
            Some(FileKind::Known(format)) => {
                if format == Format::Cxf {
                    self.source = Source::Cxf;
                    self.delete_source = false;
                }
                self.format = format;
            }
            Some(FileKind::Archive) => {}
        }
        self.file_path = path.clone();
        self.preview = None;
        self.loading = true;
        cx.notify();
        in_background(self.backend.clone(), window, cx, move |backend| preview(backend, &path), |this, found, _, _| {
            this.loading = false;
            match found {
                Ok((format, found)) => {
                    this.format = format;
                    if format == Format::Cxf {
                        this.source = Source::Cxf;
                        this.delete_source = false;
                    }
                    this.multi_allowed = format == Format::OnePux && found["multi_allowed"] == true;
                    if this.multi_allowed {
                        this.mode = Mode::Preserve;
                    }
                    this.preview = Some(found);
                }
                Err(message) => this.error = Some(message.into()),
            }
        });
    }

    /// The system's panel: any export for a CSV or a 1Password file, a passkey file otherwise.
    fn pick_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.source == Source::Authenticator { return self.pick_qr(window, cx) }
        let command = if self.format == Format::Cxf { Command::PickCxfFile } else { Command::PickImportFile };
        in_background(self.backend.clone(), window, cx, move |backend| backend(command), |this, picked, window, cx| match picked {
            Ok(picked) => {
                if let Some(path) = picked["path"].as_str() {
                    this.use_file(path.to_string(), window, cx);
                }
            }
            Err(message) => this.error = Some(message.into()),
        });
    }

    fn finish(&mut self, format: Format, attach_only: bool, from_file: bool, outcome: Result<Value, String>, cx: &mut Context<Self>) {
        self.importing = false;
        match outcome {
            Ok(mut report) => {
                if format == Format::OnePux && let Some(preview) = &self.preview {
                    report["logins_without_passkeys"] = preview["logins_without_passkeys"].clone();
                    report["passkeys_count"] = preview["passkeys_count"].clone();
                }
                let toast = if format == Format::Cxf && count(&report, "passkeys_deferred") > 0 {
                    format!("{} {}", tr("Passkeys not imported"), count(&report, "passkeys_deferred"))
                } else if format != Format::Csv && crate::language::code() != "fr" {
                    let review = count(&report, "items_ambiguous") + count(&report, "items_conflicting");
                    if review > 0 { format!("{} {review}", tr("Review required")) }
                    else { tr("Import complete").to_string() }
                } else { import_toast(format, attach_only, &report) };
                cx.emit(ImportEvent::Toast(toast));
                self.report = Some(report);
                self.report_from_file = from_file;
                self.preview = None;
                cx.emit(ImportEvent::Imported);
            }
            Err(message) if ["Multiple matching entries", "Incomplete passkey", "Conflicting passkey", "Several vaults"]
                .iter().any(|prefix| message.contains(*prefix)) => self.error = Some(tr("Transfer interrupted. Check the key, matching entries and destination vault.").into()),
            Err(message) => self.error = Some(message.into()),
        }
    }

    /// Imports the file that was previewed, the way its format asks.
    pub fn import_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.importing || self.loading || self.preview.is_none() || self.file_path.is_empty() {
            return;
        }
        if self.target.is_empty() || (self.format == Format::OnePux && self.mode != Mode::Single && !self.multi_allowed) {
            self.error = Some("Choisissez un coffre dans lequel vous pouvez écrire.".into());
            return cx.notify();
        }
        let (format, path, delete_source) = (self.format, self.file_path.clone(), self.delete_source);
        let attach_only = format == Format::OnePux && self.mode == Mode::AttachOnly;
        let command = match format {
            Format::OnePux => Command::Import1Pux {
                account_id: None,
                path,
                mode: self.mode.name().to_string(),
                vault_id: (self.mode == Mode::Single).then(|| self.target.clone()),
                delete_source: delete_source && !attach_only,
            },
            Format::Cxf => Command::ImportCxf { account_id: None, path, vault_id: Some(self.target.clone()), delete_source },
            Format::Csv => {
                if self.target.is_empty() {
                    return;
                }
                Command::ImportCsvFile { vault_id: self.target.clone(), path, delete_source }
            }
        };
        self.error = None;
        self.importing = true;
        cx.notify();
        in_background(self.backend.clone(), window, cx, move |backend| backend(command), move |this, outcome, _, cx| {
            this.finish(format, attach_only, true, outcome, cx)
        });
    }

    fn import_pasted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let csv = self.csv.read(cx).value().to_string();
        if self.importing || self.target.is_empty() || csv.trim().is_empty() {
            return;
        }
        let vault_id = self.target.clone();
        self.error = None;
        self.importing = true;
        cx.notify();
        in_background(self.backend.clone(), window, cx, move |backend| backend(Command::ImportCsv { vault_id, csv }), |this, outcome, window, cx| {
            if outcome.is_ok() {
                this.csv.update(cx, |state, cx| state.set_value(String::new(), window, cx));
                this.paste_open = false;
                this.file_path.clear();
            }
            this.finish(Format::Csv, false, false, outcome, cx)
        });
    }

    /// Opens the app the passwords come from; a browser also gets the address of its export
    /// page in the clipboard.
    fn open_source(&mut self, source: &'static str, fallback_hint: &'static str, toast: String, window: &mut Window, cx: &mut Context<Self>) {
        in_background(
            self.backend.clone(),
            window,
            cx,
            move |backend| backend(Command::OpenBrowserExport { source: source.to_string() }),
            move |this, opened, _, cx| match opened {
                Ok(opened) => {
                    if opened["launched"] == false {
                        this.error = Some("Ouverture impossible. Ouvrez l’application, puis suivez les étapes indiquées.".into());
                        return;
                    }
                    this.error = None;
                    if opened["direct"] == true { this.url_hint.clear(); return }
                    if !fallback_hint.is_empty() {
                        this.url_hint = opened["clipboard_url"].as_str().filter(|url| !url.is_empty()).unwrap_or(fallback_hint).to_string();
                    }
                    if !toast.is_empty() {
                        cx.emit(ImportEvent::Toast(toast));
                    }
                }
                Err(message) => this.error = Some(message.into()),
            },
        );
    }

    // ---- Drawing ---------------------------------------------------------------------------

    fn guide(title: impl Into<SharedString>, text: impl Into<SharedString>) -> Div {
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).child(title.into()))
            .child(div().text_size(px(12.5)).line_height(relative(1.5)).text_color(rgb(secondary_color())).child(text.into()))
    }

    fn guide_box() -> Div {
        div().flex().flex_col().gap(px(10.)).p(px(12.)).rounded(px(10.)).bg(rgb(subtle_color()))
    }

    fn guide_head(text: Div, launch: Stateful<Div>) -> Div {
        div().flex().items_start().justify_between().gap(px(12.)).child(text).child(launch)
    }

    fn dropzone(&self, title: &'static str, detail: &'static str, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("import-dropzone")
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .py(px(34.))
            .px(px(20.))
            .rounded(px(12.))
            .border_2()
            .border_dashed()
            .border_color(neutral_tint(BORDER_STRONG_ALPHA))
            .bg(rgb(subtle_color()))
            .text_center()
            .hover(|style| style.border_color(rgb(accent_color())).bg(rgba_hex(accent_color(), 0.06)))
            .drag_over::<ExternalPaths>(|style, _, _, _| style.border_color(rgb(accent_color())).bg(rgba_hex(accent_color(), 0.06)))
            .child(icon(paths::IMPORT, 26., ink_color()))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
            .child(note(detail))
            .on_click(cx.listener(|this, _, window, cx| this.pick_file(window, cx)))
    }

    fn loading_box(&self) -> Div {
        div().py(px(18.)).child(note(format!("Analyse de {}…", file_base_name(&self.file_path))))
    }

    /// The name of the file and what it holds, with the way to pick another.
    fn file_head(&self, found: &Value, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(file_base_name(&self.file_path).to_string()))
                    .child(note(if self.format == Format::Csv || crate::language::code() == "fr" {
                        preview_meta(self.format, found)
                    } else {
                        let (source, label, key) = if self.format == Format::OnePux {
                            ("account_name", tr("Attachments"), "attachments_count")
                        } else { ("exporter", tr("Passkeys"), "passkeys_count") };
                        format!("{} · {} {} · {} {}", found[source].as_str().unwrap_or_default(),
                            tr("Entries"), count(found, "total_items"), label, count(found, key))
                    })),
            )
            .child(
                button("import-change", tr("Change file"), ButtonTone::Secondary, true)
                    .when(self.importing, |change| change.opacity(0.5))
                    .on_click(cx.listener(|this, _, window, cx| {
                        if !this.importing {
                            this.pick_file(window, cx);
                        }
                    })),
            )
    }

    fn delete_option(&self, label: &'static str, cx: &mut Context<Self>) -> Stateful<Div> {
        tick_row("import-delete", label, self.delete_source, false).on_click(cx.listener(|this, _, _, cx| {
            if !this.importing {
                this.delete_source = !this.delete_source;
                cx.notify();
            }
        }))
    }

    /// Import and cancel actions under a preview. Nothing to import leaves the first one deaf.
    fn run_row(&self, label: String, total: u64, cancel: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static, cx: &mut Context<Self>) -> Div {
        let enabled = !self.importing && total > 0 && !self.target.is_empty();
        actions_row()
            .child(
                button("import-run", label, ButtonTone::Primary, false)
                    .when(!enabled, |run| run.opacity(0.5))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if enabled {
                            this.import_file(window, cx);
                        }
                    })),
            )
            .child(button("import-cancel", tr("Cancel"), ButtonTone::Secondary, false).when(self.importing, |cancel| cancel.opacity(0.5)).on_click(
                cx.listener(move |this, _, window, cx| {
                    if !this.importing {
                        cancel(this, window, cx);
                    }
                }),
            ))
    }

    /// "Coffre de destination" and its list.
    fn vault_select(&self, cx: &mut Context<Self>) -> Div {
        let shown = self.vaults.iter().find(|vault| vault.id == self.target).map_or_else(|| "Choisir un coffre".into(), |vault| vault.name.clone());
        let mut select = div().flex().flex_col().gap(px(6.)).child(select_face("import-vault", shown, self.select_open).on_click(cx.listener(
            |this, _, _, cx| {
                if !this.importing {
                    this.select_open = !this.select_open;
                    cx.notify();
                }
            },
        )));
        if self.select_open {
            let mut list = select_list();
            for (index, vault) in self.vaults.iter().enumerate() {
                let id = vault.id.clone();
                list = list.child(select_option(("import-vault-option", index), vault.name.clone(), vault.id == self.target).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.target = id.clone();
                        this.select_open = false;
                        cx.notify();
                    },
                )));
            }
            select = select.child(list);
        }
        select
    }

    fn report_box(&self, title: String, report: &Value, again: Option<(&'static str, bool)>, cx: &mut Context<Self>) -> Div {
        let review_keys = self.format == Format::Cxf && count(report, "passkeys_deferred") > 0;
        let mut done = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(div().flex().items_center().gap(px(8.)).child(if review_keys { icon(paths::SHIELD, 18., 0xb45309) } else { icon(paths::CHECK, 18., 0x34c759) }).child(div().font_weight(FontWeight::SEMIBOLD).child(title)))
            .child(note(if self.format != Format::OnePux || crate::language::code() == "fr" {
                report_summary(self.format, report)
            } else {
                format!("{} {} · {} {} · {} {} · {} {}", tr("Entries created"), count(report, "imported"),
                    tr("Updated"), count(report, "items_updated"), tr("Skipped"), count(report, "items_skipped"),
                    tr("Passkeys"), count(report, "passkeys_imported"))
            }));
        if let Some((text, good)) = source_note(self.format, report, self.report_from_file) {
            let text = if self.format != Format::OnePux || crate::language::code() == "fr"
                || count(report,"items_ambiguous") + count(report,"items_conflicting") > 0
                || !names(report,"attachments_skipped").is_empty() { text }
                else if good { tr("The source file was deleted.").to_string() } else { tr("The unencrypted file remains on your Mac. Keep it secure until you have verified the import.").to_string() };
            done = done.child(div().text_size(px(12.5)).text_color(rgb(if good { 0x1f8a3b } else { 0xb45309 })).child(text));
        }
        let skipped = names(report, "attachments_skipped");
        if self.format == Format::OnePux && !skipped.is_empty() {
            done = done.child(div().text_size(px(12.5)).text_color(rgb(0xb45309)).child(format!(
                "{} ({}) · {}.", tr("Attachments not imported"),
                skipped.len(),
                first_names(&skipped, 8)
            )));
        }
        let mut actions = actions_row().child(
            button("import-view", tr("View entries"), ButtonTone::Primary, false).on_click(cx.listener(|_, _, _, cx| cx.emit(ImportEvent::ViewItems))),
        );
        if self.format == Format::OnePux && count(report, "logins_without_passkeys") > 0 {
            actions = actions.child(
                button("import-transfer-keys", tr("Transfer passkeys"), ButtonTone::Secondary, false)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.start_over(false, window, cx);
                        this.choose_source(Source::Cxf, cx);
                        this.delete_source = false;
                    })),
            );
        }
        if let Some((label, keep_source)) = again {
            actions = actions.child(
                button("import-again", label, ButtonTone::Secondary, false)
                    .on_click(cx.listener(move |this, _, window, cx| this.start_over(keep_source, window, cx))),
            );
        }
        done.child(actions)
    }

    fn one_pux(&self, cx: &mut Context<Self>) -> Div {
        let mut card = div().flex().flex_col().gap(px(13.)).child(Self::guide_box().child(Self::guide_head(
            Self::guide(
                tr("Export from 1Password"),
                tr("Choose File > Export, select your account and save a .1pux file. Keep this unencrypted file in a secure location."),
            ),
            button("open-1password", tr("Open 1Password"), ButtonTone::Secondary, true)
                .on_click(cx.listener(|this, _, window, cx| this.open_source("1password", "", String::new(), window, cx))),
        )));
        if let Some(report) = &self.report {
            return card.child(self.report_box(tr("Import complete").into(), report, Some((tr("Import another file"), false)), cx));
        }
        if self.loading {
            return card.child(self.loading_box());
        }
        let Some(found) = self.preview.as_ref().filter(|_| !self.file_path.is_empty()) else {
            return card.child(self.dropzone(
                tr("Choose or drop a .1pux file"),
                tr("LocalVault reads this file on your Mac."),
                cx,
            ));
        };
        card = card.child(self.file_head(found, cx))
            .child(note(format!("{} {} · {} {}",
                tr("Passkeys included"), count(found, "passkeys_count"),
                tr("Logins without a passkey in this file"), count(found, "logins_without_passkeys"))))
            .child(note(tr("Existing passwords are kept. LocalVault fills missing fields only when it finds a unique match.")));
        if count(found, "logins_without_passkeys") > 0 {
            card = card.child(note(tr("1Password desktop exports omit passkeys. This file cannot tell you which accounts have one. Import your logins first, then transfer passkeys from your iPhone.")));
        }
        let existing: Vec<String> = self.vaults.iter().map(|vault| vault.name.clone()).collect();
        let mut list = div().flex().flex_col().rounded(px(10.)).border_1().border_color(neutral_tint(BORDER_ALPHA));
        for (index, (name, badge, new, entries)) in one_pux_vaults(found, &existing).into_iter().enumerate() {
            let (badge, entries) = if crate::language::code() == "fr" {
                (badge, entries)
            } else {
                let badge = if new { tr("New vault") } else if badge == "Fusionné dans Personnel" { tr("Personal vault") } else { tr("Existing vault") };
                let vault = &found["vaults"].as_array().into_iter().flatten()
                    .filter(|v| count(v,"active_count") + count(v,"archived_count") > 0)
                    .nth(index).unwrap_or(&Value::Null);
                (badge, format!("{} {} · {} {}", tr("Active entries"), count(vault, "active_count"), tr("Archived"), count(vault, "archived_count")))
            };
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .py(px(8.))
                    .px(px(12.))
                    .when(index > 0, |row| row.border_t_1().border_color(neutral_tint(BORDER_ALPHA)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(div().font_weight(FontWeight::MEDIUM).truncate().child(name))
                            .child(
                                div()
                                    .flex_none()
                                    .px(px(7.))
                                    .py(px(1.))
                                    .rounded_full()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .map(|tag| if new { tag.bg(rgba_hex(accent_color(), 0.12)).text_color(rgb(accent_color())) } else { tag.bg(neutral_tint(0.06)).text_color(rgb(secondary_color())) })
                                    .child(badge),
                            ),
                    )
                    .child(note(entries).flex_none()),
            );
        }
        card = card.child(list);
        if count(found, "skipped_trashed") > 0 {
            card = card.child(note(format!("{} {}", tr("Trash ignored"), count(found, "skipped_trashed"))));
        }
        let skipped = names(found, "attachments_skipped");
        if !skipped.is_empty() {
            card = card.child(div().text_size(px(12.5)).text_color(rgb(0xb45309)).child(format!(
                "{} {} ({})", tr("Attachments not imported"),
                skipped.len(),
                first_names(&skipped, 5)
            )));
        }
        let mut modes = div().flex().flex_col().gap(px(9.));
        for (index, (mode, label)) in [
            (Mode::Preserve, tr("Keep the original vaults and complete matching entries")),
            (Mode::Single, tr("Merge into one vault")),
            (Mode::AttachOnly, tr("Update matching entries only")),
        ]
        .into_iter()
        .enumerate()
        {
            if !self.multi_allowed && mode != Mode::Single { continue }
            modes = modes.child(tick_row(("import-mode", index), label, self.mode == mode, true).on_click(cx.listener(move |this, _, _, cx| {
                if !this.importing {
                    this.mode = mode;
                    cx.notify();
                }
            })));
        }
        if self.mode == Mode::Single {
            modes = modes.child(self.vault_select(cx));
        }
        let total = count(found, "total_items");
        let label = if self.importing {
            tr("Importing…").to_string()
        } else if self.mode == Mode::AttachOnly {
            format!("{} ({total})", tr("Update matching entries only"))
        } else {
            format!("{} ({total})", tr("Import"))
        };
        card.child(modes)
            .when(self.mode != Mode::AttachOnly, |card| card.child(self.delete_option(tr("Delete the unencrypted file after a complete import"), cx)))
            .when(self.mode == Mode::AttachOnly, |card| card.child(note(tr("The unencrypted file remains on your Mac. Keep it secure until you have verified the import."))))
            .child(self.run_row(label, total, |this, window, cx| this.start_over(false, window, cx), cx))
    }

    fn cxf(&self, cx: &mut Context<Self>) -> Div {
        let card = div().flex().flex_col().gap(px(13.)).child(Self::guide_box().child(Self::guide(
            tr("Transfer passkeys"),
            tr("On iOS 26 or later, open 1Password, go to Settings > Advanced > Start Export and choose LocalVault. Review the selection and sync the same vault with this Mac. You can also import a CXF file below."),
        )));
        if let Some(report) = &self.report {
            return card.child(self.report_box(tr("Import complete").into(), report, None, cx));
        }
        if self.loading {
            return card.child(self.loading_box());
        }
        let Some(found) = self.preview.as_ref().filter(|_| !self.file_path.is_empty()) else {
            return card.child(self.dropzone(
                tr("Choose or drop a CXF file"),
                tr("LocalVault reads this file on your Mac."),
                cx,
            ));
        };
        let total = count(found, "total_items");
        let label = if self.importing {
            tr("Importing…").to_string()
        } else {
            let passkeys = count(found, "passkeys_count");
            format!("{} ({})", tr("Import"), if passkeys > 0 { passkeys } else { total })
        };
        card.child(self.file_head(found, cx))
            .child(self.vault_select(cx))
            .child(self.delete_option(tr("Delete the unencrypted file after a complete import"), cx))
            .child(self.run_row(
                label,
                total,
                |this, window, cx| {
                    this.start_over(false, window, cx);
                    this.format = Format::Cxf;
                },
                cx,
            ))
    }

    fn csv_guide(&self, cx: &mut Context<Self>) -> Div {
        let mut guide = Self::guide_box();
        match self.source {
            Source::Chrome => {
                let (id, name, url) = CHROMIUM_VARIANTS[self.variant];
                let mut pills = div().flex().flex_wrap().gap(px(6.));
                for (index, (_, label, _)) in CHROMIUM_VARIANTS.into_iter().enumerate() {
                    let active = index == self.variant;
                    pills = pills.child(
                        div()
                            .id(("import-variant", index))
                            .h(px(26.))
                            .px(px(10.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .border_1()
                            .map(|pill| {
                                if active {
                                    pill.border_color(rgb(accent_color())).bg(rgba_hex(accent_color(), 0.1)).text_color(rgb(accent_color()))
                                } else {
                                    pill.border_color(neutral_tint(BORDER_ALPHA)).bg(rgb(surface_color())).text_color(rgb(secondary_color()))
                                }
                            })
                            .child(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.variant = index;
                                this.url_hint.clear();
                                cx.notify();
                            })),
                    );
                }
                guide = guide.child(pills).child(Self::guide_head(
                    Self::guide(
                        format!("Importer depuis {name} (2 étapes)"),
                        if id == "chrome" && cfg!(target_os = "macos") {
                            format!("Dans les paramètres du Gestionnaire de mots de passe, choisissez « Exporter les mots de passe » puis « Télécharger le fichier ». Enregistrez-le dans Téléchargements. Si les paramètres ne s’ouvrent pas, saisissez {url} dans Chrome.")
                        } else {
                            format!("Ouvrez {name}, puis collez {url} dans la barre d’adresse. Exportez vos mots de passe dans Téléchargements.")
                        },
                    ),
                    button("open-browser", format!("Ouvrir {name}"), ButtonTone::Primary, true).on_click(cx.listener(move |this, _, window, cx| {
                        this.open_source(id, url, format!("Adresse copiée ({url}) : collez-la avec ⌘L puis ⌘V."), window, cx)
                    })),
                ));
            }
            Source::Apple => {
                guide = guide.child(Self::guide_head(
                    Self::guide(
                        "Importer depuis Safari et Mots de passe Apple (2 étapes)",
                        "Dans Mots de passe, choisissez Fichier › Exporter tous les mots de passe vers un fichier. Confirmez puis enregistrez le CSV dans Téléchargements. Revenez ici pour vérifier l’aperçu.",
                    ),
                    button("open-browser", "Ouvrir Mots de passe Apple", ButtonTone::Primary, true).on_click(cx.listener(|this, _, window, cx| {
                        this.open_source("apple", "", "Mots de passe Apple ouvert : menu Fichier > Exporter.".into(), window, cx)
                    })),
                ));
            }
            Source::Firefox => {
                guide = guide.child(Self::guide_head(
                    Self::guide(
                        "Importer depuis Firefox (2 étapes)",
                        "1. Cliquez sur « Ouvrir Firefox » puis collez about:logins dans la barre d'adresse (⌘L, ⌘V, Entrée). 2. Menu « … » en haut à droite > « Exporter les identifiants… » > enregistrez dans Téléchargements.",
                    ),
                    button("open-browser", "Ouvrir Firefox", ButtonTone::Primary, true).on_click(cx.listener(|this, _, window, cx| {
                        this.open_source("firefox", "about:logins", "about:logins copié : collez-le dans Firefox avec ⌘L puis ⌘V.".into(), window, cx)
                    })),
                ));
            }
            _ => {
                guide = guide.child(Self::guide(
                    "Bitwarden, Proton Pass, KeePassXC, Dashlane, LastPass, NordPass…",
                    "Exportez vos mots de passe au format CSV (ou archive ZIP) dans Téléchargements : LocalVault reconnaît automatiquement la source, récupère vos codes 2FA, dossiers et favoris, et dédoublonne à la volée.",
                ));
            }
        }
        guide.when(!self.url_hint.is_empty(), |guide| {
            guide.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(12.5))
                    .child("Adresse copiée dans le presse-papiers :")
                    .child(div().px(px(6.)).rounded(px(5.)).bg(neutral_tint(0.06)).font_family(FONT_MONO).text_size(px(12.)).child(self.url_hint.clone())),
            )
        })
    }

    fn csv_part(&self, cx: &mut Context<Self>) -> Div {
        let mut card = div().flex().flex_col().gap(px(13.)).child(self.csv_guide(cx));
        if let Some(report) = &self.report {
            let label = report["source_label"].as_str().filter(|label| !label.is_empty());
            let title = format!("Import terminé{}", label.map(|label| format!(" ({label})")).unwrap_or_default());
            return card.child(self.report_box(title, report, Some(("Importer une autre source", true)), cx));
        }
        if self.loading {
            return card.child(self.loading_box());
        }
        if let Some(found) = &self.preview {
            let total = count(found, "total_items");
            card = card.child(self.file_head(found, cx));
            let samples = names(found, "sample_titles");
            if !samples.is_empty() {
                let mut row = div().flex().flex_wrap().items_center().gap(px(6.)).child(note("Aperçu :"));
                for title in &samples {
                    row = row.child(div().px(px(8.)).py(px(2.)).rounded_full().bg(rgb(subtle_color())).text_size(px(12.)).child(title.clone()));
                }
                if total > samples.len() as u64 {
                    row = row.child(note(format!("+{} autres", total - samples.len() as u64)));
                }
                card = card.child(row);
            }
            let label = if self.importing { "Import et chiffrement en cours…".to_string() } else { format!("Importer {total} élément(s)") };
            return card
                .child(field_label("Coffre de destination"))
                .child(self.vault_select(cx))
                .child(self.delete_option("Supprimer automatiquement le fichier en clair après l'import (recommandé)", cx))
                .child(self.run_row(
                    label,
                    total,
                    |this, _, cx| {
                        this.file_path.clear();
                        this.preview = None;
                        this.error = None;
                        cx.notify();
                    },
                    cx,
                ));
        }
        card = card
            .child(self.dropzone(
                "Déposer votre fichier d'export ici ou cliquer pour choisir",
                "Formats acceptés : .csv, .1pux, .cxf, .json, .zip · Surveillance automatique de Téléchargements active.",
                cx,
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(12.5))
                    .text_color(rgb(secondary_color()))
                    .child(div().size(px(8.)).flex_none().rounded_full().bg(rgb(0x34c759)))
                    .child(div().flex_1().min_w_0().child("Détection automatique active dans Téléchargements : dès que le navigateur enregistre le fichier, il apparaît ici.")),
            )
            .child(actions_row().child(
                button(
                    "import-paste-toggle",
                    if self.paste_open { "Masquer le collage manuel CSV" } else { "Ou coller un texte CSV manuellement…" },
                    ButtonTone::Secondary,
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.paste_open = !this.paste_open;
                    cx.notify();
                })),
            ));
        if self.paste_open {
            card = card
                .child(field_label("Coffre de destination"))
                .child(self.vault_select(cx))
                .child(area_box(&self.csv, true))
                .child(actions_row().child(
                    button("import-paste-run", if self.importing { "Import en cours…" } else { "Importer ce texte CSV" }, ButtonTone::Primary, false)
                        .when(self.importing, |run| run.opacity(0.5))
                        .on_click(cx.listener(|this, _, window, cx| this.import_pasted(window, cx))),
                ));
        }
        card
    }

    /// The export the look at Downloads found, offered above everything else.
    fn detected_banner(&self, cx: &mut Context<Self>) -> Option<Div> {
        let file = self.detected.iter().find(|file| file["path"].as_str().is_some_and(|path| !self.dismissed.iter().any(|gone| gone == path)))?;
        if !self.waits_for_a_file() {
            return None;
        }
        let path = file["path"].as_str()?.to_string();
        let name = file["name"].as_str().filter(|name| !name.is_empty()).unwrap_or(file_base_name(&path)).to_string();
        let dismissed = path.clone();
        Some(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .p(px(12.))
                .rounded(px(10.))
                .border_1()
                .border_color(rgba_hex(accent_color(), 0.35))
                .bg(rgba_hex(accent_color(), 0.06))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(div().text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(accent_color())).child("Fichier détecté dans Téléchargements"))
                        .child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(name))
                        .child(note(detected_meta(file))),
                )
                .child(
                    actions_row()
                        .flex_none()
                        .child(
                            button("detected-use", "Importer ce fichier", ButtonTone::Primary, true)
                                .on_click(cx.listener(move |this, _, window, cx| this.use_file(path.clone(), window, cx))),
                        )
                        .child(button("detected-dismiss", "Ignorer", ButtonTone::Secondary, true).on_click(cx.listener(move |this, _, _, cx| {
                            this.dismissed.push(dismissed.clone());
                            cx.notify();
                        }))),
                ),
        )
    }
}

impl Render for ImportPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut grid = div().flex().flex_col().gap(px(8.));
        for (row_index, sources) in SOURCES.chunks(3).enumerate() {
            let mut row = div().flex().gap(px(8.));
            for (column, (source, label, detail)) in sources.iter().copied().enumerate() {
                let active = self.source == source;
                row = row.child(
                    div()
                        .id(("import-source", row_index * 3 + column))
                        .flex_1().min_w_0().flex().items_center().gap(px(10.))
                        .py(px(11.)).px(px(12.)).rounded(px(13.)).border_1()
                        .cursor_pointer().bg(rgb(surface_color()))
                        .map(|card| {
                            if active {
                                card.bg(rgba_hex(accent_color(), 0.075)).border_color(rgb(accent_color()))
                            } else {
                                card.border_color(neutral_tint(BORDER_ALPHA)).hover(|style| style.border_color(rgba_hex(accent_color(), 0.48)))
                            }
                        })
                        .child(source.logo(34.))
                        .child(div().min_w_0().flex_1().flex().flex_col().gap(px(1.))
                            .child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).child(crate::language::tr(label)))
                            .child(div().text_size(px(11.5)).text_color(rgb(secondary_color())).child(crate::language::tr(detail))))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if !this.importing && !this.loading {
                                this.begin(source, window, cx);
                            }
                        })),
                );
            }
            grid = grid.child(row);
        }
        let part = if self.source == Source::Authenticator { self.authenticator(cx) } else { match self.format {
            Format::OnePux => self.one_pux(cx),
            Format::Cxf => self.cxf(cx),
            Format::Csv => self.csv_part(cx),
        } };
        let card = section_card()
            .when(self.source != Source::Authenticator, |card| card.children(self.detected_banner(cx)))
            .child(part)
            .when_some(self.error.clone(), |card, message| card.child(problem(message)));
        let content = div()
            .child(page_header(
                crate::language::tr("Importer mes mots de passe"),
                crate::language::tr("Vérifiez l’aperçu avant de confirmer. Les fichiers exportés peuvent être lisibles en clair. Supprimez-les après l’import."),
                button("page-close", crate::language::tr("Close"), ButtonTone::Secondary, true).on_click(cx.listener(|_, _, _, cx| cx.emit(ImportEvent::Close))),
            ))
            .child(grid)
            .child(card);
        page("import-page", &self.focus, false, content)
            .on_action(cx.listener(|_, _: &Escape, _, cx| cx.emit(ImportEvent::Close)))
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.emit(ImportEvent::Close);
                }
            }))
            // A file dropped anywhere on the page is read like one chosen in the panel.
            .on_drop(cx.listener(|this, dropped: &ExternalPaths, window, cx| {
                if let Some(path) = dropped.paths().first()
                    && !this.importing
                {
                    if this.source == Source::Authenticator { this.read_qr(path.to_owned(), window, cx) }
                    else { this.use_file(path.display().to_string(), window, cx) }
                }
            }))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{tr, FileKind, Format, detected_meta, file_base_name, file_kind, import_toast, one_pux_vaults, preview_meta, report_summary, source_note};

    #[test]
    fn passkey_diagnostics_distinguish_replays_from_missing_keys() {
        let report = json!({"passkeys_count":26, "passkeys_imported":2, "passkey_dates_repaired":1,
            "passkeys_skipped":5, "passkeys_repeated":2, "passkeys_deferred":18,
            "passkeys_unmatched":14, "passkeys_vault_deferred":4});
        let summary = report_summary(Format::Cxf, &report);
        for (label, n) in [("Passkeys received",26), ("Already saved",3), ("Passkeys not imported",18),
            ("Creation dates corrected",1), ("No unique editable login",14), ("Destination unavailable",4)] {
            assert!(summary.contains(&format!("{} {n}", tr(label))));
        }
        assert!(matches!(source_note(Format::Cxf, &report, true), Some((_, false))));
    }

    #[test]
    fn a_file_is_read_the_way_its_name_says() {
        assert_eq!(file_kind("/Users/camille/Downloads/Export.1PUX"), Some(FileKind::Known(Format::OnePux)));
        assert_eq!(file_kind("passkeys.cxf"), Some(FileKind::Known(Format::Cxf)));
        assert_eq!(file_kind("passkeys.json"), Some(FileKind::Known(Format::Cxf)));
        assert_eq!(file_kind("Mots de passe.zip"), Some(FileKind::Archive));
        assert_eq!(file_kind("Chrome Passwords.csv"), Some(FileKind::Known(Format::Csv)));
        assert_eq!(file_kind("notes.txt"), None);
        assert_eq!(file_base_name("/Users/camille/Downloads/Chrome Passwords.csv"), "Chrome Passwords.csv");
        assert_eq!(file_base_name("C:\\Users\\camille\\export.csv"), "export.csv");
        assert_eq!(file_base_name("export.csv"), "export.csv");
    }

    #[test]
    fn a_preview_tells_where_the_file_comes_from_and_what_it_holds() {
        let csv = json!({ "source_label": "Google Chrome", "total_items": 42, "with_totp": 3, "favorites_count": 0 });
        assert_eq!(preview_meta(Format::Csv, &csv), "Source : Google Chrome · 42 élément(s) · 3 code(s) 2FA");
        assert_eq!(detected_meta(&json!({ "total_items": 7, "passkeys_count": 2 })), "Export détecté · 7 élément(s) · 2 passkey(s)");
        let pux = json!({ "account_name": "Camille Martin", "total_items": 120, "attachments_count": 4 });
        assert_eq!(preview_meta(Format::OnePux, &pux), "Compte 1Password : Camille Martin · 120 élément(s) · 4 pièce(s) jointe(s)");
        assert_eq!(preview_meta(Format::Cxf, &json!({ "passkeys_count": 5, "total_items": 9 })), "5 passkey(s) · 9 élément(s)");
    }

    #[test]
    fn the_vaults_of_a_1password_export_merge_match_or_are_created() {
        let found = json!({ "vaults": [
            { "name": "Private", "vault_type": "P", "active_count": 80, "archived_count": 2 },
            { "name": "Famille", "vault_type": "U", "active_count": 12, "archived_count": 0 },
            { "name": "Association", "vault_type": "U", "active_count": 5, "archived_count": 0 },
            { "name": "Vide", "vault_type": "U", "active_count": 0, "archived_count": 0 },
        ]});
        let vaults = one_pux_vaults(&found, &["Personnel".to_string(), " famille ".to_string()]);
        assert_eq!(
            vaults,
            [
                ("Private".to_string(), "Fusionné dans Personnel", false, "80 actif(s) · 2 archivé(s)".to_string()),
                ("Famille".to_string(), "Coffre existant", false, "12 élément(s)".to_string()),
                ("Association".to_string(), "Nouveau coffre", true, "5 élément(s)".to_string()),
            ]
        );
    }

    #[test]
    fn a_report_counts_what_changed_and_says_what_became_of_the_file() {
        let report = json!({ "imported": 30, "items_updated": 4, "items_skipped": 8, "with_totp": 3, "source_deleted": true });
        assert_eq!(report_summary(Format::Csv, &report), "30 nouveau(x) élément(s) · 4 fiche(s) complétée(s) · 8 doublon(s) ignoré(s) · 3 code(s) 2FA");
        assert_eq!(import_toast(Format::Csv, false, &report), "30 importé(s) · 4 complété(s).");
        assert_eq!(source_note(Format::Csv, &report, true), Some(("Le fichier d'export en clair a été supprimé du disque.".to_string(), true)));

        let nothing = json!({});
        assert_eq!(report_summary(Format::Csv, &nothing), "Tout était déjà à jour dans ce coffre.");
        assert_eq!(report_summary(Format::Cxf, &nothing), "Aucune nouvelle passkey à importer.");
        assert_eq!(import_toast(Format::Csv, false, &nothing), "0 importé(s).");
        // A pasted text leaves no file behind to warn about.
        assert_eq!(source_note(Format::Csv, &nothing, false), None);
        assert!(source_note(Format::Csv, &nothing, true).is_some_and(|(_, good)| !good));
        assert_eq!(source_note(Format::Cxf, &nothing, true), None);

        let pux = json!({ "imported": 2, "vaults_created": ["Famille", "Association"], "delete_error": "accès refusé", "items_skipped": 1 });
        assert_eq!(
            report_summary(Format::OnePux, &pux),
            "2 nouveau(x) élément(s) · 1 doublon(s) ignoré(s) · 2 coffre(s) créé(s) : Famille, Association"
        );
        assert_eq!(import_toast(Format::OnePux, true, &pux), "0 fiche(s) complétée(s) · 1 déjà à jour.");
        assert!(source_note(Format::OnePux, &pux, true).unwrap().0.contains("(accès refusé)"));
    }
}

#[cfg(test)]
mod rights_tests {
    #[test]
    fn only_a_known_write_role_can_be_a_destination() {
        let blocked = super::vaults_of(&serde_json::json!([{"role":"admin","access":{"desktop":false}}]));
        assert!(!super::can_import(&blocked[0]));
        for (role, allowed) in [("admin", true), ("manager", true), ("owner", true), ("editor", true),
            ("readonly", false), ("autofill", false), ("", false)] {
            let vaults = super::vaults_of(&serde_json::json!([{"role":role}]));
            assert_eq!(super::can_import(&vaults[0]), allowed);
        }
    }
}
