use super::*;
use std::time::Instant;

const STRIDE: f32 = 36.; // 34 px row and 2 px gap
const SLIDE: Duration = Duration::from_millis(150);

pub(super) struct VaultOrder {
    ids: Vec<Uuid>,
    confirmed: Vec<Uuid>,
    writer: Option<Task<()>>,
    pub(super) scroll: ScrollHandle,
    list: ScrollHandle,
    preview: Option<Preview>,
    pub(super) dragging_item: bool,
}

impl Drop for VaultOrder {
    fn drop(&mut self) {
        // A lock or account switch should not cancel a pending preferences write.
        if let Some(task) = self.writer.take() {
            task.detach();
        }
    }
}

struct Preview {
    ids: Vec<Uuid>,
    from: usize,
    to: usize,
    starts: Vec<f32>,
    since: Instant,
}

impl Preview {
    fn new(ids: Vec<Uuid>, from: usize) -> Self {
        Self {
            starts: (0..ids.len()).map(|i| i as f32).collect(),
            ids,
            from,
            to: from,
            since: Instant::now(),
        }
    }

    fn slot(&self, index: usize, now: Instant) -> f32 {
        if index == self.from {
            return self.to as f32;
        }
        let end = if self.from < index && index <= self.to {
            index - 1
        } else if self.to <= index && index < self.from {
            index + 1
        } else {
            index
        } as f32;
        let progress = (now.duration_since(self.since).as_secs_f32() / SLIDE.as_secs_f32()).min(1.);
        end + (self.starts[index] - end) * (1. - progress).powi(3)
    }

    fn move_to(&mut self, to: usize, now: Instant) {
        if self.to != to {
            // Start from the interpolated positions, even on a quick change of direction.
            self.starts = (0..self.ids.len()).map(|i| self.slot(i, now)).collect();
            self.since = now;
            self.to = to;
        }
    }
}

impl VaultOrder {
    pub(super) fn new(ids: Vec<Uuid>) -> Self {
        Self {
            confirmed: ids.clone(),
            ids,
            writer: None,
            scroll: ScrollHandle::new(),
            list: ScrollHandle::new(),
            preview: None,
            dragging_item: false,
        }
    }

    pub(super) fn cancel(&mut self, window: &mut Window, cx: &mut Context<MainScreen>) -> bool {
        (self.preview.take().is_some() || std::mem::take(&mut self.dragging_item)) && cx.stop_active_drag(window)
    }

    // Use fixed slots for hit testing. The animated rows can be between two slots.
    fn target(&self, position: Point<Pixels>, count: usize) -> Option<usize> {
        let bounds = self.list.bounds();
        if count == 0 || !bounds.contains(&position) || !self.scroll.bounds().contains(&position) {
            return None;
        }
        Some(((f32::from(position.y - bounds.top()) / STRIDE) as usize).min(count - 1))
    }

    fn scroll_at_edge(&self, position: Point<Pixels>, window: &Window) {
        let viewport = self.scroll.bounds();
        let bounds = self.list.bounds();
        let mut offset = self.scroll.offset();
        let delta = if position.y < viewport.top() + px(22.) && bounds.top() < viewport.top() {
            px(5.).min(viewport.top() - bounds.top())
        } else if position.y > viewport.bottom() - px(22.) && bounds.bottom() > viewport.bottom() {
            -px(5.).min(bounds.bottom() - viewport.bottom())
        } else {
            return;
        };
        offset.y += delta;
        self.scroll.set_offset(offset);
        window.request_animation_frame();
    }

    // Replace only visible slots. A filtered collection must not move hidden vaults.
    fn reorder(&mut self, all: &[VaultRow], mut visible: Vec<Uuid>, from: usize, to: usize) {
        let mut known = HashSet::new();
        self.ids.retain(|id| known.insert(*id));
        self.ids
            .extend(all.iter().map(|row| row.id).filter(|id| known.insert(*id)));
        let slots: HashSet<_> = visible.iter().copied().collect();
        let moved = visible.remove(from);
        visible.insert(to, moved);
        for (slot, id) in self
            .ids
            .iter_mut()
            .filter(|id| slots.contains(*id))
            .zip(visible)
        {
            *slot = id;
        }
    }
}

pub(super) fn leading(vault: &VaultRow) -> AnyElement {
    match &vault.icon {
        Some(image) => img(image.clone())
            .size(px(20.))
            .flex_none()
            .into_any_element(),
        None => icon(paths::LOCK, 15., secondary_color()).into_any_element(),
    }
}

#[derive(Clone)]
struct VaultDrag {
    screen: WeakEntity<MainScreen>,
    id: Uuid,
}

impl Render for VaultDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let row = self.screen.upgrade().and_then(|screen| {
            let screen = screen.read(cx);
            let vault = screen.vaults.iter().find(|row| row.id == self.id)?;
            Some(MainScreen::nav_row(
                "moving-vault",
                leading(vault),
                screen.vault_label(vault),
                true,
            ))
        });
        div()
            .w(px(184.))
            .rounded(px(8.))
            .bg(rgb(surface_color()))
            .shadow(crate::ui::shadow(4., 12., 0.16))
            .children(row)
    }
}

impl MainScreen {
    pub(super) fn visible_vault_indices(&self) -> Vec<usize> {
        let ranks: HashMap<_, _> = self
            .vault_order
            .ids
            .iter()
            .enumerate()
            .map(|(i, id)| (*id, i))
            .collect();
        let mut indices: Vec<_> = (0..self.vaults.len())
            .filter(|&i| self.collections.shows(self.vaults[i].id))
            .collect();
        indices.sort_by_key(|&i| ranks.get(&self.vaults[i].id).copied().unwrap_or(usize::MAX));
        indices
    }

    fn visible_vault_ids(&self) -> Vec<Uuid> {
        self.visible_vault_indices()
            .into_iter()
            .map(|i| self.vaults[i].id)
            .collect()
    }

    pub(super) fn draggable_vault(
        &self,
        row: Stateful<Div>,
        vault: &VaultRow,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        row.on_drag(
            VaultDrag {
                screen: cx.weak_entity(),
                id: vault.id,
            },
            |drag, _, _, cx| {
                drag.screen
                    .update(cx, |screen, cx| {
                        let ids = screen.visible_vault_ids();
                        if let Some(from) = ids.iter().position(|&id| id == drag.id) {
                            screen.vault_order.preview = Some(Preview::new(ids, from));
                            cx.notify();
                        }
                    })
                    .ok();
                cx.new(|_| drag.clone())
            },
        )
    }

    pub(super) fn vault_layout(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<(usize, Pixels, bool)> {
        let indices = self.visible_vault_indices();
        let order = &mut self.vault_order;
        if let Some(preview) = &order.preview {
            if !cx.has_active_drag() {
                order.preview = None;
            } else if !preview
                .ids
                .iter()
                .copied()
                .eq(indices.iter().map(|&i| self.vaults[i].id))
            {
                order.cancel(window, cx);
            }
        }
        if order.dragging_item {
            if cx.has_active_drag() {
                let position = window.mouse_position();
                if order.target(position, indices.len()).is_some() {
                    order.scroll_at_edge(position, window);
                }
            } else {
                order.dragging_item = false;
            }
        }
        let now = Instant::now();
        if order.preview.is_some() {
            let position = window.mouse_position();
            let target = order.target(position, indices.len());
            if target.is_some() {
                order.scroll_at_edge(position, window);
            }
            if let Some(preview) = &mut order.preview {
                preview.move_to(target.unwrap_or(preview.from), now);
                if now.duration_since(preview.since) < SLIDE {
                    window.request_animation_frame();
                }
            }
        }
        indices
            .into_iter()
            .enumerate()
            .map(|(slot, index)| {
                let (y, dragged) = order.preview.as_ref().map_or((slot as f32, false), |p| {
                    (p.slot(slot, now), slot == p.from)
                });
                (index, px(y * STRIDE), dragged)
            })
            .collect()
    }

    pub(super) fn vault_list(&self, count: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("vault-list")
            .relative()
            .flex_none()
            .h(px((count as f32 * STRIDE - 2.).max(0.)))
            .track_scroll(&self.vault_order.list)
            .on_drag_move(cx.listener(|_, _: &DragMoveEvent<VaultDrag>, _, cx| cx.notify()))
            .on_drop(cx.listener(|this, drag: &VaultDrag, window, cx| {
                let Some(preview) = this.vault_order.preview.take() else {
                    return;
                };
                cx.notify();
                let Some(to) = this
                    .vault_order
                    .target(window.mouse_position(), preview.ids.len())
                else {
                    return;
                };
                if preview.from == to
                    || preview.ids[preview.from] != drag.id
                    || preview.ids != this.visible_vault_ids()
                {
                    return;
                }
                this.vault_order
                    .reorder(&this.vaults, preview.ids, preview.from, to);
                this.save_vault_order(cx);
            }))
    }

    fn save_vault_order(&mut self, cx: &mut Context<Self>) {
        let Some(engine) = self.engine.clone() else {
            return;
        };
        let ids = self.vault_order.ids.clone();
        let previous = self.vault_order.writer.take();
        self.vault_order.writer = Some(cx.spawn(async move |this, cx| {
            if let Some(previous) = previous {
                previous.await;
            }
            let order = ids.clone();
            let saved = cx
                .background_executor()
                .spawn(async move {
                    crate::settings_page::edit_settings(&engine, |settings| {
                        settings.sidebar_vault_order = order;
                    })
                })
                .await;
            this.update(cx, |screen, cx| match saved {
                Ok(_) => screen.vault_order.confirmed = ids,
                Err(message) => {
                    if screen.vault_order.ids == ids {
                        screen
                            .vault_order
                            .ids
                            .clone_from(&screen.vault_order.confirmed);
                        screen.show_toast(message.into(), cx);
                        cx.notify();
                    }
                }
            })
            .ok();
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::{Instant, MainScreen, Nav, Preview, SLIDE, Snapshot, Uuid, VaultOrder, VaultRow};
    use gpui_kit::{
        AppContext as _, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext,
        point, px,
    };

    #[test]
    fn crossing_and_reversing_never_snap_the_neighbors() {
        let ids = (1..=4).map(Uuid::from_u128).collect();
        let mut preview = Preview::new(ids, 1);
        let start = Instant::now();
        preview.move_to(3, start);
        let middle = start + SLIDE / 2;
        let moving = preview.slot(2, middle);
        assert!(moving > 1. && moving < 2.);
        assert_eq!(preview.slot(3, start + SLIDE), 2.);
        preview.move_to(0, middle);
        assert_eq!(preview.slot(2, middle), moving);
        assert_eq!(preview.slot(2, middle + SLIDE), 2.);
        assert_eq!(preview.slot(0, middle + SLIDE), 1.);
    }

    #[test]
    fn hidden_accounts_and_filtered_vaults_keep_their_slots() {
        let [first, hidden, last, closed, new] = [1, 2, 3, 4, 5].map(Uuid::from_u128);
        let mut order = VaultOrder::new(vec![first, closed, hidden, last]);
        let rows = [first, hidden, last, new].map(|id| VaultRow {
            id,
            name: "Example".into(),
            icon: None,
            personal: false,
            shared: false,
            writable: true,
            agents: vault_core::AgentAccess::None,
        });
        order.reorder(&rows, vec![first, last, new], 2, 0);
        assert_eq!(order.ids, [new, closed, hidden, first, last]);
    }

    #[gpui_kit::test]
    fn mouse_drag_reorders_only_the_sidebar_and_can_be_cancelled(cx: &mut TestAppContext) {
        use std::{cell::RefCell, rc::Rc};
        cx.update(gpui_kit::component::init);
        let dir = tempfile::tempdir().unwrap();
        let store =
            crate::demo::open_demo_vault(&dir.path().join("vault.db"), "correct horse").unwrap();
        let snapshot = Snapshot::read(store).unwrap();
        let slot = Rc::new(RefCell::new(None));
        let capture = slot.clone();
        let (_root, cx) = cx.add_window_view(move |window, cx| {
            let screen = cx.new(|cx| MainScreen::new(snapshot, window, cx));
            *capture.borrow_mut() = Some(screen.clone());
            gpui_kit::component::Root::new(screen, window, cx)
        });
        let screen = slot.borrow().clone().unwrap();
        cx.run_until_parked();
        let order = |cx: &mut VisualTestContext| screen.read_with(cx, |s, _| s.visible_vault_ids());
        let initial = order(cx);
        let [first, second, third] = initial[..] else {
            panic!("expected three demo vaults")
        };
        let center = |cx: &mut VisualTestContext, id| {
            let index = initial.iter().position(|&item| item == id).unwrap();
            cx.debug_bounds(["vault-row-0", "vault-row-1", "vault-row-2"][index])
                .unwrap()
                .center()
        };
        let start = center(cx, first);
        let end = center(cx, third);
        let button = MouseButton::Left;
        let mods = Modifiers::none();
        let drag = |cx: &mut VisualTestContext, at: Point<Pixels>, to| {
            cx.simulate_mouse_down(at, button, mods);
            cx.simulate_mouse_move(at + point(px(7.), px(0.)), button, mods);
            cx.simulate_mouse_move(to, button, mods);
            cx.run_until_parked();
        };
        let middle = center(cx, second);
        cx.simulate_click(middle, mods);
        drag(cx, start, end);
        screen.read_with(cx, |s, _| {
            assert_eq!(s.vault_order.preview.as_ref().unwrap().to, 2);
            assert!(s.nav == Nav::Vault(second));
        });
        assert_eq!(order(cx), initial);
        cx.simulate_mouse_up(end, button, mods);
        cx.run_until_parked();
        assert_eq!(order(cx), [second, third, first]);
        assert_eq!(center(cx, first), end);
        screen.read_with(cx, |s, _| {
            assert_eq!(s.vaults[0].id, first);
            assert!(s.nav == Nav::Vault(second));
        });
        drag(cx, end, start);
        cx.simulate_keystrokes("escape");
        cx.simulate_mouse_up(start, button, mods);
        assert_eq!(order(cx), [second, third, first]);
        let outside = point(px(320.), start.y);
        drag(cx, end, outside);
        cx.simulate_mouse_up(outside, button, mods);
        cx.run_until_parked();
        assert_eq!(order(cx), [second, third, first]);
        assert_eq!(center(cx, first), end);
        drag(cx, end, start);
        cx.simulate_mouse_up(start, button, mods);
        assert_eq!(order(cx), initial);
    }
}
