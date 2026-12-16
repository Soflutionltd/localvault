//! Collections, as the shipped app's `drawCollectionsModal()` and its menu of the account: a
//! named group of vaults the main screen can be narrowed to. They live in the settings, which
//! are written through the backend when there is one.

use vault_desktop_engine::Command;

use super::*;
use crate::settings::VaultCollection;
use crate::share_ui::{backdrop, button, switch_row};

/// `ICONS.collection`.
pub(super) const COLLECTION_ICON: &str = "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7Z";

/// The collections of the settings and the one the screen is narrowed to.
#[derive(Default)]
pub(super) struct Collections {
    pub all: Vec<VaultCollection>,
    pub active_id: String,
    window: Option<CollectionsWindow>,
}

/// The collection being written in the window: a new one, or one of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Draft {
    pub id: String,
    pub vault_ids: Vec<String>,
    pub include_new_vaults: bool,
    pub is_new: bool,
}

struct CollectionsWindow {
    draft: Draft,
    name: Entity<InputState>,
    _watch: Subscription,
}

/// How the box of the account stands for the vaults under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Check {
    Off,
    Mixed,
    On,
}

/// `col-${Date.now().toString(36)}`.
pub(super) fn new_id(now_ms: u64) -> String {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut left = now_ms;
    let mut digits = Vec::new();
    loop {
        digits.push(DIGITS[(left % 36) as usize]);
        left /= 36;
        if left == 0 {
            break;
        }
    }
    digits.reverse();
    format!("col-{}", String::from_utf8_lossy(&digits))
}

impl Draft {
    pub(super) fn fresh(now_ms: u64) -> Self {
        Self { id: new_id(now_ms), vault_ids: Vec::new(), include_new_vaults: false, is_new: true }
    }

    pub(super) fn of(collection: &VaultCollection) -> Self {
        Self {
            id: collection.id.clone(),
            vault_ids: collection.vault_ids.clone(),
            include_new_vaults: collection.include_new_vaults,
            is_new: false,
        }
    }

    /// Ticks or unticks one vault; a vault is never listed twice.
    pub(super) fn toggle(&mut self, vault_id: &str) {
        if self.vault_ids.iter().any(|id| id == vault_id) {
            self.vault_ids.retain(|id| id != vault_id);
        } else {
            self.vault_ids.push(vault_id.to_string());
        }
    }

    /// The box of the account: ticked when every vault is, half when some are.
    pub(super) fn parent_check(&self, all_vaults: &[String]) -> Check {
        let ticked = all_vaults.iter().filter(|id| self.vault_ids.contains(id)).count();
        if !all_vaults.is_empty() && ticked == all_vaults.len() {
            Check::On
        } else if ticked > 0 {
            Check::Mixed
        } else {
            Check::Off
        }
    }

    /// A click on the box of the account: every vault, or none.
    pub(super) fn toggle_all(&mut self, all_vaults: &[String]) {
        self.vault_ids = if self.parent_check(all_vaults) == Check::On { Vec::new() } else { all_vaults.to_vec() };
    }

    /// The settings with this collection saved under `name` and shown at once. `None` when the
    /// name is empty: the shipped app keeps its button off until there is one.
    pub(super) fn saved_in(&self, settings: &mut Settings, name: &str) -> Option<String> {
        let name = name.trim();
        if name.is_empty() {
            return None;
        }
        let saved = VaultCollection {
            id: self.id.clone(),
            name: name.to_string(),
            vault_ids: self.vault_ids.clone(),
            include_new_vaults: self.include_new_vaults,
        };
        match settings.collections.iter_mut().find(|known| known.id == saved.id) {
            Some(known) if !self.is_new => *known = saved,
            _ => settings.collections.push(saved),
        }
        settings.active_collection_id = self.id.clone();
        Some(name.to_string())
    }
}

/// The settings without one collection; the screen leaves it if it was narrowed to it.
pub(super) fn removed_from(settings: &mut Settings, id: &str) {
    settings.collections.retain(|known| known.id != id);
    if settings.active_collection_id == id {
        settings.active_collection_id.clear();
    }
}

/// Reads the settings, changes them and saves them, through the backend when there is one so
/// that it keeps the same copy. Blocks: call it off the window's thread.
fn write_settings(engine: Option<Engine>, change: impl FnOnce(&mut Settings)) -> Result<Settings, String> {
    let unreadable = |err: serde_json::Error| format!("Réglages illisibles : {err}");
    match engine {
        Some(engine) => {
            let mut settings: Settings = serde_json::from_value(engine.run(Command::GetSettings)?).map_err(unreadable)?;
            change(&mut settings);
            serde_json::from_value(engine.run(Command::SaveSettings { settings: Box::new(settings) })?).map_err(unreadable)
        }
        None => {
            let mut settings = Settings::load();
            change(&mut settings);
            let settings = settings.normalized();
            settings.save()?;
            Ok(settings)
        }
    }
}

impl Collections {
    pub(super) fn read(settings: &Settings) -> Self {
        Self { all: settings.collections.clone(), active_id: settings.active_collection_id.clone(), window: None }
    }

    /// Follows the settings again, keeping the window that may be open.
    pub(super) fn follow(&mut self, settings: &Settings) {
        self.all = settings.collections.clone();
        self.active_id = settings.active_collection_id.clone();
    }

    /// `activeCollection()`.
    pub(super) fn active(&self) -> Option<&VaultCollection> {
        if self.active_id.is_empty() {
            return None;
        }
        self.all.iter().find(|collection| collection.id == self.active_id)
    }

    /// `allowedVaultSet`: every vault without a collection, else only the vaults it names.
    pub(super) fn shows(&self, vault_id: Uuid) -> bool {
        self.active().is_none_or(|collection| {
            let id = vault_id.to_string();
            collection.vault_ids.contains(&id)
        })
    }

    pub(super) fn is_open(&self) -> bool {
        self.window.is_some()
    }
}

/// A check box that can also stand half-ticked.
fn check_box(state: Check) -> Div {
    let mark = div().size(px(16.)).flex_none().rounded(px(4.)).flex().items_center().justify_center();
    match state {
        Check::Off => mark.border_1().border_color(neutral_tint(0.3)).bg(rgb(surface_color())),
        Check::On => mark.bg(rgb(accent_color())).child(icon(paths::CHECK, 12., 0xffffff)),
        Check::Mixed => mark.bg(rgb(accent_color())).child(div().w(px(8.)).h(px(2.)).rounded_full().bg(rgb(0xffffff))),
    }
}

/// `.profile-avatar.pav-indigo` around the glyph of a collection.
pub(super) fn collection_badge(side: f32, radius: f32, glyph: f32) -> Div {
    div()
        .size(px(side))
        .flex_none()
        .rounded(px(radius))
        .bg(linear_gradient(155., linear_color_stop(rgb(0x4f46e5), 0.), linear_color_stop(rgb(0x6366f1), 1.)))
        .flex()
        .items_center()
        .justify_center()
        .child(icon(COLLECTION_ICON, glyph, 0xffffff))
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis() as u64)
}

impl MainScreen {
    /// What the top of the sidebar and the search name: the collection shown, else the account.
    pub(super) fn scope_name(&self) -> SharedString {
        match self.collections.active() {
            Some(collection) => collection.name.clone().into(),
            None if self.all_accounts => crate::language::tr(account_scope::ALL).into(),
            None => self.account_name.clone(),
        }
    }

    pub(super) fn scope_badge(&self) -> Div {
        match self.collections.active() {
            Some(_) => collection_badge(28., 8., 14.),
            None if self.all_accounts => div().size(px(28.)).flex_none().rounded_full()
                .border_2().border_color(rgb(accent_color())).flex().items_center().justify_center()
                .child(icon(paths::USERS, 14., accent_color())),
            None => self.avatar.draw(28.),
        }
    }

    /// `.nav-heading` of the vaults: "Coffres", or "Coffres · " and the collection shown.
    pub(super) fn vaults_heading(&self) -> String {
        match self.collections.active() {
            Some(collection) => format!("{} · {}", crate::language::tr("Vaults").to_uppercase(), collection.name.to_uppercase()),
            None => crate::language::tr("Vaults").to_uppercase(),
        }
    }

    /// The settings changed, here or elsewhere: the lists, the sidebar and the search follow.
    pub(super) fn follow_collections(&mut self, settings: &Settings, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.collections.active_id.clone();
        self.collections.follow(settings);
        if self.collections.active_id != before {
            self.close_entry(cx);
        }
        self.update_scope_hint(window, cx);
        self.reload(cx);
    }

    /// Writes the settings off the window's thread, then follows them and runs `done`.
    fn change_collections(
        &mut self,
        change: impl FnOnce(&mut Settings) + Send + 'static,
        done: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let engine = self.engine.clone();
        let writing = cx.background_spawn(async move { write_settings(engine, change) });
        cx.spawn_in(window, async move |this, cx| {
            let written = writing.await;
            this.update_in(cx, |this, window, cx| match written {
                Ok(settings) => {
                    this.follow_collections(&settings, window, cx);
                    done(this, window, cx);
                }
                Err(message) => this.show_toast(message.into(), cx),
            })
            .ok();
        })
        .detach();
    }

    /// A collection of the menu: the screen shows its vaults only, on every entry.
    pub(super) fn choose_collection(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.popover = None;
        self.history = Default::default();
        self.nav = Nav::All;
        cx.notify();
        self.change_collections(move |settings| settings.active_collection_id = id, |_, _, _| {}, window, cx);
    }

    pub(super) fn switch_account(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.collections.active_id.is_empty() {
            cx.emit(MainEvent::ShowAccount(id));
        } else {
            self.change_collections(|settings| settings.active_collection_id.clear(),
                move |_, _, cx| cx.emit(MainEvent::ShowAccount(id)), window, cx);
        }
    }

    /// An account of the menu, or all of them: the screen leaves the collection it showed.
    pub(super) fn leave_collection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.collections.active_id.is_empty() {
            return;
        }
        self.change_collections(|settings| settings.active_collection_id.clear(), |_, _, _| {}, window, cx);
    }

    /// `openCollectionsModal()`: the window, on a new collection.
    pub(super) fn open_collections(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.popover = None;
        if self.modal.is_some() {
            return;
        }
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Nommez votre collection"));
        let watch = cx.subscribe_in(&name, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.save_collection(window, cx);
            }
            cx.notify();
        });
        name.update(cx, |state, cx| state.focus(window, cx));
        self.collections.window = Some(CollectionsWindow {
            draft: Draft::fresh(now_ms()),
            name,
            _watch: watch,
        });
        cx.notify();
    }

    pub(super) fn close_collections(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.collections.window.take().is_none() {
            return false;
        }
        window.focus(&self.focus, cx);
        cx.notify();
        true
    }

    /// Shows another collection in the window, or a new one.
    fn edit_collection(&mut self, draft: Draft, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.collections.window.as_mut() else {
            return;
        };
        open.draft = draft;
        open.name.update(cx, |state, cx| {
            state.set_value(name, window, cx);
            state.focus(window, cx);
        });
        cx.notify();
    }

    fn save_collection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.collections.window.as_ref() else {
            return;
        };
        let typed = open.name.read(cx).value().to_string();
        if typed.trim().is_empty() {
            return;
        }
        let draft = open.draft.clone();
        let clean = typed.trim().to_string();
        let toast = if draft.is_new {
            format!("Collection « {clean} » créée.")
        } else {
            format!("Collection « {clean} » mise à jour.")
        };
        self.change_collections(
            move |settings| {
                draft.saved_in(settings, &typed);
            },
            move |this, window, cx| {
                this.close_collections(window, cx);
                this.nav = Nav::All;
                this.show_toast(toast.into(), cx);
            },
            window,
            cx,
        );
    }

    fn delete_collection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.collections.window.as_ref().map(|open| open.draft.id.clone()) else {
            return;
        };
        self.change_collections(
            move |settings| removed_from(settings, &id),
            |this, window, cx| {
                this.edit_collection(Draft::fresh(now_ms()), String::new(), window, cx);
                this.show_toast("Collection supprimée.".into(), cx);
            },
            window,
            cx,
        );
    }

    /// The collections of the menu of the account, under their heading; nothing without any.
    pub(super) fn collections_menu(&self, cx: &Context<Self>) -> Option<Div> {
        if self.collections.all.is_empty() {
            return None;
        }
        let mut section = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(div().flex_none().h(px(1.)).my(px(4.)).mx(px(6.)).bg(neutral_tint(BORDER_ALPHA)))
            .child(
                div()
                    .pt(px(4.))
                    .px(px(10.))
                    .pb(px(2.))
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(tertiary_color()))
                    .child(tracked("COLLECTIONS", 0.44)),
            );
        for (index, collection) in self.collections.all.iter().enumerate() {
            let id = collection.id.clone();
            section = section.child(
                div()
                    .id(("menu-collection-row", index))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .py(px(7.))
                    .px(px(10.))
                    .rounded(px(9.))
                    .text_size(px(13.5))
                    .font_weight(FontWeight::MEDIUM)
                    .hover(|style| style.bg(neutral_tint(HOVER_ALPHA)))
                    .child(collection_badge(22., 6., 12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .child(div().truncate().child(collection.name.clone()))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::NORMAL)
                                    .text_color(rgb(tertiary_color()))
                                    .child(format!("{} coffre(s)", collection.vault_ids.len())),
                            ),
                    )
                    .when(self.collections.active_id == collection.id, |row| row.child(icon(paths::CHECK, 15., accent_color())))
                    .on_click(cx.listener(move |this, _, window, cx| this.choose_collection(id.clone(), window, cx))),
            );
        }
        Some(section)
    }

    /// `drawCollectionsModal()`: the collections at the left, the one being written at the right.
    pub(super) fn collections_layer(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let open = self.collections.window.as_ref()?;
        let draft = &open.draft;
        let all_vaults: Vec<String> = self.vaults.iter().filter(|v| !self.origins.vaults.contains_key(&v.id)).map(|vault| vault.id.to_string()).collect();
        let can_save = !open.name.read(cx).value().trim().is_empty();

        let mut left = div()
            .id("collections-sidebar")
            .w(px(240.))
            .flex_none()
            .h_full()
            .overflow_y_scroll()
            .bg(rgb(crate::ui::sidebar_color()))
            .border_r_1()
            .border_color(neutral_tint(BORDER_ALPHA))
            .py(px(16.))
            .px(px(14.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .id("collection-new")
                    .h(px(34.))
                    .flex_none()
                    .rounded(px(10.))
                    .bg(rgb(surface_color()))
                    .border_1()
                    .border_color(neutral_tint(BORDER_STRONG_ALPHA))
                    .shadow(shadow(1., 3., 0.05))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .hover(|style| style.bg(rgb(crate::ui::hover_color())))
                    .child(icon(paths::PLUS, 14., ink_color()))
                    .child("Nouvelle collection")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.edit_collection(Draft::fresh(now_ms()), String::new(), window, cx);
                    })),
            );
        if !self.collections.all.is_empty() {
            let mut list = div().flex().flex_col().gap(px(3.));
            for (index, collection) in self.collections.all.iter().enumerate() {
                let active = !draft.is_new && draft.id == collection.id;
                let shown = collection.clone();
                list = list.child(
                    div()
                        .id(("collection-item", index))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .py(px(7.))
                        .px(px(10.))
                        .rounded(px(8.))
                        .text_size(px(13.))
                        .map(|row| {
                            if active {
                                row.bg(rgb(accent_color())).text_color(rgb(0xffffff))
                            } else {
                                row.hover(|style| style.bg(neutral_tint(HOVER_ALPHA)))
                            }
                        })
                        .child(icon(COLLECTION_ICON, 14., if active { 0xffffff } else { ink_color() }))
                        .child(div().flex_1().min_w_0().truncate().child(collection.name.clone()))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(if active { rgba_hex(0xffffff, 0.85) } else { rgb(tertiary_color()).into() })
                                .child(collection.vault_ids.len().to_string()),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.edit_collection(Draft::of(&shown), shown.name.clone(), window, cx);
                        })),
                );
            }
            left = left.child(list);
        }
        left = left.child(
            div()
                .mt(px(6.))
                .text_size(px(12.))
                .line_height(relative(1.45))
                .text_color(rgb(secondary_color()))
                .child("Utilisez les collections pour regrouper et organiser les coffres associés."),
        );

        let section_title = |text: &'static str| div().text_size(px(13.)).font_weight(FontWeight::BOLD).child(text);
        let tree_row = |id: ElementId| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(10.))
                .py(px(5.))
                .px(px(4.))
                .rounded(px(8.))
                .text_size(px(13.5))
                .hover(|style| style.bg(neutral_tint(HOVER_ALPHA)))
        };
        let everything = all_vaults.clone();
        let mut children = div().flex().flex_col().gap(px(4.)).pl(px(24.));
        for (index, vault) in self.vaults.iter().filter(|v| !self.origins.vaults.contains_key(&v.id)).enumerate() {
            let id = vault.id.to_string();
            let ticked = draft.vault_ids.contains(&id);
            children = children.child(
                tree_row(("collection-vault", index).into())
                    .child(check_box(if ticked { Check::On } else { Check::Off }))
                    .child(match &vault.icon {
                        Some(image) => img(image.clone()).size(px(18.)).flex_none().into_any_element(),
                        None => icon(paths::LOCK, 14., secondary_color()).into_any_element(),
                    })
                    .child(div().flex_1().min_w_0().truncate().child(vault.name.clone()))
                    .when(!vault.personal, |row| row.child(icon(paths::USERS, 13., tertiary_color())))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(open) = this.collections.window.as_mut() {
                            open.draft.toggle(&id);
                            cx.notify();
                        }
                    })),
            );
        }
        let tree = div()
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(section_title("Comptes et coffres-forts"))
            .child(
                tree_row("collection-parent".into())
                    .child(check_box(draft.parent_check(&all_vaults)))
                    .child(self.avatar.draw(22.))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(self.account_name.clone()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(open) = this.collections.window.as_mut() {
                            open.draft.toggle_all(&everything);
                            cx.notify();
                        }
                    })),
            )
            .child(children);

        let foot = div()
            .flex_none()
            .pt(px(8.))
            .border_t_1()
            .border_color(neutral_tint(BORDER_ALPHA))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .child(div().when(!draft.is_new, |slot| {
                slot.child(
                    button("collection-delete", "Supprimer", ButtonTone::Danger, true)
                        .on_click(cx.listener(|this, _, window, cx| this.delete_collection(window, cx))),
                )
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(button("collection-cancel", "Annuler", ButtonTone::Secondary, false).on_click(cx.listener(
                        |this, _, window, cx| {
                            this.close_collections(window, cx);
                        },
                    )))
                    .child(
                        button("collection-save", "Enregistrer", ButtonTone::Primary, false)
                            .when(!can_save, |save| save.opacity(0.5))
                            .on_click(cx.listener(|this, _, window, cx| this.save_collection(window, cx))),
                    ),
            );

        let right = div()
            .id("collections-editor")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .py(px(18.))
            .px(px(22.))
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(7.))
                    .child(section_title("Nom de la collection"))
                    .child(crate::share_ui::input_box("collection-name", &open.name, false)),
            )
            .child(tree)
            .child(
                switch_row("collection-include", "Inclure les nouveaux coffres", "", draft.include_new_vaults, true)
                    .pt(px(8.))
                    .border_t_1()
                    .border_color(neutral_tint(BORDER_ALPHA))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(open) = this.collections.window.as_mut() {
                            open.draft.include_new_vaults = !open.draft.include_new_vaults;
                            cx.notify();
                        }
                    })),
            )
            .child(foot);

        Some(
            backdrop("collections-backdrop")
                .on_action(cx.listener(|this, _: &Escape, window, cx| {
                    this.close_collections(window, cx);
                }))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.close_collections(window, cx);
                }))
                .child(
                    div()
                        .id("collections-modal")
                        .occlude()
                        .w(px(760.))
                        .h(px(560.))
                        .max_h(relative(0.84))
                        .rounded(px(16.))
                        .bg(rgb(surface_color()))
                        .shadow(crate::ui::modal_shadow())
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_between()
                                .py(px(14.))
                                .px(px(20.))
                                .border_b_1()
                                .border_color(neutral_tint(BORDER_ALPHA))
                                .child(div().text_size(px(17.)).font_weight(FontWeight::BOLD).child("Collections"))
                                .child(icon_button("collections-close", paths::CLOSE, 16., secondary_color()).on_click(cx.listener(
                                    |this, _, window, cx| {
                                        this.close_collections(window, cx);
                                    },
                                ))),
                        )
                        .child(div().flex_1().min_h_0().flex().child(left).child(right)),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Check, Collections, Draft, new_id, removed_from};
    use crate::settings::{Settings, VaultCollection};
    use uuid::Uuid;

    fn collection(id: &str, name: &str, vaults: &[&str]) -> VaultCollection {
        VaultCollection {
            id: id.into(),
            name: name.into(),
            vault_ids: vaults.iter().map(|vault| vault.to_string()).collect(),
            include_new_vaults: false,
        }
    }

    #[test]
    fn a_new_collection_gets_the_id_the_web_build_gives() {
        // (1765670400000).toString(36) in JavaScript.
        assert_eq!(new_id(1_765_670_400_000), "col-mj4ykg00");
        assert_eq!(new_id(0), "col-0");
        assert_eq!(new_id(35), "col-z");
        assert_eq!(new_id(36), "col-10");
    }

    #[test]
    fn the_boxes_of_the_window_tick_one_vault_or_all_of_them() {
        let vaults = vec!["a".to_string(), "b".to_string()];
        let mut draft = Draft::fresh(1);
        assert!(draft.is_new);
        assert_eq!(draft.parent_check(&vaults), Check::Off);
        draft.toggle("a");
        draft.toggle("a");
        draft.toggle("a");
        assert_eq!(draft.vault_ids, ["a"], "a vault is listed once");
        assert_eq!(draft.parent_check(&vaults), Check::Mixed);
        draft.toggle_all(&vaults);
        assert_eq!(draft.parent_check(&vaults), Check::On);
        draft.toggle_all(&vaults);
        assert!(draft.vault_ids.is_empty());
        assert_eq!(draft.parent_check(&[]), Check::Off, "an account without a vault is never ticked");
    }

    #[test]
    fn saving_adds_or_replaces_the_collection_and_shows_it() {
        let mut settings = Settings { collections: vec![collection("col-1", "Travail", &["a"])], ..Settings::default() };
        let mut draft = Draft::fresh(72);
        draft.toggle("b");
        draft.include_new_vaults = true;
        assert_eq!(draft.saved_in(&mut settings, "   "), None, "a collection needs a name");
        assert_eq!(settings.collections.len(), 1);
        assert_eq!(draft.saved_in(&mut settings, "  Famille "), Some("Famille".to_string()));
        assert_eq!(settings.collections.len(), 2);
        assert_eq!(settings.collections[1], VaultCollection { id: "col-20".into(), name: "Famille".into(), vault_ids: vec!["b".into()], include_new_vaults: true });
        assert_eq!(settings.active_collection_id, "col-20");

        // The one of the list, changed: same place, same id.
        let mut edited = Draft::of(&settings.collections[0]);
        assert!(!edited.is_new);
        edited.toggle("b");
        edited.saved_in(&mut settings, "Bureau");
        assert_eq!(settings.collections[0], collection("col-1", "Bureau", &["a", "b"]));
        assert_eq!(settings.collections.len(), 2);
        assert_eq!(settings.active_collection_id, "col-1");

        // Deleting the one shown brings every vault back; deleting another one changes nothing.
        removed_from(&mut settings, "col-20");
        assert_eq!(settings.active_collection_id, "col-1");
        removed_from(&mut settings, "col-1");
        assert!(settings.collections.is_empty());
        assert_eq!(settings.active_collection_id, "");
    }

    #[test]
    fn a_collection_narrows_the_screen_to_its_vaults() {
        let (inside, outside) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let mut settings = Settings { collections: vec![collection("col-1", "Travail", &[&inside.to_string()])], ..Settings::default() };
        let all = Collections::read(&settings);
        assert!(all.active().is_none());
        assert!(all.shows(inside) && all.shows(outside), "without a collection every vault shows");

        settings.active_collection_id = "col-1".into();
        let mut narrowed = Collections::read(&settings);
        assert_eq!(narrowed.active().map(|collection| collection.name.as_str()), Some("Travail"));
        assert!(narrowed.shows(inside));
        assert!(!narrowed.shows(outside));

        // A collection that is gone no longer narrows anything.
        settings.active_collection_id = "col-9".into();
        narrowed.follow(&settings);
        assert!(narrowed.active().is_none());
        assert!(narrowed.shows(outside));
    }
}
