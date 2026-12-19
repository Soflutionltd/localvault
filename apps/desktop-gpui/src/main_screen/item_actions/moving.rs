//! Both the editor and a drop validate against the current store before moving.
use super::*;
use crate::editor::SaveRequest;

pub(crate) fn save_draft(store: &mut Store, request: SaveRequest) -> vault_core::Result<Item> {
    let Some((vault, revision)) = request.origin else {
        return store.put_item(request.vault_id, request.draft);
    };
    let target = Target {
        id: request.draft.id.ok_or(Error::ItemNotFound)?,
        vault,
        revision,
        writable: true,
    };
    let current = target.read(store)?;
    if current.deleted {
        return Err(Error::ItemNotFound);
    }
    if vault == request.vault_id {
        return if request.removals.is_empty() {
            store.put_item(vault, request.draft)
        } else {
            store.edit_removing_passkeys(vault, request.draft, &request.removals)
        };
    }
    let (name, shared) = request.destination.ok_or(Error::AccessDenied)?;
    let choice = Destination {
        id: request.vault_id,
        name: name.to_string(),
        shared,
    };
    if !destinations(store, &current, Move)?.contains(&choice) {
        return Err(Error::AccessDenied);
    }
    if request.removals.is_empty() {
        store.move_edited_item(choice.id, request.draft)
    } else {
        store.edit_removing_passkeys(choice.id, request.draft, &request.removals)
    }
}

// The drag payload never carries the decrypted record or a clipboard representation.
#[derive(Clone)]
struct EntryDrag {
    screen: WeakEntity<MainScreen>,
    account: Option<String>,
    offset: Point<Pixels>,
    target: Target,
}

impl Render for EntryDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self.screen.upgrade().and_then(|owner| {
            owner
                .read(cx)
                .items
                .iter()
                .find(|row| row.id == self.target.id)
                .map(|row| row.title.clone())
        });
        div()
            .pl(self.offset.x + px(14.))
            .pt(self.offset.y + px(30.))
            .child(
                div()
                    .max_w(px(220.))
                    .truncate()
                    .rounded(px(8.))
                    .py(px(8.))
                    .px(px(12.))
                    .bg(rgb(accent_color()))
                    .text_color(rgb(0xffffff))
                    .text_size(px(13.))
                    .children(title),
            )
    }
}

impl MainScreen {
    pub(in crate::main_screen) fn editor_destinations(
        &self,
        item: &Item,
    ) -> vault_core::Result<HashSet<Uuid>> {
        self.with_item(item.id, |store| {
            if !store.vault_role(item.vault_id)?.can_write() || item.deleted {
                return Err(Error::AccessDenied);
            }
            let mut ids = HashSet::from([item.vault_id]);
            ids.extend(
                destinations(store, item, Move)?
                    .into_iter()
                    .map(|dest| dest.id),
            );
            Ok(ids)
        })
    }

    pub(in crate::main_screen) fn draggable_item(
        &self,
        line: Stateful<Div>,
        row: &ItemRow,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        if row.deleted
            || self.icons.saving.contains(&row.id)
            || !self
                .vaults
                .iter()
                .any(|vault| vault.id == row.vault_id && vault.writable)
        {
            return line;
        }
        let drag = EntryDrag {
            screen: cx.weak_entity(),
            account: self.item_account(row.id),
            offset: Point::default(),
            target: Target {
                id: row.id,
                vault: row.vault_id,
                revision: row.revision,
                writable: true,
            },
        };
        line.on_drag(drag, |drag, offset, window, cx| {
            let _ = drag.screen.update(cx, |screen, cx| {
                screen.vault_order.dragging_item = true;
                window.focus(&screen.focus, cx);
                cx.notify();
            });
            cx.new(|_| EntryDrag {
                offset,
                ..drag.clone()
            })
        })
    }

    pub(in crate::main_screen) fn item_drop_target(
        &self,
        line: Stateful<Div>,
        vault: &VaultRow,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if !vault.writable {
            return line;
        }
        let id = vault.id;
        let account = self
            .origins
            .vaults
            .get(&id)
            .or(self.account_id.as_ref())
            .cloned();
        line.rounded(px(8.))
            .drag_over::<EntryDrag>(move |style, drag, _, _| {
                if drag.target.vault != id && drag.account == account {
                    style.bg(rgba_hex(accent_color(), 0.22))
                } else {
                    style
                }
            })
            .on_drag_move(cx.listener(|_, _: &DragMoveEvent<EntryDrag>, _, cx| cx.notify()))
            .on_drop(cx.listener(move |this, drag: &EntryDrag, window, cx| {
                cx.stop_propagation();
                this.vault_order.dragging_item = false;
                let target = drag.target;
                if drag.screen != cx.weak_entity()
                    || target.vault == id
                    || this.busy_with_form(cx)
                    || this.item_account(target.id) != drag.account
                    || this.origins.items.get(&target.id) != this.origins.vaults.get(&id)
                    || !this.collections.shows(id)
                    || !this.collections.shows(target.vault)
                    || this.icons.saving.contains(&target.id)
                {
                    return;
                }
                let destination = this.with_item(target.id, |store| {
                    let source = target.read(store)?;
                    if source.deleted {
                        return Err(Error::ItemNotFound);
                    }
                    destinations(store, &source, Move)?
                        .into_iter()
                        .find(|dest| dest.id == id)
                        .ok_or(Error::AccessDenied)
                });
                match destination {
                    Err(err) => this.refused(err, cx),
                    Ok(dest) => {
                        this.popover = None;
                        this.select_item(target.id, cx);
                        window.focus(&this.focus, cx);
                        this.modal = Some(Modal::Item(Box::new(Dialog {
                            target,
                            action: Move,
                            choices: vec![dest],
                            chosen: Some(0),
                            history: vec![],
                        })));
                        cx.notify();
                    }
                }
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::{MainScreen, Modal, Snapshot};
    use gpui_kit::{
        AppContext as _, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px,
    };

    #[gpui_kit::test]
    fn drag_and_editor_move_only_the_requested_item(cx: &mut TestAppContext) {
        cx.update(gpui_kit::component::init);
        let (_dir, store, _) = super::super::tests::fixture();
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
        let (entry, other, origin, destination, count) = screen.read_with(cx, |view, cx| {
            let rows = view.visible_items(cx);
            let origin = rows[0].vault_id;
            let destination = view.vaults.iter().position(|v| v.id != origin).unwrap();
            (rows[0].id, rows[1].id, origin, destination, rows.len())
        });
        screen.update_in(cx, |s, _, cx| s.select_item(entry, cx));
        cx.run_until_parked();
        let start = cx.debug_bounds("active-entry-row").unwrap().center();
        let end = cx
            .debug_bounds(["vault-row-0", "vault-row-1", "vault-row-2"][destination])
            .unwrap()
            .center();
        let mods = Modifiers::none();
        let button = MouseButton::Left;
        let drag = |cx: &mut VisualTestContext| {
            cx.simulate_mouse_down(start, button, mods);
            cx.simulate_mouse_move(start + point(px(9.), px(0.)), button, mods);
            cx.simulate_mouse_move(end, button, mods);
            cx.run_until_parked();
        };
        screen.update_in(cx, |s, _, cx| s.select_item(other, cx));
        drag(cx);
        cx.simulate_keystrokes("escape");
        cx.simulate_mouse_up(end, button, mods);
        cx.run_until_parked();
        screen.read_with(cx, |s, _| assert!(s.modal.is_none()));
        drag(cx);
        cx.simulate_mouse_up(end, button, mods);
        cx.run_until_parked();
        screen.read_with(cx, |s, _| {
            let Some(Modal::Item(dialog)) = &s.modal else {
                panic!("missing drop confirmation")
            };
            assert_eq!(dialog.target.id, entry);
        });
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        screen.update_in(cx, |s, _, cx| {
            assert!(s.modal.is_none());
            s.nav = super::Nav::Vault(origin);
            cx.notify();
        });
        cx.run_until_parked();
        screen.update_in(cx, |s, _, cx| s.select_item(entry, cx));
        cx.run_until_parked();
        let from = cx.debug_bounds("active-entry-row").unwrap().center();
        cx.simulate_mouse_down(from, button, mods);
        cx.simulate_mouse_move(from + point(px(9.), px(0.)), button, mods);
        cx.simulate_mouse_move(end, button, mods);
        cx.run_until_parked();
        cx.simulate_mouse_up(end, button, mods);
        cx.run_until_parked();
        let dest = screen.read_with(cx, |s, _| {
            let Some(Modal::Item(dialog)) = &s.modal else {
                panic!("drop must request confirmation")
            };
            assert_eq!(dialog.target.id, entry);
            assert_eq!(
                dialog.choices[dialog.chosen.unwrap()].id,
                s.vaults[destination].id
            );
            assert_eq!(s.vault.store().get_item(entry).unwrap().vault_id, origin);
            s.vaults[destination].id
        });
        let click = |cx: &mut VisualTestContext, selector: &'static str| {
            let bounds = cx
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("missing {selector}"));
            cx.simulate_click(bounds.center(), mods);
            cx.run_until_parked();
        };
        click(cx, "item-confirm");
        let (moved, index) = screen.update_in(cx, |s, w, cx| {
            let item = s.detail.clone().unwrap();
            assert_eq!(item.vault_id, dest);
            assert!(s.nav == super::Nav::Vault(dest));
            assert_ne!(item.id, entry);
            assert!(s.vault.store().get_item(other).is_ok());
            let index = s
                .visible_vault_indices()
                .iter()
                .position(|i| s.vaults[*i].id == origin)
                .unwrap();
            let id = item.id;
            s.open_editor(item.kind, Some(item), w, cx);
            (id, index)
        });
        cx.run_until_parked();
        let picker = |cx: &mut VisualTestContext| {
            click(cx, "editor-vault-picker");
            click(
                cx,
                ["editor-vault-0", "editor-vault-1", "editor-vault-2"][index],
            );
        };
        picker(cx);
        screen.read_with(cx, |s, cx| {
            let Some(Modal::Editor(editor)) = &s.modal else {
                panic!("expected editor")
            };
            assert_eq!(editor.read(cx).request(cx).vault_id, origin);
            assert_eq!(s.vault.store().get_item(moved).unwrap().vault_id, dest);
        });
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        screen.update_in(cx, |s, window, cx| {
            assert!(s.modal.is_none());
            let item = s.vault.store().get_item(moved).unwrap();
            assert_eq!(item.vault_id, dest);
            s.open_editor(item.kind, Some(item), window, cx);
            let Some(Modal::Editor(editor)) = &s.modal else {
                panic!("expected editor")
            };
            editor.update(cx, |form, cx| form.type_in("title", "Revised", window, cx));
        });
        cx.run_until_parked();
        picker(cx);
        click(cx, "editor-save");
        screen.read_with(cx, |s, cx| {
            assert!(s.modal.is_none());
            let item = s.detail.as_ref().unwrap();
            assert_eq!(item.vault_id, origin);
            assert_eq!(item.title, "Revised");
            assert!(s.vault.store().get_item(moved).is_err());
            assert!(s.nav == super::Nav::Vault(origin));
            assert!(s.visible_items(cx).iter().any(|row| row.id == item.id));
            assert_eq!(s.items.len(), count);
        });
    }
}
