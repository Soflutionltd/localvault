//! Draws the main screen off screen and writes what it looks like to PNG files, so the pilot can
//! be compared with the web build without anyone looking at a window.
//!
//! `cargo run --example snapshot -- <folder>` writes the main screen, the editor and the choice of a kind.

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

fn main() {
    let folder = PathBuf::from(std::env::args().nth(1).expect("usage: snapshot <folder>"));
    std::fs::create_dir_all(&folder).expect("the folder for the pictures");
    let vault = folder.join("snapshot-vault").join("vault.db");
    let store = demo::open_demo_vault(&vault, "snapshot").expect("the demo vault");
    let snapshot = Snapshot::read(store).expect("the vault's lists");

    let mut cx = VisualTestAppContext::with_asset_source(
        gpui_kit::platform::current_platform(false),
        std::sync::Arc::new(gpui_kit::assets::Assets),
    );
    cx.update(gpui_kit::init);
    let mut snapshot = Some(snapshot);
    let window = cx
        .open_offscreen_window(size(px(1140.), px(760.)), |window, cx| {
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
    shoot(&mut cx, "main-empty.png");

    // The entry the reference picture of the web build shows: the last of the list.
    click(&mut cx, 380., 568.);
    shoot(&mut cx, "main-detail.png");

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
    click(&mut cx, 833., 72.);

    // An entry of the bin, with the way back.
    click(&mut cx, 931., 181.);
    click(&mut cx, 116., 450.);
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
    click(&mut cx, 40., 390.);
    click(&mut cx, 116., 69.);
    shoot(&mut cx, "menu-account.png");

    // The security page, the entries of its first card, then the help menu.
    click(&mut cx, 700., 400.);
    click(&mut cx, 116., 193.);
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
    click(&mut cx, 880., 259.);
    shoot(&mut cx, "settings-security.png");
    click(&mut cx, 60., 63.);

    // The payment cards: the mark of the network, the masked number, and the card opened.
    click(&mut cx, 116., 121.);
    click(&mut cx, 340., 75.);
    click(&mut cx, 340., 228.);
    click(&mut cx, 380., 128.);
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
}
