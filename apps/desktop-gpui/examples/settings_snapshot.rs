//! Draws every pane of the settings off screen, over a made-up account the backend holds, and
//! writes the pictures to PNG files.
//! Pass --guide after the folder to regenerate the localized tutorial crops, or
//! --preview to exercise language persistence and inspect the illustrated pages.
//!
//! `cargo run --example settings_snapshot -- <an empty folder>`. The folder becomes the home of
//! the run: nothing of this computer's accounts, settings or Keychain is read or written.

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
use localvault_gpui::accounts::Account;
use localvault_gpui::demo;
use localvault_gpui::engine::Engine;
use localvault_gpui::settings_page::{OpenAccount, Pane, SettingsPage};
use localvault_gpui::vault::Vault;

fn settle(cx: &mut VisualTestAppContext) {
    // The backend answers off the interface thread: give its answers a few turns to arrive.
    for _ in 0..12 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(40));
        cx.advance_clock(Duration::from_millis(40));
    }
    cx.run_until_parked();
}

pub(super) fn run() {
    let folder = PathBuf::from(std::env::args().nth(1).expect("usage: settings_snapshot <folder>"));
    std::fs::create_dir_all(&folder).expect("the folder for the pictures");
    let home = folder.join("home");
    let backups = folder.join("backups");
    std::fs::create_dir_all(home.join(".localvault")).expect("the home of the run");
    std::fs::create_dir_all(&backups).expect("the backup folder of the run");
    // Nothing else runs in this process yet: the variable is set before any thread reads it.
    unsafe { std::env::set_var("HOME", &home) };
    // No relay and no announce on the local network: the run stays on this computer.
    let settings = serde_json::json!({
        "remote_relay_sync": false,
        "labs_lan_auto_sync": false,
        "profile_name": "Camille Martin",
        "profile_email": "camille@example.org",
        "sync_folder_path": backups.display().to_string(),
    });
    std::fs::write(home.join(".localvault").join("settings.json"), settings.to_string()).expect("the settings of the run");

    let option = std::env::args().nth(2);
    let organization = option.as_deref() != Some("--personal");
    let kind = if organization { "organization" } else { "personal" };
    let type_file = home.join(".localvault").join(format!("account-type-{}.json", hex::encode("primary")));
    if option.as_deref() != Some("--legacy") {
        std::fs::write(&type_file, serde_json::to_string(kind).unwrap()).unwrap();
    }
    let engine = Engine::start("0.0.0-pictures").expect("the backend");
    let account =
        Account { id: "primary".into(), name: "Camille Martin".into(), db_path: home.join(".localvault").join("vault.db") };
    let store = demo::open_demo_vault(&account.db_path, "Exemple-de-mot-2-passe").expect("the demo vault");
    let vaults = store.list_vaults().expect("the vaults").into_iter().map(|vault| (vault.id.to_string(), SharedString::from(vault.name))).collect::<Vec<_>>();
    let guide = matches!(option.as_deref(), Some("--guide" | "--preview"));
    let mut snapshot = if guide {
        let demo_store = demo::open_demo_vault(&home.join("sample.db"), "Demo-Password-12345").unwrap();
        Some(localvault_gpui::main_screen::Snapshot::read(demo_store).unwrap().identified("primary").named("Studio North"))
    } else { None };
    let vault = Vault::synced(&account, store).expect("a vault the backend can hold");
    engine.adopt(&account.id, &vault, &account.db_path, true).expect("the account handed to the backend");

    let mut cx = VisualTestAppContext::with_asset_source(
        gpui_kit::platform::current_platform(false),
        std::sync::Arc::new(gpui_kit::assets::Assets),
    );
    cx.update(gpui_kit::init);
    let mut page = None;
    let window = cx
        .open_offscreen_window(size(px(1140.), px(760.)), |window, cx| {
            let open = OpenAccount { id: account.id.clone(), name: account.name.clone().into() };
            let settings = cx.new(|cx| SettingsPage::new(Some(engine.clone()), vaults.clone(), Some(open), window, cx));
            page = Some(settings.clone());
            cx.new(|cx| Root::new(settings, window, cx))
        })
        .expect("an off-screen window");
    let page = page.expect("the settings");
    let shoot = |cx: &mut VisualTestAppContext, name: &str| {
        settle(cx);
        cx.capture_screenshot(window.into())
            .expect("a picture of the window")
            .save(folder.join(name))
            .unwrap_or_else(|err| panic!("{name}: {err}"));
    };
    // Click relative to the centered settings column in the 1140 px window.
    let click = |cx: &mut VisualTestAppContext, x: f32, y: f32| {
        let left = 232. + (1140. - 232. - 680.) / 2.;
        cx.simulate_click(window.into(), point(px(left + x), px(y)), Modifiers::none());
        settle(cx);
    };
    let scroll = |cx: &mut VisualTestAppContext, down: f32| {
        cx.simulate_event(
            window.into(),
            ScrollEvent {
                position: point(px(700.), px(400.)),
                delta: ScrollDelta::Pixels(point(px(0.), px(-down))),
                ..Default::default()
            },
        );
        settle(cx);
    };
    let show = |cx: &mut VisualTestAppContext, pane: Pane| {
        page.update(cx, |page, cx| page.show(pane, cx));
        settle(cx);
    };

    if guide {
        use localvault_gpui::main_screen::MainScreen;
        let main = cx.open_offscreen_window(size(px(1140.), px(760.)), |window, cx| {
            let screen = cx.new(|cx| MainScreen::new(snapshot.take().unwrap(), window, cx));
            cx.new(|cx| Root::new(screen, window, cx))
        }).unwrap();
        let import = cx.open_offscreen_window(size(px(1140.), px(760.)), |window, cx| {
            let page = cx.new(|cx| localvault_gpui::import_page::ImportPage::new(None, None, window, cx));
            cx.new(|cx| Root::new(page, window, cx))
        }).unwrap();
        if option.as_deref() == Some("--preview") {
            localvault_gpui::language::apply("fr");
            cx.update(|cx| cx.refresh_windows());
            settle(&mut cx);
            cx.capture_screenshot(import.into()).unwrap().save(folder.join("import.png")).unwrap();
            for (name, x, y) in [
                ("menu", 937., 23.), ("tutorial", 792., 68.), ("vault-help", 83., 108.),
                ("language-help", 90., 284.), ("security-help", 95., 242.), ("import-help", 75., 153.)
            ] {
                cx.simulate_click(main.into(), point(px(x), px(y)), Modifiers::none());
                settle(&mut cx);
                cx.capture_screenshot(main.into()).unwrap().save(folder.join(format!("{name}.png"))).unwrap();
            }
            show(&mut cx, Pane::General);
            click(&mut cx, 620., 115.);
            click(&mut cx, 90., 214.);
            shoot(&mut cx, "manual.png");
            assert_eq!(localvault_gpui::settings::Settings::load().language, "fr");
            assert_eq!(localvault_gpui::language::code(), "fr");
            click(&mut cx, 620., 115.);
            click(&mut cx, 90., 274.);
            shoot(&mut cx, "italian.png");
            assert_eq!(localvault_gpui::settings::Settings::load().language, "it");
            assert_eq!(localvault_gpui::language::code(), "it");
            click(&mut cx, 620., 115.);
            click(&mut cx, 90., 155.);
            settle(&mut cx);
            assert_eq!(localvault_gpui::settings::Settings::load().language, "system");
            return;
        }
        // Capture just the native controls. No desktop, window chrome or customer data.
        let save = |image: &image::RgbaImage, locale: &str, name: &str, x, y, width, height| {
            let scale = image.width() / 1140;
            image::imageops::crop_imm(image, x * scale, y * scale, width * scale, height * scale)
                .to_image().save(folder.join(format!("{name}-{locale}.png"))).unwrap();
        };
        for locale in ["en", "fr", "es", "it", "de", "pt"] {
            localvault_gpui::language::apply(locale);
            cx.update(|cx| cx.refresh_windows());
            show(&mut cx, Pane::General);
            click(&mut cx, 620., 115.);
            save(&cx.capture_screenshot(window.into()).unwrap(), locale, "language", 354u32, 99u32, 300u32, 254u32);
            click(&mut cx, 620., 115.);
            save(&cx.capture_screenshot(import.into()).unwrap(), locale, "sources", 238u32, 127u32, 664u32, 208u32);
            save(&cx.capture_screenshot(main.into()).unwrap(), locale, "vaults", 0u32, 43u32, 231u32, 362u32);
            show(&mut cx, Pane::Organisation);
            click(&mut cx, 160., 218.);
            cx.simulate_input(window.into(), "alex@example.org");
            click(&mut cx, 627., 295.);
            click(&mut cx, 244., 433.);
            save(&cx.capture_screenshot(window.into()).unwrap(), locale, "invite", 343u32, 89u32, 686u32, 370u32);
            show(&mut cx, Pane::Security);
            save(&cx.capture_screenshot(window.into()).unwrap(), locale, "security", 343u32, 221u32, 686u32, 202u32);
        }
        return;
    }
    if option.as_deref() == Some("--projects") {
        localvault_gpui::language::apply("fr");
        show(&mut cx, Pane::Developer);
        shoot(&mut cx, "general.png");
        click(&mut cx, 255., 96.);
        shoot(&mut cx, "agents.png");
        click(&mut cx, 425., 96.);
        shoot(&mut cx, "projects.png");
        click(&mut cx, 450., 241.);
        shoot(&mut cx, "project-form.png");
        click(&mut cx, 595., 96.);
        shoot(&mut cx, "activity.png");
        return;
    }
    if option.as_deref() == Some("--mcp") {
        show(&mut cx, Pane::Developer);
        scroll(&mut cx, 770.);
        shoot(&mut cx, "mcp.png");
        return;
    }
    if std::env::args().nth(2).as_deref() == Some("--company") {
        show(&mut cx, Pane::Organisation);
        click(&mut cx, 627., 315.);
        shoot(&mut cx, "company-menu.png");
        click(&mut cx, 244., 454.);
        shoot(&mut cx, "company-default.png");
        click(&mut cx, 65., 359.);
        shoot(&mut cx, "company.png");
        return;
    }
    if option.as_deref() == Some("--legacy") {
        show(&mut cx, Pane::Account);
        shoot(&mut cx, "legacy-profile.png");
        return;
    }
    if matches!(option.as_deref(), Some("--personal" | "--profiles")) {
        show(&mut cx, Pane::Account);
        shoot(&mut cx, &format!("profile-{kind}.png"));
        click(&mut cx, 636., 158.);
        shoot(&mut cx, "profile-selected.png");
        let saved = std::fs::read_to_string(home.join(".localvault").join(format!("avatar-{}", hex::encode(&account.id)))).unwrap();
        assert_eq!(saved, if organization { "crew" } else { "bob" });
        assert_eq!(std::fs::read_to_string(type_file).unwrap(), serde_json::to_string(kind).unwrap());
        show(&mut cx, Pane::Organisation);
        shoot(&mut cx, "organization-route.png");
        return;
    }
    for (pane, name) in [
        (Pane::Account, "account"),
        (Pane::Organisation, "organisation"),
        (Pane::General, "general"),
        (Pane::Backup, "backup"),
        (Pane::Appearance, "appearance"),
        (Pane::Security, "security"),
        (Pane::Privacy, "privacy"),
        (Pane::Browser, "browser"),
        (Pane::Autofill, "autofill"),
        (Pane::Shortcuts, "shortcuts"),
        (Pane::Developer, "developer"),
        (Pane::Labs, "labs"),
        (Pane::Advanced, "advanced"),
        (Pane::About, "about"),
    ] {
        show(&mut cx, pane);
        shoot(&mut cx, &format!("settings-{name}.png"));
        scroll(&mut cx, 620.);
        shoot(&mut cx, &format!("settings-{name}-end.png"));
    }

    // What only shows once asked for: the presets, the form of an extension loaded by hand, the
    // export of a table, and the QR code of the account's 2FA.
    show(&mut cx, Pane::Security);
    click(&mut cx, 588., 124.);
    shoot(&mut cx, "settings-security-presets.png");
    show(&mut cx, Pane::Browser);
    click(&mut cx, 200., 419.);
    shoot(&mut cx, "settings-browser-manual.png");
    show(&mut cx, Pane::Backup);
    scroll(&mut cx, 620.);
    click(&mut cx, 340., 572.);
    shoot(&mut cx, "settings-backup-csv.png");
    show(&mut cx, Pane::Account);
    click(&mut cx, 136., 345.);
    shoot(&mut cx, "settings-account-2fa.png");
    scroll(&mut cx, 620.);
    shoot(&mut cx, "settings-account-2fa-end.png");
    drop(vault);
}
}
