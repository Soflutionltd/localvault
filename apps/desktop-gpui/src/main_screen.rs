//! The main screen once the vault is open: the sidebar, the list of entries and the detail of the
//! selected one. Every size and colour is copied from the web build's `drawApp()` and `app.css`.
//! This first step reads the vault and copies values; it writes nothing to it.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use chrono::{Datelike, Local, TimeZone};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use include_dir::{Dir, include_dir};
use uuid::Uuid;
use vault_core::{Item, ItemKind, Store, VaultKind, totp_now};
use zeroize::Zeroizing;

use crate::editor::{EditorEvent, EditorVault, ItemEditor, ItemPicker, PickerEvent};
use crate::ui::{
    ACCENT, ACCENT_HOVER, ACTIVE_ALPHA, AMBER, BG_DETAIL, BG_SURFACE, BG_SURFACE_SUBTLE, BG_WINDOW,
    BORDER_ALPHA, BORDER_STRONG_ALPHA, ButtonTone, DANGER, FONT_MONO, FONT_SANS, HOVER_ALPHA, INK,
    INK_SECONDARY, INK_TERTIARY, SLATE, black, icon, icon_button, paths, rgba_hex, ring, shadow,
    small_button, tracked,
};

static VAULT_ICONS: Dir<'_> = include_dir!("$CARGO_MANIFEST_DIR/../desktop/ui/icons/fluent");

actions!(localvault, [LockVault]);

/// The pilot shows one account; the shipped app reads its name from the settings.
const ACCOUNT_NAME: &str = "Démonstration";
const CLIPBOARD_CLEAR_SECONDS: u64 = 90;
const TRASH_DAYS: u64 = 30;
const MASK: &str = "••••••••••••";

pub enum MainEvent {
    Lock,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Nav {
    All,
    Favorites,
    Vault(Uuid),
    Archived,
    Trash,
}

struct VaultRow {
    id: Uuid,
    name: SharedString,
    icon: Option<Arc<Image>>,
    personal: bool,
    shared: bool,
}

struct ItemRow {
    id: Uuid,
    vault_id: Uuid,
    kind: ItemKind,
    title: String,
    username: String,
    first_url: String,
    search_text: String,
    favorite: bool,
    archived: bool,
    deleted: bool,
    deleted_at: Option<u64>,
    updated_at: u64,
    has_totp: bool,
}

/// The window shown over the main screen to add or change an entry.
enum Modal {
    Picker(Entity<ItemPicker>),
    Editor(Entity<ItemEditor>),
}

/// An opened vault and what its lists show. Only that is kept in memory; the secrets of an
/// entry are read when it is selected.
pub struct Snapshot {
    store: Store,
    vaults: Vec<VaultRow>,
    items: Vec<ItemRow>,
}

impl Snapshot {
    pub fn read(store: Store) -> Result<Self, String> {
        let unreadable = |err: vault_core::Error| format!("Coffre illisible : {err}");
        let shared = store.vaults_shared_with_others().map_err(unreadable)?;
        let vaults = store
            .member_vaults()
            .map_err(unreadable)?
            .into_iter()
            .map(|vault| {
                let personal = vault.kind == VaultKind::Personal;
                VaultRow {
                    id: vault.id,
                    icon: vault_icon(&vault.icon, vault.id, personal),
                    name: vault.name.into(),
                    personal,
                    shared: shared.contains(&vault.id),
                }
            })
            .collect();
        Ok(Self { vaults, items: read_items(&store)?, store })
    }
}

/// Every entry the lists can show: the current ones, the archive and the bin.
fn read_items(store: &Store) -> Result<Vec<ItemRow>, String> {
    let unreadable = |err: vault_core::Error| format!("Coffre illisible : {err}");
    let mut items = store.list_all_items().map_err(unreadable)?;
    items.extend(store.list_archived_items().map_err(unreadable)?);
    items.extend(store.list_deleted_items().map_err(unreadable)?);
    Ok(items.into_iter().map(item_row).collect())
}

pub struct MainScreen {
    store: Store,
    vaults: Vec<VaultRow>,
    items: Vec<ItemRow>,
    nav: Nav,
    selected: Option<Uuid>,
    detail: Option<Item>,
    revealed: HashSet<SharedString>,
    search: Entity<InputState>,
    focus: FocusHandle,
    empty_art: Arc<Image>,
    toast: Option<SharedString>,
    toast_generation: u64,
    modal: Option<Modal>,
    _modal: Option<Subscription>,
    _subscription: Subscription,
}

impl EventEmitter<MainEvent> for MainScreen {}

impl MainScreen {
    pub fn new(snapshot: Snapshot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(format!("Rechercher dans {ACCOUNT_NAME}"))
        });
        let subscription = cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify());
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        // The one-time codes and their countdown move every second.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let alive = this.update(cx, |this, cx| {
                    if this.detail.as_ref().is_some_and(|item| item.totp_uri.is_some()) {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            store: snapshot.store,
            vaults: snapshot.vaults,
            items: snapshot.items,
            nav: Nav::All,
            selected: None,
            detail: None,
            revealed: HashSet::new(),
            search,
            focus,
            empty_art: Arc::new(Image::from_bytes(
                ImageFormat::Svg,
                include_bytes!("../assets/empty-vault.svg").to_vec(),
            )),
            toast: None,
            toast_generation: 0,
            modal: None,
            _modal: None,
            _subscription: subscription,
        }
    }

    /// A click in the sidebar: it ends the search, and a vault, the archive or the bin also
    /// close the entry that was open, as the web build does.
    fn select_nav(&mut self, nav: Nav, window: &mut Window, cx: &mut Context<Self>) {
        self.nav = nav;
        self.search.update(cx, |state, cx| state.set_value("", window, cx));
        if matches!(nav, Nav::Vault(_) | Nav::Archived | Nav::Trash) {
            self.selected = None;
            self.detail = None;
            self.revealed.clear();
        }
        cx.notify();
    }

    fn select_item(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.revealed.clear();
        match self.store.get_item_any(id) {
            Ok(item) => {
                self.selected = Some(id);
                self.detail = Some(item);
                cx.notify();
            }
            Err(err) => {
                self.selected = None;
                self.detail = None;
                self.show_toast(format!("Élément illisible : {err}").into(), cx);
            }
        }
    }

    // ---- Changes to the vault -------------------------------------------------------------

    /// Reads the lists and the open entry again after a change.
    fn reload(&mut self, cx: &mut Context<Self>) {
        match read_items(&self.store) {
            Ok(items) => self.items = items,
            Err(message) => self.show_toast(message.into(), cx),
        }
        self.detail = self.selected.and_then(|id| self.store.get_item_any(id).ok());
        if self.detail.is_none() {
            self.selected = None;
        }
        cx.notify();
    }

    fn close_entry(&mut self) {
        self.selected = None;
        self.detail = None;
        self.revealed.clear();
    }

    fn refused(&mut self, err: vault_core::Error, cx: &mut Context<Self>) {
        self.show_toast(format!("Action impossible : {err}").into(), cx);
    }

    fn toggle_favorite(&mut self, id: Uuid, favorite: bool, cx: &mut Context<Self>) {
        match self.store.set_favorite(id, favorite) {
            Ok(_) => self.reload(cx),
            Err(err) => self.refused(err, cx),
        }
    }

    fn set_archived(&mut self, id: Uuid, archived: bool, cx: &mut Context<Self>) {
        match self.store.archive_item(id, archived) {
            Ok(_) => {
                if archived {
                    self.close_entry();
                    self.show_toast("Élément archivé.".into(), cx);
                } else {
                    self.nav = Nav::All;
                    self.show_toast("Élément désarchivé.".into(), cx);
                }
                self.reload(cx);
            }
            Err(err) => self.refused(err, cx),
        }
    }

    fn move_to_trash(&mut self, id: Uuid, cx: &mut Context<Self>) {
        match self.store.delete_item(id) {
            Ok(()) => {
                self.close_entry();
                self.show_toast("Déplacé vers Récemment supprimé.".into(), cx);
                self.reload(cx);
            }
            Err(err) => self.refused(err, cx),
        }
    }

    fn restore(&mut self, id: Uuid, cx: &mut Context<Self>) {
        match self.store.restore_item(id) {
            Ok(_) => {
                self.nav = Nav::All;
                self.show_toast("Élément restauré.".into(), cx);
                self.reload(cx);
            }
            Err(err) => self.refused(err, cx),
        }
    }

    fn purge(&mut self, id: Uuid, cx: &mut Context<Self>) {
        match self.store.purge_item(id) {
            Ok(()) => {
                self.close_entry();
                self.show_toast("Élément détruit définitivement.".into(), cx);
                self.reload(cx);
            }
            Err(err) => self.refused(err, cx),
        }
    }

    // ---- Adding and changing an entry -----------------------------------------------------

    fn close_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.modal = None;
        self._modal = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn open_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picker = cx.new(|cx| ItemPicker::new(window, cx));
        self._modal = Some(cx.subscribe_in(&picker, window, |this, _, event: &PickerEvent, window, cx| {
            match event {
                PickerEvent::Choose(kind) => this.open_editor(*kind, None, window, cx),
                PickerEvent::Close => this.close_modal(window, cx),
            }
        }));
        self.modal = Some(Modal::Picker(picker));
        cx.notify();
    }

    /// A new entry goes to the personal vault unless another is chosen in the editor; an entry
    /// that exists stays in its vault.
    fn open_editor(&mut self, kind: ItemKind, existing: Option<Item>, window: &mut Window, cx: &mut Context<Self>) {
        let vaults: Vec<EditorVault> = self
            .vaults
            .iter()
            .map(|vault| EditorVault {
                id: vault.id,
                name: vault.name.clone(),
                icon: vault.icon.clone(),
                personal: vault.personal,
            })
            .collect();
        let Some(home) = self.vaults.iter().find(|vault| vault.personal).or(self.vaults.first()).map(|vault| vault.id) else {
            self.show_toast("Aucun coffre où enregistrer.".into(), cx);
            return;
        };
        let editor = cx.new(|cx| ItemEditor::new(kind, existing.as_ref(), vaults, home, window, cx));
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
        match self.store.put_item(request.vault_id, request.draft) {
            Ok(saved) => {
                self.close_modal(window, cx);
                self.selected = Some(saved.id);
                self.revealed.clear();
                self.reload(cx);
                let done = if request.is_edit { "Élément mis à jour." } else { "Élément enregistré." };
                self.show_toast(done.into(), cx);
            }
            Err(err) => editor.update(cx, |editor, cx| editor.fail(err.to_string(), cx)),
        }
    }

    fn toggle_reveal(&mut self, row: SharedString, cx: &mut Context<Self>) {
        if !self.revealed.remove(&row) {
            self.revealed.insert(row);
        }
        cx.notify();
    }

    /// Copies a value, says so, and empties the clipboard later if it still holds that value.
    fn copy(&mut self, label: &str, value: Zeroizing<String>, cx: &mut Context<Self>) {
        if let Err(message) = copy_concealed(&value, cx) {
            self.show_toast(message.into(), cx);
            return;
        }
        self.show_toast(
            format!("{label} copié · effacé dans {CLIPBOARD_CLEAR_SECONDS} s.").into(),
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

    /// The entries of the current view, in the order of the list (most recently changed first).
    fn visible_items(&self, cx: &App) -> Vec<&ItemRow> {
        let query = fold(self.search.read(cx).value().as_ref());
        let mut rows: Vec<&ItemRow> = self
            .items
            .iter()
            .filter(|item| {
                if !query.is_empty() && !item.search_text.contains(&query) {
                    return false;
                }
                // A search looks through every vault, except from the archive and from the bin,
                // where it stays in that list.
                let scope = match self.nav {
                    Nav::Archived | Nav::Trash => self.nav,
                    _ if !query.is_empty() => Nav::All,
                    other => other,
                };
                match scope {
                    Nav::All => !item.archived && !item.deleted,
                    Nav::Favorites => item.favorite && !item.archived && !item.deleted,
                    Nav::Vault(vault) => {
                        item.vault_id == vault && !item.archived && !item.deleted
                    }
                    Nav::Archived => item.archived && !item.deleted,
                    Nav::Trash => item.deleted,
                }
            })
            .collect();
        rows.sort_by(|a, b| {
            b.updated_at
                .cmp(&a.updated_at)
                .then_with(|| fold(&a.title).cmp(&fold(&b.title)))
        });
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
            .text_color(rgb(INK))
            .map(|row| {
                if active {
                    row.bg(black(ACTIVE_ALPHA))
                } else {
                    row.hover(|style| style.bg(black(HOVER_ALPHA)))
                }
            })
            .child(div().size(px(20.)).flex_none().flex().items_center().justify_center().child(leading))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .on_click(cx.listener(move |this, _, window, cx| this.select_nav(nav, window, cx)))
    }

    fn nav_count(count: usize) -> Div {
        div()
            .flex_none()
            .text_size(px(11.5))
            .text_color(rgb(INK_TERTIARY))
            .child(count.to_string())
    }

    fn sidebar(&self, searching: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let is = |nav: Nav| !searching && self.nav == nav;
        let all = self.count(|_| true);
        let favorites = self.count(|item| item.favorite);

        let account = div()
            .id("account")
            .h(px(42.))
            .px(px(9.))
            .rounded(px(10.))
            .flex()
            .items_center()
            .justify_between()
            .hover(|style| style.bg(black(HOVER_ALPHA)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .min_w_0()
                    .child(
                        div()
                            .size(px(28.))
                            .flex_none()
                            .rounded(px(8.))
                            .bg(linear_gradient(
                                155.,
                                linear_color_stop(rgb(0x2563eb), 0.),
                                linear_color_stop(rgb(0x3b82f6), 1.),
                            ))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(11.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(0xffffff))
                            .child(tracked(&initials(ACCOUNT_NAME), 0.22)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(ACCOUNT_NAME),
                    ),
            )
            .child(icon(paths::CHEVRON_DOWN, 14., INK));

        let top = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                self.nav_item(
                    "nav-all",
                    icon(paths::GRID, 15., ACCENT).into_any_element(),
                    "Tous les éléments".into(),
                    is(Nav::All),
                    Nav::All,
                    cx,
                )
                .child(Self::nav_count(all)),
            )
            .child(
                self.nav_item(
                    "nav-favorites",
                    icon(paths::STAR, 15., AMBER).into_any_element(),
                    "Favoris".into(),
                    is(Nav::Favorites),
                    Nav::Favorites,
                    cx,
                )
                .child(Self::nav_count(favorites)),
            );

        let mut vaults = div().flex().flex_col().gap(px(2.)).child(
            div()
                .h(px(34.))
                .pb(px(4.))
                .px(px(8.))
                .flex()
                .items_center()
                .justify_between()
                .child(section_heading("COFFRES"))
                .child(icon_button("add-vault", paths::PLUS, 14., INK_SECONDARY)),
        );
        for vault in &self.vaults {
            let leading = match &vault.icon {
                Some(image) => img(image.clone()).size(px(20.)).flex_none().into_any_element(),
                None => icon(paths::LOCK, 15., INK_SECONDARY).into_any_element(),
            };
            let mut row = self.nav_item(
                ("vault", vault.id.as_u128() as usize),
                leading,
                vault.name.clone(),
                is(Nav::Vault(vault.id)),
                Nav::Vault(vault.id),
                cx,
            );
            if vault.shared {
                row = row.child(icon(paths::USERS, 13., INK_TERTIARY));
            }
            // The web build keeps 26 px at the right of every vault but Personal for the
            // "share" button that appears under the pointer.
            vaults = vaults.child(
                div()
                    .flex()
                    .items_center()
                    .child(row.flex_1().min_w_0())
                    .when(!vault.personal, |line| line.child(div().w(px(26.)).flex_none())),
            );
        }

        let tags = div()
            .id("tags-toggle")
            .pt(px(2.))
            .pb(px(4.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(5.))
            .child(icon(paths::CHEVRON_RIGHT, 12., INK_TERTIARY))
            .child(section_heading("TAGS"));

        let bottom = div()
            .mt(px(6.))
            .pt(px(10.))
            .border_t_1()
            .border_color(black(BORDER_ALPHA))
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(self.nav_item(
                "nav-archived",
                icon(paths::ARCHIVE, 15., SLATE).into_any_element(),
                "Archivé".into(),
                is(Nav::Archived),
                Nav::Archived,
                cx,
            ))
            .child(self.nav_item(
                "nav-trash",
                icon(paths::MINUS_CIRCLE, 15., SLATE).into_any_element(),
                "Récemment supprimé".into(),
                is(Nav::Trash),
                Nav::Trash,
                cx,
            ));

        div()
            .w(px(232.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(rgba_hex(0xefeff3, 0.86))
            .border_r_1()
            .border_color(black(BORDER_ALPHA))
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
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pt(px(6.))
                    .px(px(10.))
                    .pb(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(top)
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
                    .border_color(black(BORDER_ALPHA))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(INK_TERTIARY))
                            .child("Actif jusqu'au verrouillage"),
                    )
                    .child(icon_button("settings", paths::SETTINGS, 15., INK_SECONDARY)),
            )
    }

    // ---- Top bar ---------------------------------------------------------------------------

    fn topbar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.search.focus_handle(cx).is_focused(window);
        let mut field = div()
            .relative()
            .w_full()
            .h(px(32.))
            .rounded(px(9.))
            .border_1()
            .border_color(if focused { rgb(ACCENT).into() } else { black(BORDER_STRONG_ALPHA) })
            .bg(rgb(if focused { BG_SURFACE } else { BG_SURFACE_SUBTLE }))
            .flex()
            .items_center()
            // The field's own text starts 10 px in: with it, the text begins 33 px from the edge.
            .pl(px(22.))
            .text_size(px(13.))
            .text_color(rgb(INK))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .absolute()
                    .left(px(10.))
                    .top(px(8.))
                    .child(icon(paths::SEARCH, 14., INK_TERTIARY)),
            )
            .child(Input::new(&self.search).appearance(false).w_full());
        if focused {
            field = field.shadow(vec![BoxShadow {
                color: rgba_hex(ACCENT, 0.18),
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
            .bg(rgb(BG_SURFACE))
            .border_b_1()
            .border_color(black(BORDER_ALPHA))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
            .child(
                div()
                    .flex_1()
                    .flex()
                    .justify_center()
                    .child(div().w_full().max_w(px(440.)).child(field)),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .id("bell")
                            .size(px(34.))
                            .rounded(px(9.))
                            .border_1()
                            .border_color(black(BORDER_ALPHA))
                            .bg(rgb(BG_SURFACE))
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|style| style.bg(rgb(0xf3f3f3)))
                            .child(icon(paths::BELL, 16., INK_SECONDARY)),
                    )
                    .child(
                        div()
                            .id("new-item")
                            .h(px(34.))
                            .px(px(13.))
                            .gap(px(6.))
                            .rounded(px(10.))
                            .bg(rgb(ACCENT))
                            .shadow(shadow(1., 2., 0.12))
                            .flex()
                            .items_center()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(0xffffff))
                            .hover(|style| style.bg(rgb(ACCENT_HOVER)))
                            .child(icon(paths::PLUS, 14., 0xffffff))
                            .child("Nouvel élément")
                            .on_click(cx.listener(|this, _, window, cx| this.open_picker(window, cx))),
                    ),
            )
    }

    // ---- List ------------------------------------------------------------------------------

    fn items_column(&self, searching: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.visible_items(cx);
        let bar = div()
            .h(px(47.))
            .flex_none()
            .px(px(10.))
            .flex()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(black(BORDER_ALPHA))
            .child(
                div()
                    .id("categories")
                    .h(px(30.))
                    .px(px(8.))
                    .gap(px(7.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .hover(|style| style.bg(black(HOVER_ALPHA)))
                    .child(
                        div()
                            .size(px(20.))
                            .rounded(px(6.))
                            .bg(rgb(BG_SURFACE_SUBTLE))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(paths::GRID, 13., INK)),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Toutes les catégories"),
                    )
                    .child(icon(paths::CHEVRON_DOWN, 13., INK)),
            )
            .child(
                div()
                    .flex()
                    .gap(px(2.))
                    .child(icon_button("filter", paths::FILTER_LIST, 15., INK_SECONDARY))
                    .child(icon_button("sort", paths::SORT, 15., INK_SECONDARY)),
            );

        let mut list = div()
            .id("items-list")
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
                    .text_color(rgb(INK_SECONDARY))
                    .child(if searching {
                        "Aucun résultat."
                    } else {
                        match self.nav {
                            Nav::Favorites => "Aucun favori pour le moment.",
                            Nav::Archived => "Aucun élément archivé.",
                            Nav::Trash => "Aucun élément récemment supprimé.",
                            Nav::All | Nav::Vault(_) => "Aucun élément ici.",
                        }
                    }),
            );
        }
        let mut last_month = None;
        for row in rows {
            if !searching {
                let month = month_bucket(row.updated_at);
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
                            .text_color(rgb(INK))
                            .child(tracked(&month, 0.55)),
                    );
                    last_month = Some(month);
                }
            }
            list = list.child(self.item_row(row, cx));
        }
        div()
            .w(px(304.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(rgb(BG_SURFACE))
            .border_r_1()
            .border_color(black(BORDER_ALPHA))
            .child(bar)
            .child(list)
    }

    /// `.item-row`: 56 px high, the badge, two lines of text, then the star and the 2FA mark.
    fn item_row(&self, row: &ItemRow, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.selected == Some(row.id);
        let in_trash = self.nav == Nav::Trash && row.deleted;
        let subtitle = if in_trash {
            format!("Expire dans {} j", days_left_in_trash(row.deleted_at))
        } else if !row.username.is_empty() {
            row.username.clone()
        } else if !row.first_url.is_empty() {
            row.first_url.clone()
        } else {
            category(row.kind).label.to_string()
        };
        let title = if row.title.is_empty() { "Sans titre".to_string() } else { row.title.clone() };
        let mut trailing = div().flex_none().flex().items_center().gap(px(5.));
        let mut has_trailing = false;
        if row.favorite && !in_trash {
            trailing = trailing.child(icon(paths::STAR, 13., if active { 0xfde68a } else { AMBER }));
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
                            badge.bg(rgb(BG_SURFACE_SUBTLE)).text_color(rgb(INK_SECONDARY))
                        }
                    })
                    .child("2FA"),
            );
            has_trailing = true;
        }
        let id = row.id;
        div()
            .id(("item", row.id.as_u128() as usize))
            .h(px(56.))
            .flex_none()
            .px(px(10.))
            .gap(px(11.))
            .rounded(px(9.))
            .flex()
            .items_center()
            .map(|line| {
                if active {
                    line.bg(rgb(ACCENT))
                } else {
                    line.hover(|style| style.bg(black(HOVER_ALPHA)))
                }
            })
            .child(item_badge(row.kind, &row.title, &row.first_url, BadgeSize::Medium))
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
                            .text_color(rgb(if active { 0xffffff } else { INK }))
                            .child(title),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(if active {
                                rgba_hex(0xffffff, 0.84)
                            } else {
                                rgb(INK_SECONDARY).into()
                            })
                            .child(subtitle),
                    ),
            )
            .when(has_trailing, |line| line.child(trailing))
            .on_click(cx.listener(move |this, _, _, cx| this.select_item(id, cx)))
    }

    // ---- Detail ----------------------------------------------------------------------------

    fn detail_column(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let column = div()
            .id("detail")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .bg(rgb(BG_DETAIL))
            .pt(px(26.))
            .px(px(32.))
            .pb(px(48.));
        let Some(item) = &self.detail else {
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
            .child(self.detail_head(item, cx));

        let mut card = Card::default();
        if !item.username.is_empty() || item.kind == ItemKind::Login {
            card.push(self.value_row("username", "Nom d'utilisateur", &item.username, RowKind::Plain, cx));
        }
        if !item.password.is_empty() {
            card.push(self.value_row("password", "Mot de passe", &item.password, RowKind::Password, cx));
        }
        if let Some(uri) = &item.totp_uri {
            card.push(self.totp_row(uri, cx));
        }
        for (index, url) in item.urls.iter().filter(|url| !url.is_empty()).enumerate() {
            let label = if index == 0 { "Site web".to_string() } else { format!("Site web {}", index + 1) };
            card.push(self.value_row(("url", index), label, url, RowKind::Link, cx));
        }
        let mut sections: Vec<(&str, Card)> = Vec::new();
        for (index, field) in item.custom_fields.iter().enumerate() {
            if field.kind == "strict_host_match" || (field.name.is_empty() && field.value.is_empty()) {
                continue;
            }
            let secret = matches!(field.kind.as_str(), "password" | "security" | "recovery_codes");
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
            inner = inner.child(card.build());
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
                        .text_color(rgb(INK_TERTIARY))
                        .child(tracked(&name.to_uppercase(), 0.36)),
                )
                .child(section.build());
        }
        if !item.notes.is_empty() {
            let mut notes = Card::default();
            notes.push(
                div().py(px(13.)).px(px(16.)).flex().flex_col().gap(px(2.)).child(row_label("Remarques")).child(
                    div().text_size(px(14.)).text_color(rgb(INK)).child(item.notes.to_string()),
                ),
            );
            inner = inner.child(notes.build());
        }
        if !item.attachments.is_empty() || !item.deleted {
            inner = inner.child(attachments_card(item));
        }
        if !item.tags.is_empty() {
            let mut tags = div().flex().flex_wrap().gap(px(6.)).py(px(2.));
            for tag in &item.tags {
                tags = tags.child(
                    div()
                        .py(px(4.))
                        .px(px(10.))
                        .rounded_full()
                        .bg(rgba_hex(ACCENT, 0.13))
                        .text_color(rgb(ACCENT))
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("# {tag}")),
                );
            }
            inner = inner.child(tags);
        }
        column.child(inner)
    }

    /// `.item-status-banner`: what happened to an entry of the bin or of the archive, and the
    /// two ways out.
    fn status_banner(&self, item: &Item, cx: &mut Context<Self>) -> Div {
        let id = item.id;
        let banner = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .py(px(11.))
            .px(px(14.))
            .rounded(px(12.))
            .border_1()
            .text_size(px(13.));
        let actions = div().flex_none().flex().items_center().gap(px(8.));
        if item.deleted {
            let days = days_left_in_trash(item.deleted_at);
            return banner
                .bg(rgba_hex(DANGER, 0.1))
                .border_color(rgba_hex(0xff3b30, 0.22))
                .text_color(rgb(DANGER))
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
            .bg(rgb(BG_SURFACE_SUBTLE))
            .border_color(black(BORDER_ALPHA))
            .text_color(rgb(INK_SECONDARY))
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
        let subtitle = if first_url.is_empty() {
            category(item.kind).label.to_string()
        } else {
            first_url.clone()
        };
        let vault = self.vaults.iter().find(|vault| vault.id == item.vault_id);
        let mut identity_text = div()
            .min_w_0()
            .flex()
            .flex_col()
            .items_start()
            .child(
                div()
                    .text_size(px(22.))
                    .line_height(px(26.4))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(INK))
                    .child(if item.title.is_empty() { "Sans titre".to_string() } else { item.title.clone() }),
            )
            .child(
                div()
                    .mt(px(2.))
                    .text_size(px(13.))
                    .text_color(rgb(INK_SECONDARY))
                    .child(subtitle),
            );
        if let Some(vault) = vault {
            identity_text = identity_text.child(
                div()
                    .mt(px(4.))
                    .py(px(2.))
                    .px(px(8.))
                    .rounded_full()
                    .bg(rgb(BG_SURFACE_SUBTLE))
                    .text_color(rgb(INK_SECONDARY))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(vault.name.clone()),
            );
        }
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
                    .child(item_badge(item.kind, &item.title, &first_url, BadgeSize::Large))
                    .child(identity_text),
            )
            .when(!item.deleted && !item.archived, |head| {
                head.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            icon_button("favorite", paths::STAR, 16., if favorite { AMBER } else { INK_SECONDARY })
                                .on_click(cx.listener(move |this, _, _, cx| this.toggle_favorite(id, !favorite, cx))),
                        )
                        .child(small_button("edit", "Modifier", ButtonTone::Secondary).on_click(cx.listener(
                            move |this, _, window, cx| {
                                let existing = this.detail.clone();
                                this.open_editor(kind, existing, window, cx);
                            },
                        )))
                        .child(small_button("link", "Ajouter aussi à…", ButtonTone::Secondary))
                        .child(
                            small_button("archive", "Archiver", ButtonTone::Secondary)
                                .on_click(cx.listener(move |this, _, _, cx| this.set_archived(id, true, cx))),
                        )
                        .child(
                            small_button("delete", "Supprimer", ButtonTone::Danger)
                                .on_click(cx.listener(move |this, _, _, cx| this.move_to_trash(id, cx))),
                        ),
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
        let mut text = div().truncate().text_color(rgb(INK));
        text = match kind {
            RowKind::Password | RowKind::Secret => text.font_family(FONT_MONO).text_size(px(13.5)),
            RowKind::Link => text.text_size(px(14.)).text_color(rgb(ACCENT)).underline(),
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
                    .text_color(rgb(INK_SECONDARY))
                    .child(strength.label)
                    .child(ring(strength.ratio, strength.color, INK_SECONDARY, 16.)),
            );
        }
        if masked {
            if kind == RowKind::Password {
                actions = actions.child(icon_button(
                    (ElementId::from(key.clone()), "large"),
                    paths::LARGE_TYPE,
                    15.,
                    INK_SECONDARY,
                ));
            }
            let toggle_key = key.clone();
            actions = actions.child(
                icon_button(
                    (ElementId::from(key.clone()), "eye"),
                    if revealed { paths::EYE_OFF } else { paths::EYE },
                    16.,
                    INK_SECONDARY,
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

    /// `.totp-row`: the current code, the seconds it has left, and the copy button.
    fn totp_row(&self, uri: &str, cx: &mut Context<Self>) -> Div {
        let copy = div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(row_label("Mot de passe à usage unique"));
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
                    0x34c759
                };
                let copied = Zeroizing::new(code.code.clone());
                actions = actions
                    .child(icon_button("totp-large", paths::LARGE_TYPE, 15., INK_SECONDARY))
                    .child(small_button("totp-move", "Déplacer", ButtonTone::Secondary))
                    .child(
                        small_button("totp-copy", "Copier", ButtonTone::Secondary).on_click(
                            cx.listener(move |this, _, _, cx| this.copy("Code 2FA", copied.clone(), cx)),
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
                                .text_color(rgb(INK))
                                .child(tracked(&format_totp(&code.code), 0.72)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .child(ring(seconds as f32 / period as f32, ring_color, INK_SECONDARY, 17.))
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(INK_SECONDARY))
                                        .child(seconds.to_string()),
                                ),
                        ),
                )
            }
            Err(err) => copy.child(
                div()
                    .text_size(px(14.))
                    .text_color(rgb(crate::ui::DANGER))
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
            .font_family(FONT_SANS)
            .text_size(px(14.))
            .line_height(relative(1.45))
            .bg(rgb(BG_WINDOW))
            .text_color(rgb(INK))
            .child(self.sidebar(searching, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(self.topbar(window, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .child(self.items_column(searching, cx))
                            .child(self.detail_column(window, cx)),
                    ),
            )
            .when_some(self.modal.as_ref(), |root, modal| match modal {
                Modal::Picker(picker) => root.child(picker.clone()),
                Modal::Editor(editor) => root.child(editor.clone()),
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
                        .bg(rgba_hex(INK, 0.92))
                        .shadow(shadow(10., 28., 0.22))
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(0xffffff))
                        .child(text),
                )
            })
    }
}

// ---- Pieces without state ------------------------------------------------------------------

/// Puts a value in the clipboard marked as a secret, as the shipped app does: clipboard managers
/// keep no history of it and macOS does not hand it to the other devices' history.
#[cfg(target_os = "macos")]
fn copy_concealed(text: &str, _cx: &mut App) -> Result<(), String> {
    use objc2_app_kit::NSPasteboard;
    use objc2_foundation::{NSData, NSString};

    let pasteboard = NSPasteboard::generalPasteboard();
    pasteboard.clearContents();
    let content = NSString::from_str(text);
    if !pasteboard.setString_forType(&content, &NSString::from_str("public.utf8-plain-text")) {
        return Err("Impossible d'écrire dans le presse-papiers.".into());
    }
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
                row.border_t_1().border_color(black(BORDER_ALPHA))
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
        .bg(rgb(BG_SURFACE))
        .border_1()
        .border_color(black(BORDER_ALPHA))
        .shadow(shadow(1., 3., 0.05))
}

fn row_label(label: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(11.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(INK_SECONDARY))
        .child(label.into())
}

/// `.nav-heading span`: 11 px bold capitals, spaced by 0.66 px.
fn section_heading(text: &str) -> Div {
    div()
        .text_size(px(11.))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(INK_TERTIARY))
        .child(tracked(text, 0.66))
}

fn attachments_card(item: &Item) -> Div {
    let title = if item.attachments.is_empty() {
        "Pièces jointes chiffrées".to_string()
    } else {
        format!("Pièces jointes chiffrées ({})", item.attachments.len())
    };
    let mut card = card_shell().py(px(14.)).px(px(16.)).gap(px(10.)).child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .child(row_label(title))
            .child(small_button("attach", "+ Joindre un fichier", ButtonTone::Ghost)),
    );
    if item.attachments.is_empty() {
        card = card.child(
            div()
                .text_size(px(12.5))
                .line_height(relative(1.5))
                .text_color(rgb(INK_SECONDARY))
                .child(
                    "Aucune pièce jointe. Certificats (.p12, .pem), clés privées, licences, fichiers .env ou PDF jusqu'à 25 Mo.",
                ),
        );
    }
    for attachment in &item.attachments {
        card = card.child(
            div()
                .text_size(px(13.))
                .text_color(rgb(INK))
                .child(attachment.name.clone()),
        );
    }
    card
}

pub(crate) struct Category {
    pub label: &'static str,
    pub plural: &'static str,
    pub icon: &'static str,
    pub gradient: (u32, u32),
    /// Shown at once when adding an entry; the others wait behind "Plus de catégories".
    pub primary: bool,
}

/// The kinds in the order of the web build's `CATEGORIES`.
pub(crate) const KINDS: [ItemKind; 11] = [
    ItemKind::Login,
    ItemKind::SecureNote,
    ItemKind::Card,
    ItemKind::Identity,
    ItemKind::Api,
    ItemKind::Ssh,
    ItemKind::Server,
    ItemKind::Database,
    ItemKind::Wifi,
    ItemKind::Bank,
    ItemKind::License,
];

/// `CATEGORIES` and the `.cat-*` gradients.
pub(crate) fn category(kind: ItemKind) -> Category {
    let (label, plural, icon, gradient, primary) = match kind {
        ItemKind::Login => ("Connexion", "Connexions", paths::LOCK, (0x22b8cf, 0x0ca678), true),
        ItemKind::SecureNote => ("Note sécurisée", "Notes sécurisées", paths::NOTE, (0xfbbf24, 0xf59e0b), true),
        ItemKind::Card => ("Carte de crédit", "Cartes de crédit", paths::CARD, (0x3b82f6, 0x1d4ed8), true),
        ItemKind::Identity => ("Identité", "Identités", paths::IDENTITY, (0x34d399, 0x10b981), true),
        ItemKind::Api => ("Identifiants de l'API", "Identifiants de l'API", paths::CODE, (0x38bdf8, 0x0284c7), true),
        ItemKind::Ssh => ("Clé SSH", "Clés SSH", paths::TERMINAL, (0x64748b, 0x334155), true),
        ItemKind::Server => ("Serveur", "Serveurs", paths::SERVER, (0x818cf8, 0x4f46e5), false),
        ItemKind::Database => ("Base de données", "Bases de données", paths::DATABASE, (0xa78bfa, 0x7c3aed), false),
        ItemKind::Wifi => ("Routeur Wi-Fi", "Routeurs Wi-Fi", paths::WIFI, (0x60a5fa, 0x2563eb), false),
        ItemKind::Bank => ("Compte bancaire", "Comptes bancaires", paths::BANK, (0x10b981, 0x047857), false),
        ItemKind::License => ("Licence logicielle", "Licences logicielles", paths::LICENSE, (0xfb7185, 0xe11d48), false),
    };
    Category { label, plural, icon, gradient, primary }
}

#[derive(Clone, Copy)]
pub(crate) enum BadgeSize {
    Medium,
    Large,
}

/// `makeItemIcon()`: a login shows the two letters of its name on a pastel, any other kind the
/// picture of its category. The web build's catalogue of brand logos is not in this pilot.
pub(crate) fn item_badge(kind: ItemKind, title: &str, first_url: &str, size: BadgeSize) -> Div {
    let (side, radius, font, glyph) = match size {
        BadgeSize::Medium => (34., 8., 12.5, 17.),
        BadgeSize::Large => (46., 12., 16., 21.),
    };
    let badge = div().size(px(side)).flex_none().flex().items_center().justify_center();
    if kind != ItemKind::Login {
        let meta = category(kind);
        return badge
            .rounded(px(if matches!(size, BadgeSize::Medium) { 9. } else { radius }))
            .bg(linear_gradient(
                150.,
                linear_color_stop(rgb(meta.gradient.0), 0.),
                linear_color_stop(rgb(meta.gradient.1), 1.),
            ))
            .child(icon(meta.icon, glyph, 0xffffff));
    }
    let label = if title.trim().is_empty() { "?" } else { title.trim() };
    let seed = if first_url.is_empty() { label } else { first_url };
    let (background, foreground) = MONOGRAM_PALETTES[(hash_string(&seed.to_lowercase()) as usize) % MONOGRAM_PALETTES.len()];
    badge
        .rounded(px(radius))
        .bg(rgb(background))
        .border_1()
        .border_color(black(0.06))
        .text_size(px(font))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(foreground))
        .child(tracked(&monogram_letters(label), -0.02 * font))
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

/// The web build's `initials()` for the account avatar.
fn initials(name: &str) -> String {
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

/// Icons a vault gets when nobody chose one (`DEFAULT_SLUGS` in `vault-icon.js`).
const DEFAULT_VAULT_ICONS: [&str; 28] = [
    "key", "locked-with-key", "old-key", "briefcase", "gem-stone", "rocket", "star", "puzzle-piece",
    "package", "globe-with-meridians", "high-voltage", "crown", "sun", "crescent-moon", "rainbow",
    "seedling", "herb", "lotus", "fire", "red-heart", "camera", "musical-note", "books", "toolbox",
    "gear", "envelope", "clipboard", "teddy-bear",
];

/// `vaultIconNode()`: the chosen picture, else the shield for Personal, else one drawn from the
/// vault's id so it stays the same on every launch. A photo chosen as icon is not in this pilot.
fn vault_icon(chosen: &str, id: Uuid, personal: bool) -> Option<Arc<Image>> {
    let load = |slug: &str| {
        VAULT_ICONS
            .get_file(format!("{slug}.webp"))
            .map(|file| Arc::new(Image::from_bytes(ImageFormat::Webp, file.contents().to_vec())))
    };
    if let Some(image) = chosen.strip_prefix("fluent:").and_then(load) {
        return Some(image);
    }
    if personal {
        return load("shield");
    }
    let slug = DEFAULT_VAULT_ICONS[(hash_string(&id.to_string()) as usize) % DEFAULT_VAULT_ICONS.len()];
    load(slug)
}

fn item_row(item: Item) -> ItemRow {
    let first_url = item.urls.first().cloned().unwrap_or_default();
    let search_text = fold(&format!(
        "{} {} {} {}",
        item.title,
        item.username,
        item.urls.join(" "),
        item.tags.join(" ")
    ));
    ItemRow {
        id: item.id,
        vault_id: item.vault_id,
        kind: item.kind,
        has_totp: item.totp_uri.is_some(),
        title: item.title,
        username: item.username,
        first_url,
        search_text,
        favorite: item.favorite,
        archived: item.archived,
        deleted: item.deleted,
        deleted_at: item.deleted_at,
        updated_at: item.updated.ts,
    }
}

/// Lower case without accents, for the search and for the order of titles.
fn fold(text: &str) -> String {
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
        search(cx, "VIDEO");
        assert_eq!(titles(cx), ["Vidéo à la demande"]);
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
        // Opening a vault closes the entry that was shown; "all" and the favourites keep it.
        screen.update_in(cx, |screen, window, cx| screen.select_nav(Nav::Favorites, window, cx));
        assert!(screen.read_with(cx, |screen, _| screen.detail.is_some()));
        screen.update_in(cx, |screen, window, cx| screen.select_nav(Nav::Vault(restaurant), window, cx));
        assert!(screen.read_with(cx, |screen, _| screen.detail.is_none() && screen.selected.is_none()));

        let locked = Rc::new(Cell::new(false));
        let locked_by_event = locked.clone();
        let _subscription = cx.update(|_, cx| {
            cx.subscribe(&screen, move |_, event: &MainEvent, _| match event {
                MainEvent::Lock => locked_by_event.set(true),
            })
        });
        cx.dispatch_action(LockVault);
        cx.run_until_parked();
        assert!(locked.get(), "the lock shortcut reaches the screen");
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
        assert_eq!(toast(cx), "Élément archivé.");
        assert!(screen.read_with(cx, |screen, _| screen.detail.is_none()));
        assert_eq!((shown(cx, Nav::All), shown(cx, Nav::Archived)), (7, 1));
        screen.update(cx, |screen, cx| screen.set_archived(bank, false, cx));
        assert_eq!((shown(cx, Nav::Archived), shown(cx, Nav::All)), (0, 8));

        // The bin: back from it, then destroyed for good.
        screen.update(cx, |screen, cx| screen.move_to_trash(bank, cx));
        assert_eq!(toast(cx), "Déplacé vers Récemment supprimé.");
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
        assert_eq!(toast(cx), "Élément enregistré.");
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
        assert_eq!(toast(cx), "Élément mis à jour.");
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
            screen.store.put_item(vault, draft).unwrap()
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
        let picker = screen.read_with(cx, |screen, _| match &screen.modal {
            Some(Modal::Picker(picker)) => picker.clone(),
            _ => panic!("the choice of a kind is not open"),
        });
        picker.update(cx, |_, cx| cx.emit(PickerEvent::Choose(ItemKind::Card)));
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
