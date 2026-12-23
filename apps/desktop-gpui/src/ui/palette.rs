//! Named colours follow the same theme as GPUI inputs. A UI thread owns one
//! application palette, so style closures and SVG helpers can use it without
//! reaching across threads or rereading settings on each frame.
use std::cell::Cell;
use gpui_kit::{App, Window, WindowAppearance};
use gpui_kit::component::{Theme, ThemeMode};

thread_local! {
    static DARK: Cell<bool> = const { Cell::new(false) };
}

fn dark(theme: &str, appearance: WindowAppearance) -> bool {
    match theme {
        "dark" => true,
        "light" => false,
        _ => matches!(appearance, WindowAppearance::Dark | WindowAppearance::VibrantDark),
    }
}

pub fn apply(theme: &str, window: &mut Window, cx: &mut App) {
    let enabled = dark(theme, window.appearance());
    let changed = DARK.replace(enabled) != enabled;
    if Theme::global(cx).is_dark() != enabled {
        Theme::change(if enabled { ThemeMode::Dark } else { ThemeMode::Light }, Some(window), cx);
    } else if changed {
        cx.refresh_windows();
    }
}

pub fn is_dark() -> bool { DARK.get() }

fn choose(day: u32, night: u32) -> u32 {
    if DARK.get() { night } else { day }
}

pub fn window_color() -> u32 { choose(0xf5f5f7, 0x161618) }
pub fn surface_color() -> u32 { choose(0xffffff, 0x242426) }
pub fn subtle_color() -> u32 { choose(0xf2f2f7, 0x2c2c2e) }
pub fn detail_color() -> u32 { choose(0xfbfbfd, 0x161618) }
pub fn sidebar_color() -> u32 { choose(0xeff2f9, 0x202024) }
pub fn panel_color() -> u32 { choose(0xffffff, 0x1c1c1e) }
pub fn ink_color() -> u32 { choose(0x1d1d1f, 0xf5f5f7) }
pub fn secondary_color() -> u32 { choose(0x6e6e73, 0x98989d) }
pub fn tertiary_color() -> u32 { choose(0x8e8e93, 0x98989d) }
pub fn accent_color() -> u32 { choose(0x0071e3, 0x0a84ff) }
pub fn accent_hover_color() -> u32 { choose(0x0077ed, 0x2d95ff) }
pub fn danger_color() -> u32 { choose(0xd93025, 0xff453a) }
pub fn hover_color() -> u32 { choose(0xf3f3f3, 0x343436) }

pub(super) fn neutral(alpha: f32) -> gpui_kit::Hsla {
    use super::{ACTIVE_ALPHA, BORDER_ALPHA, BORDER_STRONG_ALPHA, HOVER_ALPHA};
    if DARK.get() {
        let opacity = match alpha {
            HOVER_ALPHA => 0.06,
            ACTIVE_ALPHA => 0.11,
            BORDER_ALPHA => 0.10,
            BORDER_STRONG_ALPHA => 0.18,
            _ => alpha,
        };
        super::rgba_hex(0xffffff, opacity)
    } else {
        super::rgba_hex(0, alpha)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_theme_wins_and_system_tracks_the_platform() {
        assert!(!dark("light", WindowAppearance::Dark));
        assert!(dark("dark", WindowAppearance::Light));
        assert!(dark("system", WindowAppearance::VibrantDark));
        assert!(!dark("system", WindowAppearance::Light));
    }

    #[test]
    fn primary_text_and_surfaces_switch_together() {
        for enabled in [true, false] {
            DARK.set(enabled);
            let ink = ink_color() & 255;
            for background in [window_color(), surface_color(), subtle_color(), detail_color(), sidebar_color()] {
                assert!(ink.abs_diff(background & 255) > 160);
            }
            assert_eq!(ink > 128, enabled);
        }
    }
}
