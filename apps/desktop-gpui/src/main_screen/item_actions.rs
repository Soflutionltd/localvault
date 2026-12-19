//! Context actions are bound to a specific item revision, never just the current selection.
mod moving;
pub(super) use moving::save_draft;
use super::*;
use crate::language::tr;
use crate::share_ui::{
    actions_row, backdrop, button, compact_modal, description, modal_title, note,
};
use vault_core::Error;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Target {
    id: Uuid,
    vault: Uuid,
    revision: Revision,
    writable: bool,
}

impl Target {
    fn new(item: &Item, writable: bool) -> Self {
        Self {
            id: item.id,
            vault: item.vault_id,
            revision: (item.updated.ts, item.updated.counter, item.updated.actor),
            writable,
        }
    }

    fn read(self, store: &Store) -> vault_core::Result<Item> {
        let item = readable_item(store, self.id)?;
        if Self::new(&item, store.vault_role(item.vault_id)?.can_write()) != self {
            return Err(Error::Message(
                tr("This item changed. Open the menu again.").into(),
            ));
        }
        Ok(item)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Action {
    Edit,
    NewWindow,
    Favorite,
    Move,
    Duplicate,
    Username,
    Password,
    Code,
    Link,
    Id,
    Json,
    History,
    Share,
    Archive,
    Trash,
    Restore,
}
use self::Action::*;

impl Action {
    fn label(self, item: &Item) -> &'static str {
        tr(match self {
            Edit => "Edit item",
            NewWindow => "Open item in new window",
            Favorite if item.favorite => "Remove from favorites",
            Favorite => "Add to favorites",
            Move => "Move…",
            Duplicate => "Duplicate…",
            Username => "Copy username",
            Password => "Copy password",
            Code => "Copy 2FA code",
            Link => "Copy private link",
            Id => "Copy item UUID",
            Json => "Copy item as JSON…",
            History => "Sharing history",
            Share => "Share…",
            Archive if item.archived => "Unarchive",
            Archive => "Archive",
            Trash => "Move to trash",
            Restore => "Restore",
        })
    }

    fn available(self, item: &Item, writable: bool) -> bool {
        if item.deleted {
            return self == Restore && writable;
        }
        match self {
            Restore => false,
            Username => !item.username.is_empty(),
            Password => !item.password.is_empty(),
            Code => item.totp_uri.is_some(),
            Edit | Favorite | Share => writable && !item.archived,
            Move | Duplicate | Trash | Archive => writable,
            _ => true,
        }
    }
}

#[derive(PartialEq, Eq)]
struct Destination {
    id: Uuid,
    name: String,
    shared: bool,
}

fn destinations(
    store: &Store,
    item: &Item,
    action: Action,
) -> vault_core::Result<Vec<Destination>> {
    let shared = store.vaults_shared_with_others()?;
    let held = if action == Duplicate || item.link_id.is_none() {
        HashSet::new()
    } else {
        store
            .linked_copies(item.id)?
            .into_iter()
            .map(|copy| copy.vault_id)
            .collect()
    };
    Ok(store
        .list_vaults()?
        .into_iter()
        .filter(|v| {
            v.role.can_write()
                && (action == Duplicate || v.id != item.vault_id)
                && !held.contains(&v.id)
                && (action != Share || shared.contains(&v.id))
        })
        .map(|v| Destination {
            id: v.id,
            shared: shared.contains(&v.id),
            name: v.name,
        })
        .collect())
}

pub(super) struct Dialog {
    target: Target,
    action: Action,
    choices: Vec<Destination>,
    chosen: Option<usize>,
    history: Vec<String>,
}

fn history(store: &Store, item: &Item) -> vault_core::Result<Vec<String>> {
    let vaults = store.list_vaults()?;
    let name = |id: Uuid| {
        vaults
            .iter()
            .find(|v| v.id == id)
            .map_or(tr("Unavailable vault"), |v| v.name.as_str())
    };
    let mut rows = Vec::new();
    if item.link_id.is_some() {
        for copy in store.linked_copies(item.id)? {
            rows.push(format!("{} · {}", tr("Linked copy"), name(copy.vault_id)));
        }
    }
    for event in store.item_activity(item.id)? {
        if event.kind == "item_shared"
            && let Ok(vault) = Uuid::parse_str(&event.detail)
        {
            rows.push(format!(
                "{} · {} · {}",
                insights::when(event.created_at),
                tr("Shared with"),
                name(vault)
            ));
        }
    }
    Ok(rows)
}

// Export text fields only. Never serialize passkey material or embedded attachment bytes.
fn export_json(item: &Item) -> serde_json::Result<Zeroizing<String>> {
    #[derive(serde::Serialize)]
    struct Export<'a> {
        id: Uuid,
        vault_id: Uuid,
        kind: ItemKind,
        title: &'a str,
        username: &'a str,
        password: &'a str,
        urls: &'a [String],
        totp_uri: Option<&'a str>,
        notes: &'a str,
        custom_fields: &'a [vault_core::CustomField],
        tags: &'a [String],
        favorite: bool,
        archived: bool,
    }
    serde_json::to_string_pretty(&Export {
        id: item.id,
        vault_id: item.vault_id,
        kind: item.kind,
        title: &item.title,
        username: &item.username,
        password: &item.password,
        urls: &item.urls,
        totp_uri: item.totp_uri.as_ref().map(|s| s.as_str()),
        notes: &item.notes,
        custom_fields: &item.custom_fields,
        tags: &item.tags,
        favorite: item.favorite,
        archived: item.archived,
    })
    .map(Zeroizing::new)
}

impl MainScreen {
    pub(super) fn open_item_actions(
        &mut self,
        id: Uuid,
        at: Point<Pixels>,
        window: &mut gpui_kit::Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy_with_form(cx) {
            return;
        }
        self.popover = None;
        if self.selected != Some(id) {
            self.remember_place(cx);
        }
        self.select_item(id, cx);
        let Some(item) = self.detail.as_ref().filter(|item| item.id == id) else {
            return;
        };
        match self.with_item(id, |store| store.vault_role(item.vault_id)) {
            Ok(role) if item.deleted && !role.can_write() => cx.notify(),
            Ok(role) => {
                self.sidebar_position = at;
                self.popover = Some(Popover::Item(Target::new(item, role.can_write())));
                window.focus(&self.focus, cx);
                cx.notify();
            }
            Err(err) => self.refused(err, cx),
        }
    }

    pub(super) fn item_actions(
        &self,
        target: Target,
        window: &gpui_kit::Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(item) = self.detail.as_ref().filter(|i| i.id == target.id) else {
            return div();
        };
        let groups: &[&[Action]] = &[
            &[Edit, NewWindow],
            &[Favorite, Move, Duplicate],
            &[Username, Password, Code],
            &[Link, Id, Json],
            &[History, Share],
            &[Archive, Trash, Restore],
        ];
        let size = window.viewport_size();
        let width = px(344.).min(size.width - px(16.));
        let mut menu = Self::column_popover("entry-menu").w(width);
        let mut height = 14.;
        for group in groups {
            let mut first = true;
            for &action in *group {
                if !action.available(item, target.writable) {
                    continue;
                }
                if first && height > 14. {
                    menu = menu.child(
                        div()
                            .flex_none()
                            .mx(px(7.))
                            .my(px(3.))
                            .h(px(1.))
                            .bg(neutral_tint(BORDER_ALPHA)),
                    );
                    height += 9.;
                }
                first = false;
                height += 30.;
                menu = menu.child(
                    Self::column_popover_item(("entry-command", action as usize))
                        .debug_selector(move || format!("entry-{action:?}"))
                        .h(px(28.))
                        .py_0()
                        .child(action.label(item))
                        .when(action == Trash, |row| row.text_color(rgb(danger_color())))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.perform_item_action(target, action, window, cx)
                        })),
                );
            }
        }
        let height = px(height).min(size.height - px(16.));
        let at = self.sidebar_position;
        let menu = menu
            .left(at.x.min(size.width - width - px(8.)).max(px(8.)))
            .top(at.y.min(size.height - height - px(8.)).max(px(8.)))
            .max_h(height);
        div()
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.close_popover(cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| this.close_popover(cx)),
            )
            .child(menu)
    }

    fn perform_item_action(
        &mut self,
        target: Target,
        action: Action,
        window: &mut gpui_kit::Window,
        cx: &mut Context<Self>,
    ) {
        if self.popover != Some(Popover::Item(target)) {
            return;
        }
        self.close_popover(cx);
        if self.selected != Some(target.id) || self.busy_with_form(cx) {
            return;
        }
        let item = match self.with_item(target.id, |store| target.read(store)) {
            Ok(item)
                if action.available(&item, target.writable)
                    && self.collections.shows(item.vault_id) =>
            {
                item
            }
            Ok(_) => return,
            Err(err) => return self.refused(err, cx),
        };
        let id = item.id;
        match action {
            Edit => self.open_editor(item.kind, Some(item), window, cx),
            NewWindow => self.open_detached_item(target, cx),
            Favorite => self.toggle_favorite(id, !item.favorite, cx),
            Archive => self.set_archived(id, !item.archived, cx),
            Trash => self.move_to_trash(id, cx),
            Restore => self.restore(id, cx),
            Username => self.copy(tr("Username"), Zeroizing::new(item.username.clone()), cx),
            Password => self.copy(tr("Password"), item.password.clone(), cx),
            Code => match item.totp_uri.as_ref().and_then(|uri| totp_now(uri).ok()) {
                Some(now) => self.copy(tr("2FA code"), Zeroizing::new(now.code), cx),
                None => self.show_toast(tr("Invalid 2FA code.").into(), cx),
            },
            Id => self.copy("UUID", Zeroizing::new(id.to_string()), cx),
            Link => self.copy(
                tr("Private link"),
                Zeroizing::new(format!("localvault://item/{id}")),
                cx,
            ),
            Move | Duplicate | Share | History | Json => {
                let dialog = self.with_item(id, |store| {
                    Ok(Dialog {
                        target,
                        action,
                        chosen: None,
                        choices: if matches!(action, Move | Duplicate | Share) {
                            destinations(store, &item, action)?
                        } else {
                            vec![]
                        },
                        history: if action == History {
                            history(store, &item)?
                        } else {
                            vec![]
                        },
                    })
                });
                match dialog {
                    Ok(dialog) => {
                        self.modal = Some(Modal::Item(Box::new(dialog)));
                        cx.notify();
                    }
                    Err(err) => self.refused(err, cx),
                }
            }
        }
    }

    pub(super) fn item_dialog(&self, dialog: &Dialog, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut body = compact_modal(460.);
        let cancel = |label| {
            button("item-cancel", tr(label), ButtonTone::Secondary, false)
                .on_click(cx.listener(|this, _, window, cx| this.close_modal(window, cx)))
        };
        let Some(item) = self.detail.as_ref().filter(|i| i.id == dialog.target.id) else {
            return backdrop("item-actions").child(
                body.child(description(tr("This item changed. Open the menu again.")))
                    .child(cancel("Close")),
            );
        };
        let action = dialog.action;
        body = body
            .child(modal_title(action.label(item)))
            .child(div().truncate().child(item.title.clone()));
        let mut list = div()
            .id("entry-choices")
            .max_h(px(216.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(5.));
        let confirm = match action {
            Json => {
                body=body.child(description(tr("The clipboard will contain passwords, 2FA secrets, notes and custom fields in plain text. Attachments and passkeys are excluded.")));
                Some("Copy JSON")
            }
            History => {
                if dialog.history.is_empty() {
                    body = body.child(note(tr("No sharing activity recorded on this device.")));
                }
                for row in &dialog.history {
                    list = list.child(div().flex_none().child(description(row.clone())));
                }
                body = body.child(list);
                None
            }
            _ => {
                body=body.child(description(tr(match action {
                    Move=>"Moving changes the item UUID and invalidates its old links.",
                    Share=>"Members of the selected vault can read this linked copy and future changes. Passkeys stay in the original.",
                    _=>"The new copy is independent. Passkeys stay in the original.",
                })));
                if action == Move && item.link_id.is_some() {
                    body = body.child(note(tr("Linked copies stay connected and can receive your changes.")));
                }
                for (index, dest) in dialog.choices.iter().enumerate() {
                    let chosen = dialog.chosen == Some(index);
                    let label = if dest.shared {
                        format!("{} · {}", dest.name, tr("Shared vault"))
                    } else {
                        dest.name.clone()
                    };
                    list = list.child(
                        crate::share_ui::tick_row(("item-destination", index), label, chosen, true)
                            .flex_none()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(Modal::Item(dialog)) = &mut this.modal {
                                    dialog.chosen = Some(index);
                                    cx.notify();
                                }
                            })),
                    );
                }
                if dialog.choices.is_empty() {
                    body = body.child(note(tr(if action == Share {
                        "No other writable shared vault. Share a vault first."
                    } else {
                        "No other writable vault in this account."
                    })));
                } else {
                    body = body.child(list);
                }
                let choice = dialog.chosen.and_then(|index| dialog.choices.get(index));
                if action != Share && choice.is_some_and(|dest| dest.shared) {
                    body = body.child(note(tr(
                        "Members of this vault will be able to read the item.",
                    )));
                }
                choice.map(|_| match action {
                    Move => "Move",
                    Share => "Share",
                    _ => "Duplicate",
                })
            }
        };
        let mut buttons = actions_row()
            .justify_end()
            .child(cancel(if action == History { "Close" } else { "Cancel" }));
        if let Some(label) = confirm {
            buttons = buttons.child(
                button("item-confirm", tr(label), ButtonTone::Primary, false)
                    .debug_selector(|| "item-confirm".to_owned())
                    .on_click(cx.listener(|this, _, window, cx| this.confirm_action(window, cx))),
            );
        }
        backdrop("item-actions").child(body.child(buttons))
    }

    fn confirm_action(&mut self, window: &mut gpui_kit::Window, cx: &mut Context<Self>) {
        let Some(Modal::Item(dialog)) = &self.modal else {
            return;
        };
        let target = dialog.target;
        let action = dialog.action;
        if self.selected != Some(target.id) || !self.collections.shows(target.vault) {
            return self.close_modal(window, cx);
        }
        if action == Json {
            self.close_modal(window, cx);
            match self.with_item(target.id, |store| target.read(store)) {
                Ok(item) if !item.deleted => match export_json(&item) {
                    Ok(text) => self.copy("JSON", text, cx),
                    Err(_) => self.show_toast(tr("Could not export this item.").into(), cx),
                },
                Ok(_) => self.show_toast(tr("This item changed. Open the menu again.").into(), cx),
                Err(err) => self.refused(err, cx),
            }
            return;
        }
        let Some(destination) = dialog.chosen.and_then(|index| dialog.choices.get(index)) else {
            return;
        };
        let destination_id = destination.id;
        let outcome = self.with_item(target.id, |store| {
            apply_transfer(store, target, action, destination)
        });
        self.close_modal(window, cx);
        match outcome {
            Ok((created, logged)) => {
                if action == Move {
                    if let Some(owner) = self.origins.items.get(&target.id).cloned() {
                        self.origins.items.insert(created, owner);
                    }
                    self.persist_logo(created, Some(target.id), crate::site_icons::Edit::Keep, cx);
                    if matches!(self.nav, Nav::Vault(_) | Nav::General) && self.collections.shows(destination_id) {
                        self.nav = Nav::Vault(destination_id);
                    }
                }
                self.saved_item(target.id, cx);
                if self.visible_items(cx).iter().any(|row| row.id == created) {
                    self.select_item(created, cx);
                } else if action == Move {
                    self.close_entry(cx);
                }
                if !logged {
                    self.show_toast(
                        tr("Change saved. Local activity could not be recorded.").into(),
                        cx,
                    );
                } else {
                    self.show_toast(
                        tr(match action {
                            Move => "Item moved.",
                            Duplicate => "Item duplicated.",
                            _ => "Item shared.",
                        })
                        .into(),
                        cx,
                    );
                }
            }
            Err(err) => self.refused(err, cx),
        }
    }

    pub fn receive_item_link(
        &mut self,
        id: Uuid,
        window: &mut gpui_kit::Window,
        cx: &mut Context<Self>,
    ) {
        // A link only navigates inside the already unlocked account and collection.
        if self.busy_with_form(cx)
            || !self
                .items
                .iter()
                .any(|row| row.id == id && !row.deleted && self.collections.shows(row.vault_id))
        {
            self.show_toast(
                tr("Item unavailable in the current account or collection.").into(),
                cx,
            );
            return;
        }
        let archived = self.items.iter().any(|row| row.id == id && row.archived);
        self.select_nav(if archived { Nav::Archived } else { Nav::All }, window, cx);
        self.select_item(id, cx);
    }
}

fn apply_transfer(
    store: &mut Store,
    target: Target,
    action: Action,
    dest: &Destination,
) -> vault_core::Result<(Uuid, bool)> {
    let source = target.read(store)?;
    if !matches!(action, Move | Duplicate | Share)
        || !action.available(&source, target.writable)
        || !destinations(store, &source, action)?.contains(dest)
    {
        return Err(Error::AccessDenied);
    }
    let id = target.id;
    match action {
        Move => Ok((store.move_item(id, dest.id)?.id, true)),
        Duplicate => Ok((store.duplicate_item(id, Some(dest.id))?.id, true)),
        Share => {
            let copies = store.link_item_to_vaults(id, &[dest.id])?;
            let copy = copies.first().ok_or(Error::AccessDenied)?;
            let logged = store
                .record_activity(
                    "item_shared",
                    "Shared with",
                    &dest.id.to_string(),
                    Some(id),
                    Some(target.vault),
                )
                .is_ok();
            Ok((copy.id, logged))
        }
        _ => Err(Error::AccessDenied),
    }
}

// A detached view never owns a session or holds on to a decrypted item after locking.
struct Detached {
    owner: WeakEntity<MainScreen>,
    id: Uuid,
    vault: Uuid,
    account: Option<String>,
    revealed: bool,
    code_refresh: Option<Task<()>>,
}

impl MainScreen {
    fn open_detached_item(&mut self, target: Target, cx: &mut Context<Self>) {
        let owner = cx.entity();
        let account = self.item_account(target.id);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(520.), px(590.)),
                cx,
            ))),
            window_min_size: Some(size(px(340.), px(300.))),
            titlebar: Some(TitlebarOptions {
                title: Some("LocalVault".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let opened = cx.open_window(options, move |window, cx| {
            let handle = window.window_handle();
            let pane = cx.new(|cx: &mut Context<Detached>| {
                cx.observe_release(&owner, move |_, _, cx| {
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, window, _| window.remove_window());
                    })
                })
                .detach();
                cx.observe_in(&owner, window, |view, owner, window, cx| {
                    if !view.present(owner.read(cx)) {
                        window.remove_window();
                    } else {
                        cx.notify();
                    }
                })
                .detach();
                Detached {
                    owner: owner.downgrade(),
                    id: target.id,
                    vault: target.vault,
                    account,
                    revealed: false,
                    code_refresh: None,
                }
            });
            cx.new(|cx| gpui_kit::component::Root::new(pane, window, cx))
        });
        cx.spawn(async move |this, cx| {
            if opened.await.is_err() {
                let _ = this.update(cx, |this, cx| {
                    this.show_toast(tr("Could not open the item window.").into(), cx)
                });
            }
        })
        .detach();
    }
}

impl Detached {
    fn present(&self, owner: &MainScreen) -> bool {
        owner.item_account(self.id) == self.account
            && owner.collections.shows(self.vault)
            && owner
                .items
                .iter()
                .any(|row| row.id == self.id && row.vault_id == self.vault && !row.deleted)
    }
}

impl Render for Detached {
    fn render(
        &mut self,
        window: &mut gpui_kit::Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut body = div()
            .id("detached-entry")
            .size_full()
            .overflow_y_scroll()
            .bg(rgb(detail_color()))
            .font_family(FONT_SANS)
            .text_color(rgb(ink_color()))
            .text_size(px(14.))
            .p(px(22.));
        let item = self.owner.upgrade().and_then(|owner| {
            let owner = owner.read(cx);
            if !self.present(owner) {
                return None;
            }
            owner
                .with_item(self.id, |store| readable_item(store, self.id))
                .ok()
                .filter(|i| !i.deleted && i.vault_id == self.vault)
        });
        let Some(item) = item else {
            window.remove_window();
            return body;
        };
        let shown = self.revealed;
        // The parent only ticks while its own selection has a one-time code.
        if !shown || item.totp_uri.is_none() {
            self.code_refresh = None;
        } else if self.code_refresh.is_none() {
            self.code_refresh = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            }));
        }
        let content = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(modal_title(item.title.clone()))
            .child(
                button(
                    "reveal-entry",
                    tr(if shown {
                        "Hide secrets"
                    } else {
                        "Show secrets"
                    }),
                    ButtonTone::Secondary,
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.revealed = !this.revealed;
                    cx.notify();
                })),
            );
        let mut rows = Vec::new();
        let mut field = |label: &str, value: &str, secret: bool| {
            if !value.is_empty() {
                rows.push(
                    div()
                        .child(crate::share_ui::field_label(label.to_owned()))
                        .child(div().child(if secret && !shown {
                            MASK.to_owned()
                        } else {
                            value.to_owned()
                        })),
                );
            }
        };
        field(tr("Username"), &item.username, false);
        field(tr("Password"), &item.password, true);
        if let Some(uri) = &item.totp_uri
            && let Ok(now) = totp_now(uri)
        {
            field(tr("2FA code"), &now.code, true);
        }
        for url in &item.urls {
            field("URL", url, false);
        }
        for extra in &item.custom_fields {
            if extra.kind != MARKER && extra.kind != "strict_host_match" {
                field(&extra.name, &extra.value, true);
            }
        }
        field(tr("Notes"), &item.notes, true);
        for file in &item.attachments {
            field(tr("Attachment"), &file.name, false);
        }
        for key in &item.passkeys {
            let identity = passkeys::passkey_identity(key);
            let date = passkeys::passkey_date(key.created_at_unix, &item.tags);
            let description = if identity.is_empty() { date } else { format!("{identity}\n{date}") };
            field(tr("Passkey"), &description, false);
        }
        body = body.child(content.children(rows));
        body
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Action::*, Item, MainScreen, Snapshot, Store, Target, Uuid, VaultKind, apply_transfer,
        destinations, export_json, history,
    };
    use gpui_kit::{AppContext as _, Modifiers, MouseButton, TestAppContext};

    pub(super) fn fixture() -> (tempfile::TempDir, Store, Item) {
        let dir = tempfile::tempdir().unwrap();
        let store =
            crate::demo::open_demo_vault(&dir.path().join("vault.db"), "synthetic").unwrap();
        let login = store
            .list_all_items()
            .unwrap()
            .into_iter()
            .find(|i| !i.username.is_empty() && !i.password.is_empty() && !i.archived && !i.deleted)
            .unwrap();
        (dir, store, login)
    }

    #[test]
    fn autofill_only_shares_are_unavailable_to_desktop_actions_and_lists() {
        use vault_core::{Error, Role};

        let (dir, mut owner, entry) = fixture();
        let mut member =
            crate::demo::open_demo_vault(&dir.path().join("member.db"), "synthetic").unwrap();
        let vault = owner.create_vault("Shared", VaultKind::Shared).unwrap();
        owner
            .invite(vault, &member.identity().unwrap(), Role::Autofill)
            .unwrap();
        let shared = owner.duplicate_item(entry.id, Some(vault)).unwrap();
        let ops = owner
            .export_ops_since(&[vault], &member.watermarks().unwrap())
            .unwrap();
        member.apply_remote_ops(&ops).unwrap();
        assert_eq!(member.vault_role(vault).unwrap(), Role::Autofill);
        let target = Target::new(&shared, false);
        assert!(matches!(target.read(&member), Err(Error::AccessDenied)));
        for include_hidden in [true, false] {
            let rows = super::readable_items(&member, include_hidden).unwrap();
            assert!(!rows.is_empty());
            assert!(rows.iter().all(|item| item.vault_id != vault));
        }
    }

    #[test]
    fn only_existing_fields_and_authorized_actions_are_offered() {
        let (_dir, _store, mut entry) = fixture();
        assert!(Password.available(&entry, false) && Username.available(&entry, false));
        for action in [Move, Duplicate, Share, Archive, Trash, Edit, Favorite] {
            assert!(action.available(&entry, true));
            assert!(!action.available(&entry, false));
        }
        entry.password.clear();
        entry.username.clear();
        entry.totp_uri = None;
        for action in [Password, Username, Code] {
            assert!(!action.available(&entry, true));
        }
        entry.deleted = true;
        assert!(Restore.available(&entry, true));
        assert!(!Restore.available(&entry, false));
        assert!(!Json.available(&entry, true));
    }

    #[test]
    fn json_is_text_only_and_revision_is_checked_at_confirmation() {
        let (_dir, mut store, entry) = fixture();
        let target = Target::new(&entry, true);
        let text = export_json(&entry).unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert!(value["password"].as_str() == Some(entry.password.as_str()));
        assert!(value["id"] == entry.id.to_string() && value["username"] == entry.username);
        assert!(value.get("passkeys").is_none() && value.get("attachments").is_none());
        store.set_favorite(entry.id, !entry.favorite).unwrap();
        assert!(target.read(&store).is_err());
    }

    #[test]
    fn independent_duplicate_and_move_revalidate_the_destination() {
        let (_dir, mut store, entry) = fixture();
        let target = Target::new(&entry, true);
        let same = destinations(&store, &entry, Duplicate)
            .unwrap()
            .into_iter()
            .find(|dest| dest.id == entry.vault_id)
            .unwrap();
        let (copy, _) = apply_transfer(&mut store, target, Duplicate, &same).unwrap();
        assert_ne!(copy, entry.id);
        let duplicate = store.get_item(copy).unwrap();
        assert!(duplicate.link_id.is_none());
        assert!(apply_transfer(&mut store, target, Move, &same).is_err());
        let mut dest = destinations(&store, &entry, Move).unwrap().remove(0);
        dest.shared = !dest.shared;
        assert!(apply_transfer(&mut store, target, Move, &dest).is_err());
        dest.shared = !dest.shared;
        let (moved, _) = apply_transfer(&mut store, target, Move, &dest).unwrap();
        assert_eq!(store.get_item(moved).unwrap().vault_id, dest.id);
        assert!(store.get_item(entry.id).is_err());
        assert!(store.get_item(copy).is_ok());
    }

    #[test]
    fn sharing_uses_a_writable_shared_vault_and_records_local_history() {
        let (dir, mut store, entry) = fixture();
        let member =
            crate::demo::open_demo_vault(&dir.path().join("second.db"), "synthetic").unwrap();
        let target = Target::new(&entry, true);
        let destination = store
            .list_vaults()
            .unwrap()
            .into_iter()
            .find(|v| v.id != entry.vault_id && v.kind != VaultKind::Personal)
            .unwrap();
        assert!(
            destinations(&store, &entry, Share)
                .unwrap()
                .iter()
                .all(|d| d.id != destination.id)
        );
        store
            .invite(
                destination.id,
                &member.identity().unwrap(),
                vault_core::Role::ReadOnly,
            )
            .unwrap();
        let choice = destinations(&store, &entry, Share)
            .unwrap()
            .into_iter()
            .find(|d| d.id == destination.id)
            .unwrap();
        let (copy, logged) = apply_transfer(&mut store, target, Share, &choice).unwrap();
        let source = store.get_item(entry.id).unwrap();
        assert!(logged && source.link_id.is_some());
        assert_eq!(store.get_item(copy).unwrap().link_id, source.link_id);
        assert!(history(&store, &source).unwrap().len() >= 2);
        assert!(
            destinations(&store, &source, Share)
                .unwrap()
                .iter()
                .all(|d| d.id != destination.id)
        );
    }

    #[gpui_kit::test]
    fn right_click_targets_the_clicked_row_and_json_waits_for_confirmation(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::component::init);
        let (_dir, store, entry) = fixture();
        let snapshot = Snapshot::read(store).unwrap();
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let capture = slot.clone();
        let (_root, cx) = cx.add_window_view(move |window, cx| {
            let screen = cx.new(|cx| MainScreen::new(snapshot, window, cx));
            *capture.borrow_mut() = Some(screen.clone());
            gpui_kit::component::Root::new(screen, window, cx)
        });
        let screen = slot.borrow().clone().unwrap();
        cx.run_until_parked();
        let ids = screen.read_with(cx, |view, cx| {
            view.visible_items(cx)
                .iter()
                .take(2)
                .map(|row| row.id)
                .collect::<Vec<_>>()
        });
        screen.update_in(cx, |view, _, cx| view.select_item(ids[0], cx));
        cx.run_until_parked();
        let at = cx.debug_bounds("active-entry-row").unwrap().center();
        screen.update_in(cx, |view, _, cx| view.select_item(ids[1], cx));
        cx.run_until_parked();
        cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
        assert_eq!(screen.read_with(cx, |view, _| view.selected), Some(ids[0]));
        let json = cx.debug_bounds("entry-Json").unwrap().center();
        cx.simulate_click(json, Modifiers::none());
        cx.run_until_parked();
        assert!(cx.debug_bounds("item-confirm").is_some());
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        screen.update_in(cx, |view, window, cx| {
            assert!(view.modal.is_none());
            view.receive_item_link(entry.id, window, cx);
            assert_eq!(view.selected, Some(entry.id));
            view.receive_item_link(Uuid::new_v4(), window, cx);
            assert_eq!(view.selected, Some(entry.id));
        });
    }
}
