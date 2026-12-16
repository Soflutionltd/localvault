//! Offline profile illustrations. Store just a style key, per local account.
use gpui_kit::*;
use std::sync::{Arc, LazyLock};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Avatar { Glasses, Curls, Fringe, Bob, Team, Duo, Studio, Crew }

use Avatar::*;
const PERSONAL: [Avatar; 4] = [Glasses, Curls, Fringe, Bob];
const BUSINESS: [Avatar; 4] = [Team, Duo, Studio, Crew];

fn portrait(style: Avatar) -> String {
    let (skin, hair, shirt, cut) = match style {
        Glasses => ("#eab687", "#68442d", "#ef7289", "M13 30Q8 5 31 5Q54 4 51 30L40 16Q32 22 22 23L28 17Q21 19 13 30"),
        Curls => ("#a66547", "#302738", "#187a77", "M13 32Q4 28 11 19Q7 10 18 10Q19 2 28 5Q36 -1 42 7Q56 5 53 18Q60 25 51 32L46 21Q39 25 33 19Q27 25 19 21Z"),
        Fringe => ("#ffcea8", "#222d44", "#4675ee", "M12 32Q8 4 32 4Q55 4 52 32L46 20Q30 24 20 18L15 32Z"),
        Bob => ("#d99571", "#903d31", "#eea535", "M11 35Q4 4 31 4Q58 3 53 37L47 28Q38 22 33 14Q27 24 16 26Z"),
        Team | Duo | Studio | Crew => unreachable!("a group is composed of individual portraits"),
    };
    let frames = if style == Glasses {
        r##"<g fill="none" stroke="#573836" stroke-width="1.6"><ellipse cx="24" cy="31" rx="6.4" ry="5"/><ellipse cx="40" cy="31" rx="6.4" ry="5"/><path d="M30 30h4M14 28l4 2m28 0 4-2"/></g>"##
    } else { "" };
    format!(r##"<path fill="{shirt}" d="M10 67Q12 48 32 48T54 67Z"/>
    <path fill="{skin}" d="M26 42h12v10q-6 7-12 0Z"/>
    <ellipse cx="32" cy="29" rx="19" ry="20" fill="{skin}"/>
    <path d="{cut}" fill="{hair}"/>
    <g fill="#38272b"><circle cx="24" cy="31" r="1.6"/><circle cx="40" cy="31" r="1.6"/></g>
    {frames}<path d="M28 39q4 4 8 0" fill="none" stroke="#773d3b" stroke-width="1.7" stroke-linecap="round"/>"##)
}

fn tile(style: Avatar) -> String {
    let person = |face, x: i32, y: i32, scale: f32| {
        format!(r#"<g transform="translate({x} {y}) scale({scale})">{}</g>"#, portrait(face))
    };
    let (bg, people) = match style {
        Glasses => ("#e8e5ff", portrait(Glasses)),
        Curls => ("#cff2e6", portrait(Curls)),
        Fringe => ("#d5e9ff", portrait(Fringe)),
        Bob => ("#ffe2d2", portrait(Bob)),
        Team => ("#35445d", [
            person(Curls, -7, 6, 0.66), person(Glasses, 29, 6, 0.66), person(Fringe, 6, 15, 0.82),
        ].concat()),
        Duo => ("#ffdfb8", [
            person(Fringe, -12, 4, 0.93), person(Curls, 14, 11, 0.91),
        ].concat()),
        Studio => ("#c2e9ee", [
            person(Bob, 12, 0, 0.63), person(Curls, -9, 20, 0.76), person(Glasses, 23, 20, 0.78),
        ].concat()),
        Crew => ("#65539a", [
            person(Glasses, -1, 0, 0.58), person(Bob, 27, 0, 0.58),
            person(Fringe, -6, 27, 0.68), person(Curls, 25, 27, 0.68),
        ].concat()),
    };
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="128" height="128" viewBox="0 0 64 64"><defs><clipPath id="tile"><rect width="64" height="64" rx="16"/></clipPath></defs><g clip-path="url(#tile)"><rect width="64" height="64" fill="{bg}"/>{people}</g></svg>"#)
}

impl Avatar {
    fn key(self) -> &'static str {
        match self {
            Glasses => "glasses", Curls => "curls", Fringe => "fringe", Bob => "bob",
            Team => "team", Duo => "duo", Studio => "studio", Crew => "crew",
        }
    }

    pub(crate) fn is_group(self) -> bool {
        BUSINESS.contains(&self)
    }

    pub(crate) fn choices(self) -> &'static [Self] {
        if self.is_group() { &BUSINESS } else { &PERSONAL }
    }

    fn path(id: &str) -> PathBuf {
        crate::settings::settings_path().with_file_name(format!("avatar-{}", hex::encode(id)))
    }

    fn from_file(path: &Path, fallback: Self) -> Self {
        let key = std::fs::read_to_string(path).unwrap_or_default();
        PERSONAL.into_iter().chain(BUSINESS).find(|style| style.key() == key).unwrap_or(fallback)
    }

    pub(crate) fn load(id: &str) -> Self {
        let group = crate::settings::AccountType::load(id).is_organization();
        let fallback = if group { Team } else { Glasses };
        let saved = Self::from_file(&Self::path(id), fallback);
        if saved.is_group() == group { saved } else { fallback }
    }

    fn write(self, path: &Path) -> std::io::Result<()> {
        use std::io::Write;
        let mut file = tempfile::NamedTempFile::new_in(path.parent().ok_or(std::io::ErrorKind::InvalidInput)?)?;
        file.write_all(self.key().as_bytes())?;
        file.persist(path)?;
        Ok(())
    }

    pub(crate) fn save(self, id: &str) -> std::io::Result<()> {
        if self.is_group() != crate::settings::AccountType::load(id).is_organization() {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        self.write(&Self::path(id))
    }

    pub(crate) fn draw(self, side: f32) -> Div {
        static PICTURES: LazyLock<Vec<(Avatar, Arc<Image>)>> = LazyLock::new(|| {
            PERSONAL.into_iter().chain(BUSINESS).map(|style| {
                (style, Arc::new(Image::from_bytes(ImageFormat::Svg, tile(style).into_bytes())))
            }).collect()
        });
        let (_, image) = PICTURES.iter().find(|(style, _)| *style == self).expect("registered avatar");
        div().size(px(side)).rounded(px(side * 0.27)).overflow_hidden().flex_none()
            .child(img(image.clone()).size(px(side)))
    }
}

#[cfg(test)]
mod tests {
    use super::{Avatar, Glasses, Team, BUSINESS, PERSONAL, tile};

    #[test]
    fn business_icons_always_show_multiple_faces() {
        for style in BUSINESS {
            assert_eq!(style.choices(), &BUSINESS);
            assert!(tile(style).matches("<circle cx=").count() >= 4);
        }
        for style in PERSONAL {
            assert_eq!(style.choices(), &PERSONAL);
            assert_eq!(tile(style).matches("<circle cx=").count(), 2);
        }
        assert_eq!(Team.key(), "team");
    }

    #[test]
    fn styles_are_local_to_a_single_profile_and_can_be_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first");
        let other = dir.path().join("other");
        for style in PERSONAL.into_iter().chain(BUSINESS) {
            style.write(&first).unwrap();
            assert_eq!(Avatar::from_file(&first, Glasses), style);
            assert_eq!(Avatar::from_file(&other, Team), Team);
        }
    }
}
