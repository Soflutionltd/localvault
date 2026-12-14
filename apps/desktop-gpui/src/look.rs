//! The settings of the appearance that change what the window draws: the density of the list
//! and the zoom, as `applyVisualSettings()` of the web build applies them.

use crate::settings::Settings;

/// `--ui-zoom` goes from 80 % to 130 %, by steps of 10 from the menu.
pub const ZOOM_MIN: u16 = 80;
pub const ZOOM_MAX: u16 = 130;
pub const ZOOM_STEP: u16 = 10;

/// What the menu "Afficher" asks of the zoom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoomStep {
    In,
    Out,
    Reset,
}

/// The zoom after a step, kept inside its limits.
pub fn zoom_after(current: u16, step: ZoomStep) -> u16 {
    let current = if current == 0 { 100 } else { current };
    match step {
        ZoomStep::Reset => 100,
        ZoomStep::In => current.saturating_add(ZOOM_STEP).clamp(ZOOM_MIN, ZOOM_MAX),
        ZoomStep::Out => current.saturating_sub(ZOOM_STEP).clamp(ZOOM_MIN, ZOOM_MAX),
    }
}

/// How the window draws what the appearance settings change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// `--ui-zoom`: 1 at 100 %.
    pub zoom: f32,
    /// `data-density="compact"`.
    pub compact: bool,
}

impl Default for Look {
    fn default() -> Self {
        Self { zoom: 1., compact: false }
    }
}

impl Look {
    pub fn of(settings: &Settings) -> Self {
        let percent = if settings.ui_zoom == 0 { 100 } else { settings.ui_zoom };
        Self { zoom: f32::from(percent.clamp(ZOOM_MIN, ZOOM_MAX)) / 100., compact: settings.density == "compact" }
    }

    /// The look the settings of this computer ask for.
    pub fn saved() -> Self {
        Self::of(&Settings::load())
    }

    /// `font-size: calc(14px * var(--ui-zoom))` on the body: the size every text without a size
    /// of its own inherits. As in the web build, a text with its own size keeps it.
    pub fn base_text(self) -> f32 {
        14. * self.zoom
    }

    /// `--row-py`: 9 px above and under a line of the list, 5 px when compact. The line is 38 px
    /// of content high.
    pub fn row_height(self) -> f32 {
        38. + 2. * if self.compact { 5. } else { 9. }
    }

    /// `--row-gap`.
    pub fn row_gap(self) -> f32 {
        if self.compact { 9. } else { 11. }
    }

    /// `--avatar-size`.
    pub fn avatar_size(self) -> f32 {
        if self.compact { 28. } else { 34. }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_zoom_moves_by_ten_and_stays_between_its_limits() {
        assert_eq!(zoom_after(100, ZoomStep::In), 110);
        assert_eq!(zoom_after(130, ZoomStep::In), 130);
        assert_eq!(zoom_after(80, ZoomStep::Out), 80);
        assert_eq!(zoom_after(90, ZoomStep::Out), 80);
        assert_eq!(zoom_after(120, ZoomStep::Reset), 100);
        // Settings written before the zoom existed read as 100 %.
        assert_eq!(zoom_after(0, ZoomStep::In), 110);
    }

    #[test]
    fn the_look_follows_the_settings_like_the_web_build() {
        let mut settings = Settings::default();
        assert_eq!(Look::of(&settings), Look { zoom: 1., compact: false });
        assert_eq!((Look::of(&settings).row_height(), Look::of(&settings).row_gap(), Look::of(&settings).avatar_size()), (56., 11., 34.));
        settings.density = "compact".into();
        settings.ui_zoom = 120;
        let look = Look::of(&settings);
        assert_eq!((look.compact, look.zoom), (true, 1.2));
        assert_eq!((look.row_height(), look.row_gap(), look.avatar_size()), (48., 9., 28.));
        assert!((look.base_text() - 16.8).abs() < 0.001);
        // A value out of range, as a file edited by hand may hold, is brought back inside.
        settings.ui_zoom = 250;
        assert_eq!(Look::of(&settings).zoom, 1.3);
    }
}
