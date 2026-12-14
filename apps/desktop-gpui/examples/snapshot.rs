//! Draws the main screen off screen and writes what it looks like to PNG files, so the pilot can
//! be compared with the web build without anyone looking at a window.
//!
//! `cargo run --example snapshot -- <folder>` writes `main-empty.png` and `main-detail.png`.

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
    settle(&mut cx);
    cx.capture_screenshot(window.into())
        .expect("a picture of the window")
        .save(folder.join("main-empty.png"))
        .expect("main-empty.png");

    // The entry the reference picture of the web build shows: the last of the list.
    cx.simulate_click(window.into(), point(px(380.), px(568.)), Modifiers::none());
    settle(&mut cx);
    cx.capture_screenshot(window.into())
        .expect("a picture of the window")
        .save(folder.join("main-detail.png"))
        .expect("main-detail.png");
}
