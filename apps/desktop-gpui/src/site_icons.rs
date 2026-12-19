//! Offline badges. Only the bundled catalogue contains SVG. Local files, the
//! clipboard and the browser cache go through a size-limited raster decoder.
use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};
use std::path::Path;
use std::sync::{Arc, LazyLock};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use gpui_kit::*;
use ::image::{ImageFormat as Format, ImageReader, Limits, RgbaImage};
use uuid::Uuid;
use vault_core::ItemKind;
use vault_desktop_engine::Command;

use crate::engine::Engine;
use crate::main_screen::{BadgeSize, fold};
use crate::ui::{neutral_tint, kind_art};

#[derive(serde::Deserialize)]
struct Brand {
    name: String,
    domains: Vec<String>,
    keywords: Vec<String>,
    background: u32,
    letters: Option<String>,
    svg: Option<String>,
}

type BrandTile = (Brand, Option<Arc<Image>>);
// npm artwork: https://github.com/npm/logos/blob/master/npm%20logo/classic/npm-2009.svg
// UPS artwork: https://commons.wikimedia.org/wiki/File:United_Parcel_Service_logo_2014.svg
static BRANDS: LazyLock<Vec<BrandTile>> = LazyLock::new(|| {
    let rows: Vec<Brand> = serde_json::from_str(include_str!("../assets/brands.json")).expect("bundled brand catalogue");
    rows.into_iter().map(|mut brand| {
        let image = brand.svg.take().map(|svg| {
            let svg = svg.replacen("<svg ", "<svg width=\"128\" height=\"128\" ", 1);
            Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()))
        });
        (brand, image)
    }).collect()
});

fn word(text: &str, needle: &str, domain: bool) -> bool {
    let part = |c: char| c.is_ascii_alphanumeric() || (domain && c == '-');
    text.match_indices(needle).any(|(start, hit)| {
        !text[..start].chars().next_back().is_some_and(part)
            && !text[start + hit.len()..].chars().next().is_some_and(part)
    })
}

pub(crate) fn normalize_host(url: &str) -> Option<String> {
    let url = url.trim();
    let host = match url.split_once("://") {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http") => rest,
        Some(_) => return None,
        None => url,
    };
    // Bound the authority itself, not an OAuth URL with a long query string.
    let authority = host.split(['/', '?', '#']).next()?;
    if authority.contains(['\\', '@']) { return None }
    vault_desktop_engine::favicons::normalize_host(authority)
}

pub(crate) fn hosts(urls: &[String]) -> Vec<String> {
    urls.iter().filter_map(|url| normalize_host(url)).collect()
}

fn brand_for(title: &str, hosts: &[String]) -> Option<usize> {
    for host in hosts {
        if let Some(index) = BRANDS.iter().position(|(brand, _)| brand.domains.iter().any(|domain| {
            host == domain || host.strip_suffix(domain).is_some_and(|prefix| prefix.ends_with('.'))
        })) {
            return Some(index);
        }
    }
    // Domain-only brands must match the saved host when one is present.
    let title_allowed = |brand: &Brand| hosts.is_empty() || !brand.keywords.is_empty();
    // A URL used as a title must not lend its redirect target's brand to the page.
    let raw = title.trim();
    if raw.contains("://") || (!raw.contains(char::is_whitespace) && raw.contains('.')) {
        return normalize_host(raw).and_then(|host| brand_for("", &[host]))
            .filter(|&index| title_allowed(&BRANDS[index].0));
    }
    let title = fold(title);
    BRANDS.iter().position(|(brand, _)| {
        title_allowed(brand) && (brand.keywords.iter().any(|key| word(&title, key, false))
            || brand.domains.iter().any(|domain| word(&title, domain, true)))
    })
}

#[derive(serde::Deserialize)]
struct Rules {
    hosting_suffixes: Vec<String>,
    multi_part_tlds: HashSet<String>,
    noise_subdomains: HashSet<String>,
    compound_word_parts: HashSet<String>,
}

static RULES: LazyLock<Rules> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../assets/title_rules.json")).expect("bundled title rules")
});

fn capitalized(token: &str) -> String {
    let mut name = token.to_owned();
    if let Some(first) = name.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    name
}

fn format_slug(slug: &str) -> String {
    if slug.contains('-') {
        return slug.split('-').filter(|part| !part.is_empty()).map(|part| {
            if part.len() <= 2 { part.to_ascii_uppercase() } else { capitalized(part) }
        }).collect::<Vec<_>>().join(" ");
    }
    let parts = &RULES.compound_word_parts;
    if (6..=24).contains(&slug.len()) && slug.bytes().all(|c| c.is_ascii_lowercase()) && !parts.contains(slug) {
        for i in 3..=slug.len() - 3 {
            let (left, right) = slug.split_at(i);
            if parts.contains(left) && parts.contains(right) {
                return capitalized(left) + &capitalized(right);
            }
        }
    }
    capitalized(slug)
}

pub(crate) fn suggested_title(host: &str) -> String {
    if matches!(host, "localhost" | "127.0.0.1") {
        return "Localhost".into();
    }
    if host.parse::<std::net::Ipv4Addr>().is_ok() {
        return host.into();
    }
    if let Some(index) = brand_for("", &[host.into()]) {
        return BRANDS[index].0.name.clone();
    }
    for suffix in &RULES.hosting_suffixes {
        if let Some(prefix) = host.strip_suffix(suffix).and_then(|s| s.strip_suffix('.')) {
            let mut labels = prefix.split('.').filter(|s| !s.is_empty());
            let first = labels.clone().next().unwrap_or_default();
            return format_slug(labels.find(|s| !RULES.noise_subdomains.contains(*s)).unwrap_or(first));
        }
    }
    let mut labels = host.rsplit('.').filter(|s| !s.is_empty());
    let last = labels.next().unwrap_or_default();
    let mut name = labels.next().unwrap_or(last);
    if RULES.multi_part_tlds.contains(&format!("{name}.{last}")) {
        name = labels.next().unwrap_or(name);
    }
    format_slug(name)
}

const MAX_INPUT: u64 = 16 * 1024 * 1024;
const INVALID: &str = "Format d'image non pris en charge.";

pub(crate) fn file_logo(path: &Path) -> Result<Arc<Image>, String> {
    let mut bytes = Vec::new();
    let file = std::fs::File::open(path).map_err(|_| "Impossible de lire ce fichier image.")?;
    if !file.metadata().is_ok_and(|meta| meta.is_file()) {
        return Err(INVALID.into());
    }
    file.take(MAX_INPUT + 1).read_to_end(&mut bytes).map_err(|_| "Impossible de lire ce fichier image.")?;
    raster(&bytes)
}

pub(crate) fn raster(bytes: &[u8]) -> Result<Arc<Image>, String> {
    if bytes.len() as u64 > MAX_INPUT {
        return Err("Image trop volumineuse.".into());
    }
    let format = ::image::guess_format(bytes).map_err(|_| INVALID)?;
    if !matches!(format, Format::Png | Format::Jpeg | Format::WebP | Format::Gif | Format::Ico) {
        return Err(INVALID.into());
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let source = reader.decode().map_err(|_| "Image vide ou illisible.")?;
    let stamp = source.resize(64, 64, ::image::imageops::FilterType::Lanczos3).into_rgba8();
    let mut canvas = RgbaImage::new(64, 64);
    ::image::imageops::replace(&mut canvas, &stamp, (64 - i64::from(stamp.width())) / 2, (64 - i64::from(stamp.height())) / 2);
    let mut png = Cursor::new(Vec::new());
    canvas.write_to(&mut png, Format::Png).map_err(|_| INVALID)?;
    Ok(Arc::new(Image::from_bytes(ImageFormat::Png, png.into_inner())))
}

fn decode(data: &str) -> Option<Arc<Image>> {
    let (_, encoded) = data.split_once(";base64,")?;
    if encoded.len() > 128 * 1024 {
        return None;
    }
    raster(&STANDARD.decode(encoded).ok()?).ok()
}

#[derive(Default, Clone)]
pub(crate) enum Edit {
    #[default]
    Keep,
    Remove,
    Replace(Arc<Image>),
}

impl Edit {
    pub(crate) fn write(&self, engine: &Engine, id: Uuid) -> Result<(), String> {
        let item_id = Some(id.to_string());
        let command = match self {
            Self::Keep => return Ok(()),
            Self::Remove => Command::DeleteFavicon { host: None, item_id },
            Self::Replace(image) => Command::SaveFavicon {
                host: None, item_id, data_url: format!("data:image/png;base64,{}", STANDARD.encode(&image.bytes)),
            },
        };
        engine.run(command).map(|_| ())
    }
}

#[derive(Clone, Default)]
pub(crate) struct Cache {
    pub(crate) items: HashMap<Uuid, Arc<Image>>,
    pub(crate) sites: HashMap<String, Arc<Image>>,
}

impl Cache {
    pub(crate) fn load(engine: &Engine, ids: Vec<Uuid>, hosts: HashSet<String>) -> Result<Self, String> {
        let mut result = Self::default();
        let hosts: Vec<_> = hosts.into_iter().collect();
        // Both keys are capped at 500 by the engine. Avoid oversized JSON replies.
        for start in (0..ids.len().max(hosts.len())).step_by(100) {
            let ids = &ids[start.min(ids.len())..(start + 100).min(ids.len())];
            let hosts = &hosts[start.min(hosts.len())..(start + 100).min(hosts.len())];
            let answer = engine.run(Command::GetFavicons {
                hosts: hosts.to_vec(), item_ids: ids.iter().map(ToString::to_string).collect(),
            })?;
            for id in ids {
                if let Some(image) = answer["by_item"][id.to_string()].as_str().and_then(decode) {
                    result.items.insert(*id, image);
                }
            }
            for host in hosts {
                if let Some(image) = answer["by_host"][host].as_str().and_then(decode) {
                    result.sites.insert(host.clone(), image);
                }
            }
        }
        Ok(result)
    }

    pub(crate) fn apply(&mut self, id: Uuid, edit: &Edit) {
        match edit {
            Edit::Keep => {}
            Edit::Remove => { self.items.remove(&id); }
            Edit::Replace(image) => { self.items.insert(id, image.clone()); }
        }
    }
}

pub(crate) struct Badge<'a> {
    pub(crate) custom: Option<&'a Arc<Image>>,
    pub(crate) sites: &'a HashMap<String, Arc<Image>>,
    pub(crate) enabled: bool,
    pub(crate) kind: ItemKind,
    pub(crate) title: &'a str,
    pub(crate) hosts: &'a [String],
}

impl Badge<'_> {
    pub(crate) fn draw(self, size: BadgeSize) -> Option<Div> {
        let (side, radius) = match size { BadgeSize::Compact => (28., 8.), BadgeSize::Medium => (34., 8.), BadgeSize::Large => (46., 12.) };
        let plate = || div().size(px(side)).rounded(px(radius)).flex_none().overflow_hidden()
            .flex().items_center().justify_center().border_1().border_color(neutral_tint(0.06));
        let picture = |image: &Arc<Image>| plate().bg(rgb(0xffffff)).child(img(image.clone()).size(px(side - 8.)));
        if let Some(image) = self.custom {
            return Some(picture(image));
        }
        if !self.enabled {
            return (self.kind == ItemKind::Login).then(|| div().size(px(side)).flex_none().child(kind_art(self.kind, side)));
        }
        if !matches!(self.kind, ItemKind::Login | ItemKind::Api | ItemKind::Server | ItemKind::Database | ItemKind::License) {
            return None;
        }
        if let Some(index) = brand_for(self.title, self.hosts) {
            let (brand, image) = &BRANDS[index];
            let tile = plate().bg(rgb(brand.background));
            return Some(match image {
                Some(image) => tile.child(img(image.clone()).size(px(side))),
                None => tile.text_size(px(side * 0.5)).font_weight(FontWeight::BOLD).text_color(rgb(0xffffff))
                    .child(brand.letters.clone().unwrap_or_default()),
            });
        }
        self.hosts.iter().find_map(|host| self.sites.get(host)).map(picture)
    }
}

#[cfg(test)]
mod tests {
    use super::{BRANDS, Format, RgbaImage, STANDARD, brand_for, decode, hosts, raster};
    use base64::Engine as _;
    use std::io::Cursor;

    #[test]
    fn offline_catalogue_prefers_any_matching_host_over_words() {
        assert_eq!(super::suggested_title("mail.google.com"), "Google");
        assert_eq!(super::suggested_title("mon-site.co.uk"), "Mon Site");
        assert_eq!(super::suggested_title("auth.exemple.workers.dev"), "Exemple");
        assert_eq!(BRANDS.len(), 53);
        assert!(BRANDS.iter().all(|(brand, svg)| svg.is_some() != brand.letters.is_some()));
        let google = brand_for("Gmail", &[]).unwrap();
        assert_eq!(super::normalize_host("HTTPS://MAIL.GOOGLE.COM").as_deref(), Some("mail.google.com"));
        assert_eq!(brand_for("Microsoft", &hosts(&["https://exemple.fr".into(), "HTTPS://MAIL.GOOGLE.COM/inbox".into()])), Some(google));
        assert_eq!(brand_for("nongoogle", &["notgoogle.com".into()]), None);
        assert_eq!(brand_for("", &["google.com.exemple.fr".into()]), None);
    }

    #[test]
    fn npm_uses_the_bundled_wordmark_only_for_its_domains() {
        let npm = brand_for("", &["npmjs.com".into()]).unwrap();
        assert!(BRANDS[npm].1.is_some());
        for url in ["https://www.npmjs.com/", "https://registry.npmjs.org/"] {
            assert_eq!(brand_for("Account", &hosts(&[url.into()])), Some(npm));
        }
        assert_ne!(brand_for("www.npmjs.com", &["npmjs.com.example.org".into()]), Some(npm));
    }

    #[test]
    fn ups_uses_the_same_offline_shield_on_the_site_and_sign_in_subdomains() {
        let ups = brand_for("", &["ups.com".into()]).unwrap();
        assert!(BRANDS[ups].1.is_some());
        for url in ["https://www.ups.com", "https://id.ups.com/login", "UPS.COM"] {
            let domains = hosts(&[url.into()]);
            assert_eq!(brand_for("Parcel", &domains), Some(ups));
            assert_eq!(super::suggested_title(&domains[0]), "UPS");
        }
        for domain in ["signups.example.org", "notups.com", "ups.com.example.org", "fake-ups.com"] {
            assert_ne!(brand_for("Ups", &[domain.into()]), Some(ups));
            assert_ne!(brand_for("id.ups.com", &[domain.into()]), Some(ups));
            assert_ne!(brand_for("Account ups.com", &[domain.into()]), Some(ups));
        }
    }

    #[test]
    fn long_sign_in_urls_keep_their_brand_without_trusting_redirects() {
        let query = "x".repeat(1500);
        for (index, (brand, _)) in BRANDS.iter().enumerate() {
            for domain in &brand.domains {
                let url = format!("https://login.{domain}/authorize?client={query}");
                assert_eq!(brand_for("", &hosts(&[url])), Some(index), "{domain}");
            }
        }
        let url = format!("https://login.microsoftonline.com/common/oauth2?client={query}");
        assert_eq!(brand_for("Microsoftonline", &hosts(&[url])), brand_for("Microsoft", &[]));
        for url in ["https://login.microsoftonline.com.exemple.fr/", "https://exemple.fr/?site=google.com",
                    "https://exemple.fr@google.com/", "https://faux-google.com"] {
            assert_eq!(brand_for("", &hosts(&[url.into()])), None);
            assert_eq!(brand_for(url, &hosts(&[url.into()])), None);
        }
    }

    #[test]
    fn a_local_logo_is_square_and_only_raster_data_can_be_imported() {
        let mut png = Cursor::new(Vec::new());
        RgbaImage::new(80, 20).write_to(&mut png, Format::Png).unwrap();
        let picture = raster(png.get_ref()).unwrap();
        let url = format!("data:image/png;base64,{}", STANDARD.encode(&picture.bytes));
        let copy = decode(&url).unwrap();
        let image = ::image::load_from_memory(&copy.bytes).unwrap();
        assert_eq!((image.width(), image.height()), (64, 64));
        assert!(decode("data:image/png;base64,AAAA").is_none());
        assert!(raster(b"<svg></svg>").is_err());
    }
}
