//! Device language. Only interface literals go through this catalogue.
use std::collections::HashMap;
use std::sync::{
    LazyLock,
    atomic::{AtomicUsize, Ordering},
};

const CODES: [&str; 6] = ["en", "fr", "es", "it", "de", "pt"];
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

fn index(locale: &str) -> Option<usize> {
    let base = locale.trim().split(['-', '_', '.', '@']).next()?;
    CODES
        .iter()
        .position(|code| base.eq_ignore_ascii_case(code))
}

#[cfg(target_os = "macos")]
fn system() -> usize {
    objc2_foundation::NSLocale::preferredLanguages()
        .iter()
        .find_map(|language| index(&language.to_string()))
        .unwrap_or(0)
}

#[cfg(target_os = "windows")]
fn system() -> usize {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserDefaultLocaleName(name: *mut u16, count: i32) -> i32;
    }
    let mut name = [0u16; 85];
    // SAFETY: the OS receives the actual length of this writable buffer.
    let len = unsafe { GetUserDefaultLocaleName(name.as_mut_ptr(), name.len() as i32) };
    if len <= 1 {
        return 0;
    }
    index(&String::from_utf16_lossy(&name[..len as usize - 1])).unwrap_or(0)
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn system() -> usize {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
        .and_then(|v| index(&v))
        .unwrap_or(0)
}

pub fn apply(preference: &str) {
    ACTIVE.store(
        if preference == "system" {
            system()
        } else {
            index(preference).unwrap_or(0)
        },
        Ordering::Relaxed,
    );
}

pub fn code() -> &'static str {
    CODES[ACTIVE.load(Ordering::Relaxed)]
}

type Row = [&'static str; 6];
const TEXT: &str = include_str!("../assets/languages.tsv");
static MESSAGES: LazyLock<HashMap<&str, Row>> = LazyLock::new(|| {
    let mut map = HashMap::new();
    for line in TEXT.lines().filter(|line| !line.is_empty()) {
        let Ok(row): Result<Row, _> = line.split('\t').collect::<Vec<_>>().try_into() else {
            continue;
        };
        // Legacy screens have French source literals. Never use these aliases on user data.
        map.insert(row[1], row);
        map.insert(row[0], row);
    }
    map
});

pub(crate) fn translated(key: &'static str, locale: &str) -> &'static str {
    MESSAGES
        .get(key)
        .map_or(key, |row| row[index(locale).unwrap_or(0)])
}

pub fn tr(key: &'static str) -> &'static str {
    MESSAGES
        .get(key)
        .map_or(key, |row| row[ACTIVE.load(Ordering::Relaxed)])
}

#[cfg(test)]
pub(crate) fn has_translation(key: &str) -> bool {
    MESSAGES.contains_key(key)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn regional_locales_and_complete_translations() {
        for (locale, expected) in [
            ("fr_CA.UTF-8", 1),
            ("pt-BR", 5),
            ("de_AT", 4),
            ("IT-it", 3),
            ("es", 2),
            ("en-US", 0),
        ] {
            assert_eq!(index(locale), Some(expected));
        }
        assert_eq!(index("unknown"), None);
        for line in TEXT.lines().filter(|line| !line.is_empty()) {
            let row = line.split('\t').collect::<Vec<_>>();
            assert_eq!(row.len(), CODES.len(), "{line}");
            assert!(row.iter().all(|text| !text.trim().is_empty()), "{line}");
            assert!(
                row.iter()
                    .all(|text| text.matches("{file}").count() == row[0].matches("{file}").count())
            );
            for key in &row[..2] {
                assert_eq!(MESSAGES[key].as_slice(), row, "{line}");
            }
        }
    }
}
