//! Only bundled artwork identifiers cross the browser bridge.
use uuid::Uuid;

const DEFAULT_VAULT_ICONS: [&str; 28] = [
    "key",
    "locked-with-key",
    "old-key",
    "briefcase",
    "gem-stone",
    "rocket",
    "star",
    "puzzle-piece",
    "package",
    "globe-with-meridians",
    "high-voltage",
    "crown",
    "sun",
    "crescent-moon",
    "rainbow",
    "seedling",
    "herb",
    "lotus",
    "fire",
    "red-heart",
    "camera",
    "musical-note",
    "books",
    "toolbox",
    "gear",
    "envelope",
    "clipboard",
    "teddy-bear",
];

pub fn is_vault_art(slug: &str) -> bool {
    include_str!("vault_icons.txt")
        .lines()
        .any(|name| name == slug)
}

pub fn vault_icon_slug(chosen: &str, id: Uuid, personal: bool) -> &str {
    if let Some(slug) = chosen
        .strip_prefix("fluent:")
        .filter(|slug| is_vault_art(slug))
    {
        return slug;
    }
    if personal {
        return "shield";
    }
    // Match the desktop JavaScript client, including older vaults with no explicit icon.
    let hash = id
        .to_string()
        .encode_utf16()
        .fold(2_166_136_261_u32, |hash, unit| {
            (hash ^ u32::from(unit)).wrapping_mul(16_777_619)
        });
    DEFAULT_VAULT_ICONS[hash as usize % DEFAULT_VAULT_ICONS.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_art_overrides_the_stable_desktop_defaults() {
        let id = Uuid::nil();
        assert_eq!(vault_icon_slug("", id, false), "lotus");
        assert_eq!(vault_icon_slug("", id, true), "shield");
        assert_eq!(vault_icon_slug("fluent:rocket", id, true), "rocket");
        for invalid in ["fluent:missing", "fluent:../key", "data:image/png;base64,"] {
            assert_eq!(vault_icon_slug(invalid, id, false), "lotus");
        }
        assert!(DEFAULT_VAULT_ICONS.into_iter().all(is_vault_art));
    }
}
