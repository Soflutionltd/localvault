//! The pieces the vault, sharing and import screens are built from, copied from the web build's
//! `.section-card`, `.segmented`, `.member-row`, `.compact-modal` and `.btn`, and the one way
//! they all reach the backend: off the window's thread.

use std::sync::Arc;

use gpui_kit::component::input::{InputState, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::editor::bare_input;
use crate::settings::Settings;
use crate::share_data::{Backend, NO_BACKEND};
use crate::ui::{
    accent_color, accent_hover_color, surface_color, subtle_color, window_color, BORDER_ALPHA, BORDER_STRONG_ALPHA, ButtonTone, danger_color, FONT_MONO,
    FONT_SANS, HOVER_ALPHA, ink_color, secondary_color, tertiary_color, neutral_tint, icon, modal_shadow, paths, rgba_hex, shadow,
};

/// The share glyph of the web build's `ICONS.share`.
pub const SHARE_ICON: &str = "M4 12v7a1 1 0 0 0 1 1h14a1 1 0 0 0 1-1v-7M16 6l-4-4-4 4M12 2v14";

/// Runs `work` on the backend off the window's thread, then hands its answer to `done` on the
/// screen that asked, if it is still there.
pub fn in_background<T: 'static, R: Send + 'static>(
    backend: Option<Backend>,
    window: &mut Window,
    cx: &mut Context<T>,
    work: impl FnOnce(&Backend) -> Result<R, String> + Send + 'static,
    done: impl FnOnce(&mut T, Result<R, String>, &mut Window, &mut Context<T>) + 'static,
) {
    let working = cx.background_spawn(async move {
        match backend {
            Some(backend) => work(&backend),
            None => Err(NO_BACKEND.to_string()),
        }
    });
    cx.spawn_in(window, async move |this, cx| {
        let answer = working.await;
        this.update_in(cx, |this, window, cx| {
            done(this, answer, window, cx);
            cx.notify();
        })
        .ok();
    })
    .detach();
}

/// Whether this computer speaks French first: the invitation messages follow it, as the web
/// build follows `navigator.language`.
#[cfg(target_os = "macos")]
pub fn system_is_french() -> bool {
    objc2_foundation::NSLocale::preferredLanguages()
        .iter()
        .next()
        .is_some_and(|language| language.to_string().to_lowercase().starts_with("fr"))
}

#[cfg(not(target_os = "macos"))]
pub fn system_is_french() -> bool {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()))
        .is_some_and(|language| language.to_lowercase().starts_with("fr"))
}

/// `copiedToast()`: what was copied, and when the clipboard forgets it.
pub fn copied_toast(label: &str) -> String {
    let settings = Settings::load();
    if settings.clipboard_clear_enabled && settings.clipboard_clear_seconds > 0 {
        format!("{label} copié · effacé dans {} s.", settings.clipboard_clear_seconds)
    } else {
        format!("{label} copié.")
    }
}

/// `.btn` in the tones of `small_button`, with a label made at run time. `small` is `.btn-sm`.
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, tone: ButtonTone, small: bool) -> Stateful<Div> {
    let base = div()
        .id(id)
        .h(px(if small { 29. } else { 34. }))
        .px(px(if small { 10. } else { 14. }))
        .flex_none()
        .rounded(px(if small { 8. } else { 10. }))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(if small { 12.5 } else { 13. }))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .child(label.into());
    match tone {
        ButtonTone::Primary => base.bg(rgb(accent_color())).text_color(rgb(0xffffff)).shadow(shadow(1., 2., 0.12)).hover(|style| style.bg(rgb(accent_hover_color()))),
        ButtonTone::Secondary => base
            .bg(rgb(surface_color()))
            .text_color(rgb(ink_color()))
            .border_1()
            .border_color(neutral_tint(BORDER_STRONG_ALPHA))
            .shadow(shadow(1., 3., 0.05))
            .hover(|style| style.bg(rgb(crate::ui::hover_color()))),
        ButtonTone::Danger => base.bg(rgba_hex(danger_color(), 0.1)).text_color(rgb(danger_color())).hover(|style| style.bg(rgba_hex(danger_color(), 0.16))),
        ButtonTone::Ghost => base.text_color(rgb(secondary_color())).hover(|style| style.bg(neutral_tint(HOVER_ALPHA)).text_color(rgb(ink_color()))),
    }
}

/// `.section-card`.
pub fn section_card() -> Div {
    div()
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(13.))
        .py(px(18.))
        .px(px(20.))
        .rounded(px(14.))
        .bg(rgb(surface_color()))
        .border_1()
        .border_color(neutral_tint(BORDER_ALPHA))
        .shadow(shadow(1., 3., 0.05))
}

/// `.section-card h3`.
pub fn card_title(text: impl Into<SharedString>) -> Div {
    div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(text.into())
}

/// `.section-desc`.
pub fn description(text: impl Into<SharedString>) -> Div {
    div().mt(px(-4.)).text_size(px(13.)).line_height(relative(1.42)).text_color(rgb(secondary_color())).child(text.into())
}

/// `.sec-note`.
pub fn note(text: impl Into<SharedString>) -> Div {
    div().text_size(px(12.5)).line_height(relative(1.5)).text_color(rgb(secondary_color())).child(text.into())
}

/// `.gate-error` and `.form-error`.
pub fn problem(text: impl Into<SharedString>) -> Div {
    div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(rgb(danger_color())).child(text.into())
}

/// `.field-label`.
pub fn field_label(text: impl Into<SharedString>) -> Div {
    div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(secondary_color())).child(text.into())
}

/// `.actions-row`.
pub fn actions_row() -> Div {
    div().flex().flex_wrap().items_center().gap(px(8.))
}

fn framed() -> Div {
    div().rounded(px(9.)).border_1().border_color(neutral_tint(BORDER_STRONG_ALPHA)).bg(rgb(surface_color()))
}

/// `.input` on one line; a click anywhere in it puts the caret there.
pub fn input_box(id: impl Into<ElementId>, state: &Entity<InputState>, mono: bool) -> Stateful<Div> {
    let focused = state.clone();
    let input = bare_input(state, 13.5, 22.);
    framed()
        .id(id)
        .h(px(34.))
        .px(px(11.))
        .flex()
        .items_center()
        .cursor_text()
        .child(if mono { input.font_family(FONT_MONO) } else { input })
        .on_click(move |_, window, cx| focused.update(cx, |state, cx| state.focus(window, cx)))
}

/// `.input` on several lines, in the monospaced face the web build gives what is pasted.
pub fn area_box(state: &Entity<TextareaState>, mono: bool) -> Div {
    let (font, size) = if mono { (FONT_MONO, 12.5) } else { (FONT_SANS, 13.5) };
    framed().py(px(2.)).child(Textarea::new(state).appearance(false).text_size(px(size)).text_color(rgb(ink_color())).font_family(font))
}

/// A text the person only reads and copies: an identity card, an invitation.
pub fn read_only_text(text: impl Into<SharedString>) -> Div {
    framed()
        .py(px(8.))
        .px(px(11.))
        .bg(rgb(subtle_color()))
        .font_family(FONT_MONO)
        .text_size(px(11.5))
        .line_height(relative(1.4))
        .text_color(rgb(ink_color()))
        .child(text.into())
}

/// `.qr-box` around a QR code the backend drew as SVG.
pub fn qr_box(svg: &Arc<Image>, size: f32) -> Div {
    div()
        .flex_none()
        .p(px(14.))
        .rounded(px(14.))
        .bg(rgb(0xffffff))
        .border_1()
        .border_color(neutral_tint(BORDER_ALPHA))
        .child(img(svg.clone()).size(px(size)).flex_none())
}

pub fn svg_picture(svg: &str) -> Arc<Image> {
    Arc::new(Image::from_bytes(ImageFormat::Svg, svg.as_bytes().to_vec()))
}

/// `.segmented`: the track; fill it with [`segment`].
pub fn segmented() -> Div {
    div().flex_none().flex().gap(px(2.)).p(px(3.)).rounded(px(9.)).bg(rgb(subtle_color()))
}

pub fn segment(id: impl Into<ElementId>, label: impl Into<SharedString>, active: bool) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(29.))
        .px(px(12.))
        .rounded(px(7.))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .map(|segment| {
            if active {
                segment.bg(rgb(surface_color())).text_color(rgb(ink_color())).shadow(shadow(1., 3., 0.12))
            } else {
                segment.text_color(rgb(secondary_color())).hover(|style| style.text_color(rgb(ink_color())))
            }
        })
        .child(label.into())
}

/// `.switch`: the track and its knob.
pub fn switch(on: bool) -> Div {
    div()
        .w(px(38.))
        .h(px(22.))
        .flex_none()
        .relative()
        .rounded_full()
        .bg(if on { rgb(0x34c759).into() } else { rgba_hex(0x787880, 0.28) })
        .child(
            div()
                .absolute()
                .top(px(2.))
                .left(px(if on { 18. } else { 2. }))
                .size(px(18.))
                .rounded_full()
                .bg(rgb(0xffffff))
                .shadow(shadow(1., 3., 0.24)),
        )
}

/// `createSwitchRow()`: a title, what it means, and the switch. A row that cannot be changed
/// is faded.
pub fn switch_row(id: impl Into<ElementId>, title: impl Into<SharedString>, detail: impl Into<SharedString>, on: bool, enabled: bool) -> Stateful<Div> {
    let detail = detail.into();
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(14.))
        .py(px(8.))
        .when(!enabled, |row| row.opacity(0.55))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).child(title.into()))
                .when(!detail.is_empty(), |text| text.child(div().text_size(px(12.)).text_color(rgb(secondary_color())).child(detail))),
        )
        .child(switch(on))
}

/// `.member-row`: who on the left, what can be done on the right; ruled off from the row above.
pub fn member_row(first: bool) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .py(px(10.))
        .when(!first, |row| row.border_t_1().border_color(neutral_tint(BORDER_ALPHA)))
}

/// `.member-info`: a name and one or more lines under it.
pub fn member_info(name: impl Into<SharedString>, lines: impl IntoIterator<Item = SharedString>) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).child(name.into()))
        .children(lines.into_iter().map(|line| div().text_size(px(12.)).text_color(rgb(secondary_color())).child(line)))
}

/// A `<select>`: its closed face, which shows the choice made.
pub fn select_face(id: impl Into<ElementId>, shown: impl Into<SharedString>, open: bool) -> Stateful<Div> {
    framed()
        .id(id)
        .h(px(34.))
        .pl(px(11.))
        .pr(px(8.))
        .gap(px(6.))
        .flex()
        .items_center()
        .text_size(px(13.5))
        .hover(|style| style.bg(rgb(crate::ui::hover_color())))
        .when(open, |face| face.border_color(rgb(accent_color())))
        .child(div().flex_1().min_w_0().truncate().child(shown.into()))
        .child(icon(paths::CHEVRON_DOWN, 13., tertiary_color()))
}

/// A `<select>` unfolded: the list its choices go in, right under its face.
pub fn select_list() -> Div {
    framed().p(px(4.)).flex().flex_col().gap(px(1.))
}

pub fn select_option(id: impl Into<ElementId>, label: impl Into<SharedString>, chosen: bool) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(30.))
        .px(px(8.))
        .gap(px(8.))
        .rounded(px(7.))
        .flex()
        .items_center()
        .text_size(px(13.))
        .hover(|style| style.bg(neutral_tint(HOVER_ALPHA)))
        .child(div().size(px(15.)).flex_none().when(chosen, |slot| slot.child(icon(paths::CHECK, 15., accent_color()))))
        .child(div().flex_1().min_w_0().truncate().child(label.into()))
}

/// A check box or a radio button with its sentence: `.import-radio`.
pub fn tick_row(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool, round: bool) -> Stateful<Div> {
    let mark = div()
        .size(px(16.))
        .mt(px(1.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .map(|mark| if round { mark.rounded_full() } else { mark.rounded(px(4.)) })
        .map(|mark| if on { mark.bg(rgb(accent_color())) } else { mark.border_1().border_color(neutral_tint(0.3)).bg(rgb(surface_color())) })
        .when(on && !round, |mark| mark.child(icon(paths::CHECK, 12., 0xffffff)))
        .when(on && round, |mark| mark.child(div().size(px(6.)).rounded_full().bg(rgb(0xffffff))));
    div()
        .id(id)
        .flex()
        .items_start()
        .gap(px(9.))
        .text_size(px(13.))
        .line_height(relative(1.4))
        .child(mark)
        .child(div().flex_1().min_w_0().child(label.into()))
}

/// `.modal-backdrop`: a veil over what is underneath, which takes every click.
pub fn backdrop(id: impl Into<ElementId>) -> Stateful<Div> {
    div().id(id).absolute().top_0().left_0().size_full().occlude().bg(crate::ui::rgba_hex(0, 0.36)).flex().items_center().justify_center().font_family(FONT_SANS).text_color(rgb(ink_color()))
}

/// `.compact-modal`.
pub fn compact_modal(width: f32) -> Div {
    div()
        .occlude()
        .w(px(width))
        .max_h(relative(0.9))
        .flex()
        .flex_col()
        .gap(px(16.))
        .py(px(20.))
        .px(px(22.))
        .rounded(px(16.))
        .bg(rgb(surface_color()))
        .shadow(modal_shadow())
        .text_size(px(14.))
        .line_height(relative(1.45))
}

/// `.compact-modal-head h2`.
pub fn modal_title(text: impl Into<SharedString>) -> Div {
    div().text_size(px(17.)).font_weight(FontWeight::BOLD).child(text.into())
}

/// A page over the whole window: `toolHeader()` then the cards, in a column 660 px wide that
/// scrolls.
pub fn page(id: &'static str, focus: &FocusHandle, wide: bool, content: Div) -> Stateful<Div> {
    div()
        .id(id)
        .size_full()
        .track_focus(focus)
        .font_family(FONT_SANS)
        .text_size(px(14.))
        .line_height(relative(1.45))
        .bg(rgb(window_color()))
        .text_color(rgb(ink_color()))
        // A click here is not a click outside a menu of the screen underneath.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .overflow_y_scroll()
        .pt(px(46.))
        .pb(px(40.))
        .px(px(28.))
        .child(content.w_full().max_w(px(if wide { 780. } else { 660. })).mx_auto().flex().flex_col().gap(px(18.)))
}

/// `toolHeader()`: a title, what the page is for, and the way out on the right.
pub fn page_header(title: impl Into<SharedString>, subtitle: impl Into<SharedString>, close: Stateful<Div>) -> Div {
    let subtitle = subtitle.into();
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(16.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().text_size(px(22.)).font_weight(FontWeight::BOLD).line_height(relative(1.2)).child(title.into()))
                .when(!subtitle.is_empty(), |head| head.child(div().mt(px(2.)).text_size(px(13.)).text_color(rgb(secondary_color())).child(subtitle))),
        )
        .child(close)
}
