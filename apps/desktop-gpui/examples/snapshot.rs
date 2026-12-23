//! Draws the main screen off screen and writes what it looks like to PNG files, so the pilot can
//! be compared with the web build without anyone looking at a window.
//! Pass --navigation after a fresh folder to check long URLs, categories and search.
//!
//! `cargo run --example snapshot -- <folder>` writes the main screen, the editor and the choice of a kind.

// GPUI only exposes VisualTestAppContext on macOS.
#[cfg(not(target_os = "macos"))]
fn main() -> Result<(), &'static str> {
    Err("Cet exemple de capture nécessite macOS.")
}

#[cfg(target_os = "macos")]
fn main() { capture::run(); }

#[cfg(target_os = "macos")]
mod capture {
use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::component::Root;
use gpui_kit::*;
use localvault_gpui::demo;
use localvault_gpui::main_screen::{MainScreen, Snapshot};

fn settle(cx: &mut VisualTestAppContext) {
    // Pictures are decoded off the interface thread: give them a few turns to arrive.
    for _ in 0..12 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(40));
        cx.advance_clock(Duration::from_millis(40));
    }
    cx.run_until_parked();
}

pub(super) fn run() {
    let folder = PathBuf::from(std::env::args().nth(1).expect("usage: snapshot <folder>"));
    std::fs::create_dir_all(&folder).expect("the folder for the pictures");
    let vault = folder.join("snapshot-vault").join("vault.db");
    let mut store = demo::open_demo_vault(&vault, "snapshot").expect("the demo vault");
    let overview = std::env::args().nth(2).as_deref() == Some("--overview");
    let insights = std::env::args().nth(2).as_deref() == Some("--insights");
    let dark = std::env::args().nth(2).as_deref() == Some("--dark");
    let logos = dark || std::env::args().nth(2).as_deref() == Some("--logos");
    let passkeys = std::env::args().nth(2).as_deref() == Some("--passkeys");
    if passkeys {
        let vault = store.list_vaults().unwrap()[0].id;
        let item = store.put_item(vault, vault_core::ItemDraft {
            id: None, kind: vault_core::ItemKind::Login, title: "00 MonApp".into(), username: "member@example.org".into(),
            urls: vec!["https://accounts.monapp.example".into()], password: "demo".to_owned().into(),
            totp_uri: None, notes: String::new().into(), custom_fields: Vec::new(), tags: Vec::new(),
            favorite: false, attachments: Vec::new(), passkeys: Vec::new(),
        }).unwrap();
        store.add_passkey(item.id, vault_core::Passkey {
            credential_id: "synthetic".into(), rp_id: "monapp.example".into(), rp_name: "MonApp".into(),
            user_name: item.username.clone(), user_display_name: String::new(), user_handle_b64: String::new(),
            private_key_pkcs8_b64: Default::default(), created_at_unix: Some(1772542800), sign_count: 0,
        }).unwrap();
    }
    if insights || logos {
        let title = if logos { "Gmail" } else { "Forum" };
        let vault = store.list_vaults().unwrap()[0].id;
        let item = store.put_item(vault, vault_core::ItemDraft {
            id: None, kind: vault_core::ItemKind::Login, title: title.into(), username: "camille@exemple.fr".into(),
            urls: vec!["http://forum.exemple.fr".into()], password: "abc".to_string().into(),
            totp_uri: None, notes: String::new().into(), custom_fields: Vec::new(), tags: Vec::new(),
            favorite: false, attachments: Vec::new(), passkeys: Vec::new(),
        }).unwrap();
        if insights {
            store.with_origin(vault_core::ItemOrigin::Agent, |writer| writer.set_favorite(item.id, true)).unwrap();
            store.with_origin(vault_core::ItemOrigin::Browser, |writer| writer.set_favorite(item.id, false)).unwrap();
        }
        store.record_activity("item_created", "Élément enregistré.", "", Some(item.id), Some(vault)).unwrap();
        if insights {
            store.record_activity("agent", &item.title, "item read by an agent", Some(item.id), Some(vault)).unwrap();
        }
    }
    if std::env::args().nth(2).as_deref() == Some("--navigation") {
        let vault = store.list_vaults().unwrap()[0].id;
        for (title, url) in [
            ("Instagram", "https://www.instagram.com".to_owned()),
            ("Global", "https://exemple.fr/installation".to_owned()),
            ("Microsoftonline", format!("https://login.microsoftonline.com/authorize?client={}", "x".repeat(900))),
        ] {
            store.put_item(vault, vault_core::ItemDraft {
                id: None, kind: vault_core::ItemKind::Login, title: title.into(), username: "camille@exemple.fr".into(),
                urls: vec![url], password: "demo".to_owned().into(), totp_uri: None, notes: String::new().into(),
                custom_fields: Vec::new(), tags: Vec::new(), favorite: false, attachments: Vec::new(), passkeys: Vec::new(),
            }).unwrap();
        }
    }
    let cards = std::env::args().nth(2).as_deref() == Some("--cards");
    let shortcuts = std::env::args().nth(2).as_deref() == Some("--shortcuts");
    let item_menu = std::env::args().nth(2).as_deref() == Some("--item-menu");
    let move_item = std::env::args().nth(2).as_deref() == Some("--move-item");
    if insights || cards || shortcuts || item_menu || move_item || passkeys {
        localvault_gpui::language::apply("fr");
    }
    if overview {
        localvault_gpui::language::apply("fr");
        let vault = store.list_vaults().unwrap()[0].id;
        let demo_code = store.list_all_items().unwrap().into_iter().find_map(|i| i.totp_uri);
        for (name, days) in [("Service", Some(-3)), ("API", Some(9)), ("MonApp", None)] {
            let field = if let Some(days) = days {
                let date = chrono::Local::now().date_naive() + chrono::Duration::days(days);
                vault_core::CustomField {
                    name: "Date d’expiration".into(), kind: "date".into(), section: String::new(),
                    value: date.to_string().into(),
                }
            } else {
                vault_core::CustomField {
                    name: "Codes de secours".into(), kind: "recovery_codes".into(), section: String::new(),
                    value: r#"[{"code":"DEMO-0001","used":false},{"code":"DEMO-0002","used":true}]"#.to_owned().into(),
                }
            };
            store.put_item(vault, vault_core::ItemDraft {
                id: None, kind: if days.is_some() { vault_core::ItemKind::Api } else { vault_core::ItemKind::Login },
                title: name.into(), username: "camille@example.com".into(),
                urls: vec!["https://monapp.example".into()], password: "example-only".to_owned().into(),
                totp_uri: if days.is_none() { demo_code.clone() } else { None },
                notes: String::new().into(), custom_fields: vec![field], tags: vec!["Développement".into()],
                favorite: days.is_none(), attachments: Vec::new(), passkeys: Vec::new(),
            }).unwrap();
        }
    }
    let snapshot = Snapshot::read(store).expect("the vault's lists");

    let mut cx = VisualTestAppContext::with_asset_source(
        gpui_kit::platform::current_platform(false),
        std::sync::Arc::new(gpui_kit::assets::Assets),
    );
    cx.update(gpui_kit::init);
    let mut snapshot = Some(snapshot);
    let window = cx
        .open_offscreen_window(if overview { size(px(1290.), px(822.)) } else { size(px(1140.), px(760.)) }, |window, cx| {
            let screen = cx.new(|cx| MainScreen::new(snapshot.take().expect("one window"), window, cx));
            cx.new(|cx| Root::new(screen, window, cx))
        })
        .expect("an off-screen window");
    let shoot = |cx: &mut VisualTestAppContext, name: &str| {
        settle(cx);
        cx.capture_screenshot(window.into())
            .expect("a picture of the window")
            .save(folder.join(name))
            .unwrap_or_else(|err| panic!("{name}: {err}"));
    };
    let click = |cx: &mut VisualTestAppContext, x: f32, y: f32| {
        cx.simulate_click(window.into(), point(px(x), px(y)), Modifiers::none());
        settle(cx);
    };
    let scroll = |cx: &mut VisualTestAppContext, x: f32, y: f32, down: f32| {
        cx.simulate_event(
            window.into(),
            ScrollEvent {
                position: point(px(x), px(y)),
                delta: ScrollDelta::Pixels(point(px(0.), px(-down))),
                ..Default::default()
            },
        );
        settle(cx);
    };

    if overview {
        settle(&mut cx);
        click(&mut cx, 380., 156.);
        shoot(&mut cx, "home.png");
        click(&mut cx, 100., 262.);
        shoot(&mut cx, "agents.png");
        click(&mut cx, 100., 377.);
        shoot(&mut cx, "expired.png");
        click(&mut cx, 100., 413.);
        shoot(&mut cx, "upcoming.png");
        click(&mut cx, 100., 228.);
        shoot(&mut cx, "codes.png");
        click(&mut cx, 1200., 26.);
        shoot(&mut cx, "create.png");
        click(&mut cx, 320., 210.);
        shoot(&mut cx, "api.png");
        return;
    }
    if passkeys {
        settle(&mut cx);
        click(&mut cx, 382., 159.);
        shoot(&mut cx, "first.png");
        click(&mut cx, 382., 209.);
        shoot(&mut cx, "second.png");
        return;
    }
    if move_item {
        settle(&mut cx);
        let start = point(px(382.), px(159.));
        let end = point(px(110.), px(313.));
        cx.simulate_mouse_down(window.into(), start, MouseButton::Left, Modifiers::none());
        for position in [start + point(px(9.), px(0.)), end] {
            cx.simulate_event(window.into(), MouseMoveEvent {
                position, pressed_button: Some(MouseButton::Left), modifiers: Modifiers::none(),
            });
        }
        shoot(&mut cx, "item-drag.png");
        cx.simulate_mouse_up(window.into(), end, MouseButton::Left, Modifiers::none());
        shoot(&mut cx, "item-drop.png");
        click(&mut cx, 620., 468.);
        click(&mut cx, 641., 181.);
        click(&mut cx, 690., 682.);
        shoot(&mut cx, "editor-vault.png");
        click(&mut cx, 620., 554.);
        shoot(&mut cx, "editor-move.png");
        return;
    }
    if item_menu {
        settle(&mut cx);
        let point = point(px(382.), px(159.));
        cx.simulate_mouse_down(window.into(), point, MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(window.into(), point, MouseButton::Right, Modifiers::none());
        shoot(&mut cx, "item-menu.png");
        click(&mut cx, 467., 476.);
        shoot(&mut cx, "item-json.png");
        return;
    }
    if logos {
        if dark {
            // The offscreen window reports the platform appearance on the first frame.
            settle(&mut cx);
            cx.update_window(window.into(), |_, window, cx| localvault_gpui::ui::apply("dark", window, cx))
                .expect("the preview window");
        }
        click(&mut cx, 382., 159.);
        if dark {
            assert!(localvault_gpui::ui::is_dark(), "dark appearance did not survive the first click");
        }
        shoot(&mut cx, "entry-logo.png");
        click(&mut cx, 640., 181.);
        click(&mut cx, 315., 143.);
        shoot(&mut cx, "editor-logo.png");
        return;
    }
    if insights {
        click(&mut cx, 382., 159.);
        click(&mut cx, 1089., 111.);
        shoot(&mut cx, "entry-alerts.png");
        click(&mut cx, 1089., 111.);
        shoot(&mut cx, "entry-summary.png");
        click(&mut cx, 714., 181.);
        shoot(&mut cx, "entry-journal.png");
        click(&mut cx, 714., 181.);
        scroll(&mut cx, 740., 500., 900.);
        shoot(&mut cx, "entry-last-use.png");
        return;
    }
    // A quick check of the collection editor without visiting every other screen.
    if std::env::args().nth(2).as_deref() == Some("--collections") {
        click(&mut cx, 116., 69.);
        click(&mut cx, 90., 301.);
        shoot(&mut cx, "collections.png");
        return;
    }
    if shortcuts {
        shoot(&mut cx, "sidebar.png");
        click(&mut cx, 207., 121.);
        shoot(&mut cx, "sidebar-add.png");
        click(&mut cx, 550., 260.);
        cx.simulate_event(window.into(), MouseDownEvent {
            button: MouseButton::Right,
            position: point(px(105.), px(157.)),
            ..Default::default()
        });
        shoot(&mut cx, "sidebar-remove.png");
        return;
    }
    if cards {
        click(&mut cx, 116., 157.);
        click(&mut cx, 380., 158.);
        shoot(&mut cx, "cards.png");
        click(&mut cx, 116., 69.);
        click(&mut cx, 63., 423.);
        shoot(&mut cx, "settings.png");
        click(&mut cx, 120., 143.);
        shoot(&mut cx, "settings-sidebar.png");
        return;
    }
    shoot(&mut cx, "main-empty.png");
    if std::env::args().nth(2).as_deref() == Some("--navigation") {
        click(&mut cx, 382., 159.);
        shoot(&mut cx, "detail.png");
        click(&mut cx, 1089., 111.);
        shoot(&mut cx, "notifications.png");
        click(&mut cx, 1089., 111.);
        click(&mut cx, 345., 75.);
        shoot(&mut cx, "menu-categories.png");
        click(&mut cx, 350., 335.);
        shoot(&mut cx, "files.png");
        click(&mut cx, 320., 75.);
        click(&mut cx, 350., 371.);
        shoot(&mut cx, "media.png");
        click(&mut cx, 345., 75.);
        click(&mut cx, 350., 119.);
        click(&mut cx, 515., 24.);
        cx.simulate_input(window.into(), "INSTA");
        shoot(&mut cx, "search.png");
        click(&mut cx, 929., 25.);
        shoot(&mut cx, "help-menu.png");
        click(&mut cx, 800., 66.);
        shoot(&mut cx, "tutorials.png");
        click(&mut cx, 492., 275.);
        shoot(&mut cx, "question.png");
        click(&mut cx, 36., 29.);
        shoot(&mut cx, "back.png");
        click(&mut cx, 295., 25.);
        shoot(&mut cx, "forward.png");
        return;
    }

    // The entry the reference picture of the web build shows: the last of the list.
    click(&mut cx, 380., 568.);
    shoot(&mut cx, "main-detail.png");
    if std::env::args().nth(2).as_deref() == Some("--transfers") {
        click(&mut cx, 733., 181.);
        shoot(&mut cx, "transfer-copy.png");
        click(&mut cx, 95., 217.);
        click(&mut cx, 990., 390.);
        shoot(&mut cx, "transfer-code.png");
        // The first demo destination already has a code. Stop before replacing it.
        click(&mut cx, 415., 349.);
        click(&mut cx, 727., 584.);
        shoot(&mut cx, "transfer-confirm.png");
        return;
    }

    // "Modifier", its end, then its menu of fields.
    click(&mut cx, 641., 181.);
    shoot(&mut cx, "editor-edit.png");
    scroll(&mut cx, 570., 400., 600.);
    shoot(&mut cx, "editor-edit-end.png");
    scroll(&mut cx, 570., 400., -600.);
    click(&mut cx, 400., 577.);
    shoot(&mut cx, "editor-field-menu.png");
    click(&mut cx, 833., 72.);

    // "Nouvel élément": the kinds, all of them, then a new card.
    click(&mut cx, 1053., 25.);
    shoot(&mut cx, "picker.png");
    click(&mut cx, 570., 528.);
    shoot(&mut cx, "picker-more.png");
    click(&mut cx, 760., 290.);
    shoot(&mut cx, "editor-new-card.png");
    scroll(&mut cx, 570., 400., 950.);
    shoot(&mut cx, "editor-card-billing.png");
    click(&mut cx, 833., 72.);

    // An entry of the bin, with the way back.
    click(&mut cx, 931., 181.);
    click(&mut cx, 116., 522.);
    click(&mut cx, 380., 160.);
    shoot(&mut cx, "trash.png");

    // The menus of the list: the categories, the order, then the field that narrows it.
    click(&mut cx, 116., 121.);
    click(&mut cx, 340., 75.);
    shoot(&mut cx, "menu-categories.png");
    click(&mut cx, 340., 158.);
    click(&mut cx, 511., 75.);
    shoot(&mut cx, "menu-sort.png");
    click(&mut cx, 400., 285.);
    click(&mut cx, 479., 75.);
    cx.simulate_input(window.into(), "me");
    shoot(&mut cx, "list-filter.png");

    // The tags of the sidebar and the menu of the account.
    click(&mut cx, 479., 75.);
    click(&mut cx, 40., 426.);
    click(&mut cx, 116., 69.);
    shoot(&mut cx, "menu-account.png");
    click(&mut cx, 90., 301.);
    shoot(&mut cx, "collections.png");
    click(&mut cx, 926., 126.);

    // The security page, the entries of its first card, then the help menu.
    click(&mut cx, 700., 400.);
    click(&mut cx, 116., 229.);
    shoot(&mut cx, "watchtower.png");
    click(&mut cx, 380., 478.);
    shoot(&mut cx, "watchtower-issue.png");
    click(&mut cx, 957., 25.);
    shoot(&mut cx, "menu-help.png");

    // The settings, from the menu of the account: the first pane, then the security one with a
    // list of choices unfolded. Nothing is changed: the pictures only read.
    click(&mut cx, 700., 400.);
    click(&mut cx, 116., 69.);
    click(&mut cx, 63., 423.);
    shoot(&mut cx, "settings.png");
    click(&mut cx, 120., 143.);
    shoot(&mut cx, "settings-sidebar.png");
    click(&mut cx, 120., 179.);
    click(&mut cx, 880., 352.);
    shoot(&mut cx, "settings-security.png");
    click(&mut cx, 60., 63.);

    // The payment cards: the mark of the network, the masked number, and the card opened.
    click(&mut cx, 116., 121.);
    click(&mut cx, 116., 155.);
    click(&mut cx, 380., 158.);
    shoot(&mut cx, "cards.png");

    // The same page on a vault with things to fix: a shared password, a weak one, an http site.
    let flawed = folder.join("flawed-vault").join("vault.db");
    let mut store = demo::open_demo_vault(&flawed, "snapshot").expect("the second demo vault");
    let personal = store.list_vaults().expect("the vaults")[0].id;
    for (title, url, password) in [
        ("Forum", "http://forum.exemple.fr", "abc"),
        ("Journal", "https://journal.exemple.fr", "abc"),
        ("Cinéma", "https://cinema.exemple.fr", "soleil2024"),
        ("Dépôt de code", "https://github.com/login", "Exemple-de-mot-2-passe-long"),
    ] {
        store
            .put_item(
                personal,
                vault_core::ItemDraft {
                    id: None,
                    kind: vault_core::ItemKind::Login,
                    title: title.into(),
                    urls: vec![url.into()],
                    username: "camille".into(),
                    password: password.to_string().into(),
                    totp_uri: None,
                    notes: String::new().into(),
                    custom_fields: Vec::new(),
                    tags: Vec::new(),
                    favorite: false,
                    attachments: Vec::new(),
                    passkeys: Vec::new(),
                },
            )
            .expect("an entry to fix");
    }
    // Twelve earlier days of score, so the picture shows how it moved.
    let today = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("a clock").as_secs() / 86_400;
    for (back, score) in [(12, 58), (11, 58), (9, 61), (8, 66), (6, 66), (5, 70), (3, 74), (2, 74), (1, 78)] {
        store.record_security_score(today - back, score).expect("an earlier score");
    }
    let mut snapshot = Some(Snapshot::read(store).expect("the vault's lists"));
    let second = cx
        .open_offscreen_window(size(px(1140.), px(940.)), |window, cx| {
            let screen = cx.new(|cx| MainScreen::new(snapshot.take().expect("one window"), window, cx));
            cx.new(|cx| Root::new(screen, window, cx))
        })
        .expect("a second off-screen window");
    cx.simulate_click(second.into(), point(px(116.), px(193.)), Modifiers::none());
    settle(&mut cx);
    cx.capture_screenshot(second.into()).expect("a picture of the window").save(folder.join("watchtower-flawed.png")).expect("watchtower-flawed.png");

    sharing::shots(&mut cx, &folder);
}

/// The vaults' windows, the sharing pages and the import, on a backend that answers by heart
/// with fictitious people: no account is opened and nothing is sent.
mod sharing {
    use std::cell::RefCell;
    use std::path::Path;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use gpui_kit::component::Root;
    use gpui_kit::*;
    use localvault_gpui::center::MenuEntry;
    use localvault_gpui::demo;
    use localvault_gpui::import_page::ImportPage;
    use localvault_gpui::main_screen::{MainScreen, Snapshot};
    use localvault_gpui::share_data::Backend;
    use localvault_gpui::sharing_page::{Mode, SharingPage, Tab};
    use serde_json::{Value, json};
    use vault_desktop_engine::Command;

    use super::settle;

    /// A square of dots that looks like a QR code and says nothing.
    fn dots() -> String {
        let mut svg = String::from(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 29 29"><rect width="29" height="29" fill="#fff"/>"##);
        for row in 0..29u32 {
            for column in 0..29u32 {
                let corner = !(7..=21).contains(&row) && column < 7 || row < 7 && column > 21;
                let framed = corner && (row % 22 == 0 || row % 22 == 6 || column % 22 == 0 || column % 22 == 6 || (2..5).contains(&(row % 22)) && (2..5).contains(&(column % 22)));
                if framed || !corner && (row * 31 + column * 17 + row * column) % 7 < 3 {
                    svg.push_str(&format!(r##"<rect x="{column}" y="{row}" width="1" height="1" fill="#000"/>"##));
                }
            }
        }
        svg.push_str("</svg>");
        svg
    }

    fn backend(vaults: Value, shared: String, asking: Arc<AtomicBool>) -> Backend {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("a clock").as_secs() as i64;
        Arc::new(move |command| {
            Ok(match command {
                Command::Status => json!({
                    "unlocked": true,
                    "biometric_supported": true,
                    "biometric_short_label": "Touch ID",
                    "accounts": [{ "id": "primary", "name": "Camille Martin", "email": "camille@exemple.fr", "has_totp_guard": true }],
                    "settings": { "active_account_id": "primary", "mcp_enabled": false, "agent_open_vaults": [] },
                }),
                Command::ListVaults => vaults.clone(),
                Command::ListMembers { .. } => json!({ "protected": true, "can_manage": true, "members": [
                    { "ed25519": "a1", "role": "admin", "label": "Camille Martin", "me": true },
                    { "ed25519": "a2", "role": "admin", "label": "MacBook de Camille", "own": true },
                    { "ed25519": "b1", "role": "manager", "label": "Dominique Petit", "full_access": true },
                    { "ed25519": "c1", "role": "editor", "label": "Claude Bernard" },
                    { "ed25519": "d1", "role": "readonly", "label": "Sacha Moreau" },
                ]}),
                Command::ListEmailInvitations => json!({ "invitations": [
                    { "token": "t1", "vault_id": shared, "email": "alex@exemple.fr", "role": "editor", "expires_unix": now + 6 * 86_400,
                      "requested": { "device_name": "iPhone d'Alex", "requested_unix": now, "code": "481 205" } },
                    { "token": "t2", "vault_id": shared, "email": "lou@exemple.fr", "role": "readonly", "expires_unix": now + 3 * 86_400, "requested": null },
                ]}),
                Command::ListVaultTransfers => json!([{
                    "account_id": "primary", "transfer_id": "x1", "vault_id": shared, "vault_name": "Restaurant",
                    "from_label": "Camille Martin", "to_label": "Dominique Petit", "offered_at": now * 1000, "due_at": (now + 86_400) * 1000,
                    "state": "offered", "direction": "outgoing",
                }]),
                Command::JoinedInvitations => json!({ "invitations": [
                    { "vault_id": "j1", "vault_name": "Association", "inviter_label": "Sacha Moreau", "joined_unix": now, "code": "730 114" },
                ]}),
                Command::PendingInvitationFile if asking.load(Ordering::Relaxed) => json!({
                    "vault_name": "Association", "inviter_label": "Sacha Moreau", "inviter_device_name": "Mac de Sacha",
                    "email": "camille@exemple.fr", "role": "editor", "expires_unix": now + 5 * 86_400,
                }),
                Command::PendingInvitationFile => Value::Null,
                Command::IdentityCard { .. } => json!({ "payload": "localvault-card:exemple-de-carte-sans-secret-9f2c41d07ab35e68", "svg": dots() }),
                Command::QrSvg { .. } => json!({ "svg": dots() }),
                Command::ScanDownloadsImports { .. } => json!({ "candidates": [{
                    "path": "/Users/camille/Downloads/Chrome Passwords.csv", "name": "Chrome Passwords.csv", "modified_ms": now * 1000,
                    "total_items": 42, "with_totp": 3, "passkeys_count": 0, "source_label": "Google Chrome",
                }]}),
                Command::PreviewCsv { .. } => json!({
                    "source_label": "Google Chrome", "total_items": 42, "with_totp": 3, "favorites_count": 2,
                    "sample_titles": ["Boulangerie en ligne", "Mairie", "Vidéo à la demande", "Banque"],
                }),
                Command::Preview1Pux { .. } => json!({
                    "logins_without_passkeys": 84, "passkeys_count": 0, "multi_allowed": true,
                    "account_name": "Camille Martin", "total_items": 120, "attachments_count": 4, "skipped_trashed": 2,
                    "attachments_skipped": ["facture.pdf"],
                    "vaults": [
                        { "name": "Private", "vault_type": "P", "active_count": 80, "archived_count": 2 },
                        { "name": "Restaurant", "vault_type": "U", "active_count": 26, "archived_count": 0 },
                        { "name": "Association", "vault_type": "U", "active_count": 12, "archived_count": 0 },
                    ],
                }),
                Command::PreviewCxf { .. } => json!({ "exporter": "Apple Mots de passe", "passkeys_count": 5, "total_items": 9 }),
                Command::ImportCsvFile { .. } => json!({
                    "source_label": "Google Chrome", "imported": 30, "items_updated": 4, "items_skipped": 8, "with_totp": 3, "source_deleted": true,
                }),
                _ => json!({}),
            })
        })
    }

    /// One page alone in a window of its own, as tall as the page is long.
    fn alone<V: Render>(cx: &mut VisualTestAppContext, height: f32, build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static) -> (WindowHandle<Root>, Entity<V>) {
        let slot = Rc::new(RefCell::new(None));
        let (slot_for_window, mut build) = (slot.clone(), Some(build));
        let window = cx
            .open_offscreen_window(size(px(1140.), px(height)), move |window, cx| {
                let build = build.take().expect("one window");
                let page = cx.new(|cx| build(window, cx));
                *slot_for_window.borrow_mut() = Some(page.clone());
                cx.new(|cx| Root::new(page, window, cx))
            })
            .expect("an off-screen window");
        let page = slot.borrow().clone().expect("the page of the window");
        (window, page)
    }

    fn shoot(cx: &mut VisualTestAppContext, window: WindowHandle<Root>, folder: &Path, name: &str) {
        settle(cx);
        cx.capture_screenshot(window.into()).expect("a picture of the window").save(folder.join(name)).unwrap_or_else(|err| panic!("{name}: {err}"));
    }

    pub fn shots(cx: &mut VisualTestAppContext, folder: &Path) {
        let store = demo::open_demo_vault(&folder.join("sharing-vault").join("vault.db"), "snapshot").expect("the third demo vault");
        let known = store.list_vaults().expect("the vaults");
        let shared = known.iter().find(|vault| vault.name == "Restaurant").expect("the shared vault of the demo").id;
        let vaults = Value::Array(
            known
                .iter()
                .map(|vault| {
                    let personal = vault.kind == vault_core::VaultKind::Personal;
                    json!({
                        "id": vault.id.to_string(), "name": vault.name, "icon": "", "kind": if personal { "personal" } else { "shared" },
                        "description": if vault.id == shared { "Les comptes de la salle et de la cuisine." } else { "" },
                        "role": "admin", "can_manage": true, "shared": vault.id == shared, "account_id": "primary", "account_name": "Camille Martin",
                        "access": { "desktop": true, "mobile": true, "browser": false, "cli": true, "agents": "read" },
                    })
                })
                .collect(),
        );
        let asking = Arc::new(AtomicBool::new(false));
        let backend = backend(vaults, shared.to_string(), asking.clone());

        // Over the main screen: the line that creates a vault, the menu of a vault, its
        // deletion, its renaming, then the two questions invitations ask by themselves.
        let mut snapshot = Some(Snapshot::read(store).expect("the vault's lists"));
        let (main, screen) = alone(cx, 760., move |window, cx| MainScreen::new(snapshot.take().expect("one window"), window, cx));
        let center = cx.update_window(main.into(), |_, _, cx| screen.read(cx).center().clone()).expect("the window");
        let for_center = backend.clone();
        center.update(cx, |center, _| center.use_backend(for_center));
        let click = |cx: &mut VisualTestAppContext, x: f32, y: f32| {
            cx.simulate_click(main.into(), point(px(x), px(y)), Modifiers::none());
            settle(cx);
        };
        click(cx, 198., 239.);
        cx.simulate_input(main.into(), "Association");
        shoot(cx, main, folder, "vault-new.png");
        click(cx, 198., 239.);
        cx.simulate_event(main.into(), MouseDownEvent { button: MouseButton::Right, position: point(px(90.), px(349.)), modifiers: Modifiers::none(), click_count: 1, first_mouse: false });
        shoot(cx, main, folder, "vault-menu.png");
        let choose = |cx: &mut VisualTestAppContext, entry: MenuEntry| {
            cx.update_window(main.into(), |_, window, cx| center.update(cx, |center, cx| center.choose(entry, window, cx))).expect("the window");
        };
        choose(cx, MenuEntry::Delete);
        shoot(cx, main, folder, "vault-delete.png");
        cx.simulate_keystrokes(main.into(), "escape");
        cx.simulate_event(main.into(), MouseDownEvent { button: MouseButton::Right, position: point(px(90.), px(349.)), modifiers: Modifiers::none(), click_count: 1, first_mouse: false });
        settle(cx);
        choose(cx, MenuEntry::Edit);
        shoot(cx, main, folder, "vault-edit.png");
        cx.simulate_keystrokes(main.into(), "escape");
        settle(cx);
        // The two other ways in: the last line of "Nouvel élément", and the menu of the account.
        click(cx, 1053., 25.);
        click(cx, 570., 602.);
        shoot(cx, main, folder, "import-over-main.png");
        cx.simulate_keystrokes(main.into(), "escape");
        settle(cx);
        click(cx, 116., 69.);
        click(cx, 74., 338.);
        shoot(cx, main, folder, "organisation-over-main.png");
        cx.simulate_keystrokes(main.into(), "escape");
        settle(cx);
        asking.store(true, Ordering::Relaxed);
        let look = |cx: &mut VisualTestAppContext| {
            cx.update_window(main.into(), |_, window, cx| center.update(cx, |center, cx| center.look_for_invitations(window, cx))).expect("the window");
        };
        look(cx);
        shoot(cx, main, folder, "invitation-join.png");
        cx.simulate_keystrokes(main.into(), "escape");
        asking.store(false, Ordering::Relaxed);
        settle(cx);
        look(cx);
        shoot(cx, main, folder, "invitation-let-in.png");

        // The page of a vault on its three tabs, then the proof asked before an invitation leaves.
        let page = |cx: &mut VisualTestAppContext, height: f32, mode: Mode| {
            let (backend, vault) = (backend.clone(), shared.to_string());
            alone(cx, height, move |window, cx| SharingPage::new(Some(backend), mode, vault, window, cx))
        };
        let (people, people_page) = page(cx, 1000., Mode::Vault(Tab::People));
        shoot(cx, people, folder, "vault-people.png");
        cx.simulate_click(people.into(), point(px(678.), px(499.)), Modifiers::none());
        shoot(cx, people, folder, "vault-roles.png");
        cx.simulate_click(people.into(), point(px(678.), px(499.)), Modifiers::none());
        let (integrations, _) = page(cx, 760., Mode::Vault(Tab::Integrations));
        shoot(cx, integrations, folder, "vault-integrations.png");
        let (apps, _) = page(cx, 760., Mode::Vault(Tab::Apps));
        shoot(cx, apps, folder, "vault-apps.png");

        let down = |cx: &mut VisualTestAppContext, window: WindowHandle<Root>| {
            cx.simulate_event(
                window.into(),
                ScrollEvent { position: point(px(570.), px(500.)), delta: ScrollDelta::Pixels(point(px(0.), px(-900.))), ..Default::default() },
            );
        };
        down(cx, people);
        shoot(cx, people, folder, "vault-people-end.png");
        cx.update_window(people.into(), |_, window, cx| {
            people_page.update(cx, |page, cx| {
                page.type_email("alex@exemple.fr", window, cx);
                page.invite_by_email(window, cx);
            })
        })
        .expect("the window");
        shoot(cx, people, folder, "proof.png");

        // "Partage de coffre" with one's card shown, and "Organisation", each down to its end.
        let (share, _) = page(cx, 1000., Mode::Share);
        settle(cx);
        cx.simulate_click(share.into(), point(px(328.), px(367.)), Modifiers::none());
        shoot(cx, share, folder, "share.png");
        down(cx, share);
        shoot(cx, share, folder, "share-end.png");
        let (organisation, _) = page(cx, 1000., Mode::Organisation);
        shoot(cx, organisation, folder, "organisation.png");
        down(cx, organisation);
        shoot(cx, organisation, folder, "organisation-end.png");

        // The import: the export found in Downloads, what a file holds, the report, then the
        // two other kinds of file.
        let import = |cx: &mut VisualTestAppContext, height: f32| {
            let backend = backend.clone();
            alone(cx, height, move |window, cx| ImportPage::new(Some(backend), None, window, cx))
        };
        let read = |cx: &mut VisualTestAppContext, window: WindowHandle<Root>, page: &Entity<ImportPage>, path: &str| {
            cx.update_window(window.into(), |_, window, cx| page.update(cx, |page, cx| page.use_file(path.to_string(), window, cx))).expect("the window");
        };
        let (csv, csv_page) = import(cx, 900.);
        shoot(cx, csv, folder, "import.png");
        read(cx, csv, &csv_page, "/Users/camille/Downloads/Chrome Passwords.csv");
        shoot(cx, csv, folder, "import-csv.png");
        cx.update_window(csv.into(), |_, window, cx| csv_page.update(cx, |page, cx| page.import_file(window, cx))).expect("the window");
        shoot(cx, csv, folder, "import-report.png");
        let (pux, pux_page) = import(cx, 900.);
        read(cx, pux, &pux_page, "/Users/camille/Downloads/Camille.1pux");
        shoot(cx, pux, folder, "import-1pux.png");
        let (cxf, cxf_page) = import(cx, 900.);
        read(cx, cxf, &cxf_page, "/Users/camille/Downloads/passkeys.cxf");
        shoot(cx, cxf, folder, "import-cxf.png");
    }
}
}
