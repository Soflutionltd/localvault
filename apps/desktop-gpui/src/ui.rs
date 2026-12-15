//! Colours, icons and small pieces shared by the screens, copied from the web build
//! (`apps/desktop/ui/app.css` and `components/atoms/dom.js`) so both look the same.

use std::sync::{Arc, LazyLock};

use gpui_kit::*;
use vault_core::ItemKind;

mod palette;
pub use palette::*;

pub const AMBER: u32 = 0xf59e0b;
pub const SLATE: u32 = 0x64748b;

/// `--bg-hover`, `--bg-active`, `--border` and `--border-strong`: light-theme opacities.
pub const HOVER_ALPHA: f32 = 0.048;
pub const ACTIVE_ALPHA: f32 = 0.075;
pub const BORDER_ALPHA: f32 = 0.085;
pub const BORDER_STRONG_ALPHA: f32 = 0.16;

pub const FONT_SANS: &str = ".SystemUIFont";
/// `ui-monospace` on macOS: the system's own monospaced face (SF Mono).
pub const FONT_MONO: &str = ".AppleSystemUIFontMonospaced";

pub mod paths {
    pub const LOCK_OPEN: &str = "M13 11V6.5a4.5 4.5 0 0 1 9 0V8M4 11h12a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2v-7a2 2 0 0 1 2-2Z";
    pub const LOCK: &str = "M7 11V7a5 5 0 0 1 10 0v4M5 11h14a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-7a2 2 0 0 1 2-2Z";
    pub const TOUCH: &str = "M12 11a2 2 0 0 1 2 2c0 2.5-.6 4.8-1.8 6.8M8.5 13a3.5 3.5 0 0 1 7 0c0 1.8-.3 3.4-.9 4.9M6 12a6 6 0 0 1 12 0c0 2.6-.5 5-1.5 7M12 3a9 9 0 0 1 9 9M3 12a9 9 0 0 1 5-8";
    pub const EYE: &str = "M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7-10-7-10-7Zm10 3a3 3 0 1 0 0-6 3 3 0 0 0 0 6Z";
    pub const EYE_OFF: &str = "M17.9 17.9A10.1 10.1 0 0 1 12 19c-6.4 0-10-7-10-7a18.5 18.5 0 0 1 5.1-5.9M9.9 4.2A9.1 9.1 0 0 1 12 5c6.4 0 10 7 10 7a18.5 18.5 0 0 1-2.2 3.2M1 1l22 22";
    pub const ARROW_RIGHT: &str = "M5 12h14m-6-6 6 6-6 6";
    pub const GRID: &str = "M4 4h7v7H4V4Zm9 0h7v7h-7V4ZM4 13h7v7H4v-7Zm9 0h7v7h-7v-7Z";
    pub const STAR: &str = "M12 2.5 14.9 8.4l6.5.9-4.7 4.6 1.1 6.5L12 17.3 6.2 20.4l1.1-6.5-4.7-4.6 6.5-.9L12 2.5Z";
    pub const USERS: &str = "M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2M9 11a4 4 0 1 0 0-8 4 4 0 0 0 0 8Zm12 10v-2a4 4 0 0 0-3-3.87M16 3.13a4 4 0 0 1 0 7.75";
    pub const CHEVRON_DOWN: &str = "m6 9 6 6 6-6";
    pub const CHEVRON_RIGHT: &str = "m9 6 6 6-6 6";
    pub const SEARCH: &str = "M21 21l-4.3-4.3M11 19a8 8 0 1 0 0-16 8 8 0 0 0 0 16Z";
    pub const PLUS: &str = "M12 5v14M5 12h14";
    pub const SORT: &str = "M3 6h13M3 12h9M3 18h5M17 8v12m0 0-3-3m3 3 3-3";
    pub const FILTER_LIST: &str = "M3 6h14M3 12h10M3 18h6M16 17a3 3 0 1 0 6 0 3 3 0 0 0-6 0Zm5.2 2.2 1.8 1.8";
    pub const LARGE_TYPE: &str = "M4 7V5h16v2M12 5v14M9 19h6";
    pub const ARCHIVE: &str = "M3 5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v3H3V5Zm2 3v11a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8M10 12h4";
    pub const MINUS_CIRCLE: &str = "M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20ZM8 12h8";
    pub const BELL: &str = "M18 8a6 6 0 0 0-12 0c0 7-3 9-3 9h18s-3-2-3-9M13.73 21a2 2 0 0 1-3.46 0";
    pub const SETTINGS: &str = "M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6Zm7.4-1.5a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09a1.65 1.65 0 0 0-1-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09a1.65 1.65 0 0 0 1.51-1 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33h.01a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82v.01a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1Z";
    pub const CODE: &str = "M8 9 4 12l4 3M16 9l4 3-4 3M13.5 6 10.5 18";
    pub const WIFI: &str = "M5 12.6a10 10 0 0 1 14 0M8.5 16.1a5 5 0 0 1 7 0M12 20h.01M2 8.8a15 15 0 0 1 20 0";
    pub const CLOSE: &str = "M18 6 6 18M6 6l12 12";
    pub const TRASH: &str = "M3 6h18M8 6V4a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v2m2 0-1 14a2 2 0 0 1-2 2H9a2 2 0 0 1-2-2L6 6";
    pub const ARROW_LEFT: &str = "M19 12H5m0 0 6 6m-6-6 6-6";
    pub const TAG: &str = "M20.6 13.4 13.4 20.6a2 2 0 0 1-2.8 0L2 12V2h10l8.6 8.6a2 2 0 0 1 0 2.8ZM7 7h.01";
    pub const CHECK: &str = "m5 13 4 4L19 7";
    pub const SHIELD: &str = "M12 3 5 6v6c0 4.6 3 8.1 7 9.5 4-1.4 7-4.9 7-9.5V6l-7-3Z";
    pub const VAULT: &str = "M3 7a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7Zm9 3a2 2 0 1 0 0 4 2 2 0 0 0 0-4Z";
    pub const QR: &str = "M3 3h6v6H3V3Zm12 0h6v6h-6V3ZM3 15h6v6H3v-6Zm12 0h2v2h-2v-2Zm4 0h2v2h-2v-2Zm-4 4h2v2h-2v-2Zm4 0h2v2h-2v-2Zm-2-2h2v2h-2v-2Z";
    pub const IMPORT: &str = "M12 3v12m0 0-4-4m4 4 4-4M4 17v2a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-2";
}

/// GPUI draws an SVG picture at the size written in it, whatever the screen: each one is written
/// at twice the size it is shown at, so it stays sharp on a Retina screen.
const SVG_SCALE: f32 = 2.;

fn svg_image(svg: String, size: f32) -> Img {
    img(Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes())))
        .size(px(size))
        .flex_none()
}

/// The picture of a kind of entry, in relief, drawn with no plate behind it. Fluent Emoji by
/// Microsoft, MIT: the licence sits beside the pictures, which every app of LocalVault shares.
pub fn kind_art(kind: ItemKind, size: f32) -> Img {
    macro_rules! art {
        ($name:literal) => {
            include_bytes!(concat!("../../desktop/ui/assets/kinds/", $name, ".png")).as_slice()
        };
    }
    static ART: LazyLock<[Arc<Image>; 11]> = LazyLock::new(|| {
        [
            art!("login"),
            art!("securenote"),
            art!("card"),
            art!("identity"),
            art!("api"),
            art!("ssh"),
            art!("server"),
            art!("database"),
            art!("wifi"),
            art!("bank"),
            art!("license"),
        ]
        .map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec())))
    });
    let index = match kind {
        ItemKind::Login => 0,
        ItemKind::SecureNote => 1,
        ItemKind::Card => 2,
        ItemKind::Identity => 3,
        ItemKind::Api => 4,
        ItemKind::Ssh => 5,
        ItemKind::Server => 6,
        ItemKind::Database => 7,
        ItemKind::Wifi => 8,
        ItemKind::Bank => 9,
        ItemKind::License => 10,
    };
    img(ART[index].clone()).size(px(size)).flex_none()
}

/// The web build's `icon()`: a 24-unit path stroked at 1.9, drawn at the same size and colour.
pub fn icon(path: &str, size: f32, color: u32) -> Img {
    let drawn = size * SVG_SCALE;
    svg_image(
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="{drawn}" height="{drawn}" viewBox="0 0 24 24" fill="none" stroke="#{color:06x}" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="{path}"/></svg>"##
        ),
        size,
    )
}

/// `createPasskeyGlyphSvg()`: a person with a key, filled.
pub fn passkey_glyph(size: f32, color: u32) -> Img {
    let drawn = size * SVG_SCALE;
    svg_image(
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="{drawn}" height="{drawn}" viewBox="0 0 24 24" fill="#{color:06x}"><circle cx="9" cy="7.5" r="3.6"/><path d="M2.75 18.8c0-3.25 2.75-5.55 6.25-5.55 1.55 0 2.95.44 4.02 1.2a4.6 4.6 0 0 0-1.15 4.35H2.75Z"/><path d="M17.2 11.4a3.3 3.3 0 1 0 2.02 5.9l1.03 1.03a.85.85 0 0 0 1.2 0l.75-.75a.85.85 0 0 0 0-1.2l-.38-.38.35-.35a.85.85 0 0 0 0-1.2l-.72-.72a3.3 3.3 0 0 0-4.25-2.33Zm.1 4.4a1.2 1.2 0 1 1 0-2.4 1.2 1.2 0 0 1 0 2.4Z"/></svg>"##
        ),
        size,
    )
}

/// The two overlapping discs of a payment network's mark: the left one red, the right one in
/// `right`, and the lens where they meet in `both`.
pub fn card_discs(right: u32, both: u32, size: f32) -> Img {
    let drawn = size * SVG_SCALE;
    svg_image(
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="{drawn}" height="{drawn}" viewBox="0 0 24 24"><circle cx="7.5" cy="12" r="7.5" fill="#eb001b"/><circle cx="16.5" cy="12" r="7.5" fill="#{right:06x}"/><path d="M12 6a7.5 7.5 0 0 1 0 12a7.5 7.5 0 0 1 0-12Z" fill="#{both:06x}"/></svg>"##
        ),
        size,
    )
}

/// `makeRingSvg()`: a faint track and an arc that covers `ratio` of the circle, from the top.
pub fn ring(ratio: f32, color: u32, track: u32, size: f32) -> Img {
    let circumference = 2. * std::f32::consts::PI * 7.;
    let offset = circumference * (1. - ratio.clamp(0., 1.));
    let drawn = size * SVG_SCALE;
    svg_image(
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="{drawn}" height="{drawn}" viewBox="0 0 20 20"><circle cx="10" cy="10" r="7" fill="none" stroke="#{track:06x}" stroke-opacity="0.16" stroke-width="2.6"/><circle cx="10" cy="10" r="7" fill="none" stroke="#{color:06x}" stroke-width="2.6" stroke-linecap="round" stroke-dasharray="{circumference:.2}" stroke-dashoffset="{offset:.2}" transform="rotate(-90 10 10)"/></svg>"##
        ),
        size,
    )
}

pub fn rgba_hex(color: u32, alpha: f32) -> Hsla {
    let mut value: Hsla = rgb(color).into();
    value.a = alpha;
    value
}

pub fn neutral_tint(alpha: f32) -> Hsla {
    palette::neutral(alpha)
}

/// CSS `letter-spacing` for a short label: GPUI has none, so each character is its own box.
pub fn tracked(text: &str, spacing: f32) -> Div {
    let mut row = div().flex().flex_none();
    for (index, character) in text.chars().enumerate() {
        let glyph = if character == ' ' { '\u{a0}' } else { character };
        let mut cell = div().flex_none().child(SharedString::from(glyph.to_string()));
        if index > 0 {
            cell = cell.ml(px(spacing));
        }
        row = row.child(cell);
    }
    row
}

pub fn shadow(y: f32, blur: f32, alpha: f32) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: rgba_hex(0, alpha),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.),
        inset: false,
    }]
}

fn shadow_layer(y: f32, blur: f32, spread: f32, alpha: f32) -> BoxShadow {
    BoxShadow {
        color: rgba_hex(0, alpha),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(spread),
        inset: false,
    }
}

/// `--shadow-modal`: a deep shadow and a hairline around the window.
pub fn modal_shadow() -> Vec<BoxShadow> {
    vec![shadow_layer(28., 80., 0., 0.26), shadow_layer(0., 0., 1., 0.08)]
}

/// `--shadow-popover`.
pub fn popover_shadow() -> Vec<BoxShadow> {
    vec![shadow_layer(14., 36., 0., 0.14), shadow_layer(1., 4., 0., 0.08)]
}

/// `.btn-icon`: a 30 px square that only shows a tint under the pointer.
/// `.col-popover`: the shadow of the menus of the list.
pub fn column_popover_shadow() -> Vec<BoxShadow> {
    vec![shadow_layer(12., 32., 0., 0.16), shadow_layer(2., 6., 0., 0.08)]
}

/// `.setting-group`: the white card a section's rows sit in.
pub(crate) fn settings_card() -> Div {
    div().flex_none().flex().flex_col().rounded(px(12.)).bg(rgb(surface_color())).border_1().border_color(neutral_tint(BORDER_ALPHA))
}

/// Keep the same centered column even when a pane owns its own scroll view.
pub(crate) fn settings_content(id: &'static str, content: Div) -> Stateful<Div> {
    div()
        .id(id)
        .min_w_0()
        .h_full()
        .overflow_y_scroll()
        .pt(px(46.))
        .pb(px(40.))
        .px(px(28.))
        .child(
            content
                .debug_selector(|| "settings-column".into())
                .w_full()
                .max_w(px(680.))
                .mx_auto()
                .flex()
                .flex_col()
                .gap(px(10.)),
        )
}

pub(crate) fn settings_header(title: &'static str, back: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .mb(px(6.))
        .child(
            icon_button("settings-back", paths::ARROW_LEFT, 20., secondary_color())
                .debug_selector(|| "settings-back".into())
                .on_click(back),
        )
        .child(
            div()
                .debug_selector(|| "settings-title".into())
                .text_size(px(22.))
                .font_weight(FontWeight::BOLD)
                .line_height(relative(1.2))
                .child(title),
        )
}

pub fn icon_button(id: impl Into<ElementId>, path: &str, icon_size: f32, color: u32) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(30.))
        .flex_none()
        .rounded(px(8.))
        .flex()
        .items_center()
        .justify_center()
        .hover(|style| style.bg(neutral_tint(HOVER_ALPHA)))
        .child(icon(path, icon_size, color))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ButtonTone {
    Primary,
    Secondary,
    Danger,
    Ghost,
}

/// `.btn.btn-sm` in its four tones: 29 px high, 12.5 px medium text.
pub fn small_button(id: impl Into<ElementId>, label: &'static str, tone: ButtonTone) -> Stateful<Div> {
    let base = div()
        .id(id)
        .h(px(29.))
        .px(px(10.))
        .flex_none()
        .rounded(px(8.))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .child(label);
    match tone {
        ButtonTone::Primary => base
            .bg(rgb(accent_color()))
            .text_color(rgb(0xffffff))
            .shadow(shadow(1., 2., 0.12))
            .hover(|style| style.bg(rgb(accent_hover_color()))),
        ButtonTone::Secondary => base
            .bg(rgb(surface_color()))
            .text_color(rgb(ink_color()))
            .border_1()
            .border_color(neutral_tint(BORDER_STRONG_ALPHA))
            .shadow(shadow(1., 3., 0.05))
            .hover(|style| style.bg(rgb(crate::ui::hover_color()))),
        ButtonTone::Danger => base
            .bg(rgba_hex(danger_color(), 0.1))
            .text_color(rgb(danger_color()))
            .hover(|style| style.bg(rgba_hex(danger_color(), 0.16))),
        ButtonTone::Ghost => base
            .text_color(rgb(secondary_color()))
            .hover(|style| style.bg(neutral_tint(HOVER_ALPHA)).text_color(rgb(ink_color()))),
    }
}
