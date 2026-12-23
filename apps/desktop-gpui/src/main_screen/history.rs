//! A short history per unlocked window. Entries store identifiers, never decrypted records.
use super::*;

#[derive(Clone, PartialEq, Eq)]
struct Place {
    tutorials: Option<tutorials::Guide>,
    nav: Nav,
    category: Option<Template>,
    sort: SortMode,
    selected: Option<Uuid>,
    search: SharedString,
    filter: SharedString,
    filtered: bool,
}

#[derive(Default)]
pub(super) struct History {
    back: Vec<Place>,
    forward: Vec<Place>,
}

impl MainScreen {
    fn place(&self, cx: &App) -> Place {
        Place {
            tutorials: self.tutorials,
            nav: self.nav.clone(), category: self.category, sort: self.list_order(), selected: self.selected,
            search: self.search.read(cx).value(), filter: self.filter.read(cx).value(), filtered: self.filter_open,
        }
    }

    pub(super) fn remember_place(&mut self, cx: &App) {
        let place = self.place(cx);
        if self.history.back.last() != Some(&place) {
            if self.history.back.len() >= 64 { self.history.back.remove(0); }
            self.history.back.push(place);
        }
        self.history.forward.clear();
    }

    pub(super) fn navigate(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy_with_form(cx) { return }
        let current = self.place(cx);
        let (source, destination) = if forward { (&mut self.history.forward, &mut self.history.back) }
            else { (&mut self.history.back, &mut self.history.forward) };
        let Some(place) = source.pop() else { return };
        destination.push(current);
        self.close_entry(cx);
        self.popover = None;
        self.nav = match place.nav {
            Nav::General if !self.offers_general() => Nav::All,
            Nav::Vault(id) if !self.collections.shows(id) || !self.vaults.iter().any(|v| v.id == id) => Nav::All,
            other => other,
        };
        self.tutorials = place.tutorials;
        self.category = place.category;
        if self.dated_view() { self.date_sort = place.sort; self.dates_open = true; } else { self.sort = place.sort; }
        self.filter_open = place.filtered;
        self.search.update(cx, |s, cx| s.set_value(place.search, window, cx));
        self.filter.update(cx, |s, cx| s.set_value(place.filter, window, cx));
        if let Some(id) = place.selected && self.visible_items(cx).iter().any(|item| item.id == id) {
            self.select_item(id, cx);
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn arrows(&self, cx: &mut Context<Self>) -> Div {
        let arrow = |forward: bool, enabled: bool| {
            let (id, path) = if forward { ("next-view", paths::ARROW_RIGHT) } else { ("previous-view", paths::ARROW_LEFT) };
            icon_button(id, path, 18., secondary_color())
                .opacity(if enabled { 1. } else { 0.35 })
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .when(enabled, |button| button.on_click(cx.listener(move |this, _, window, cx| this.navigate(forward, window, cx))))
        };
        div().flex().flex_none().items_center().gap(px(2.))
            .child(arrow(false, !self.history.back.is_empty()))
            .child(arrow(true, !self.history.forward.is_empty()))
    }
}
