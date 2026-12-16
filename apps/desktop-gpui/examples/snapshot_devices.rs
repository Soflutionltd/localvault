//! Draws the pages of the devices and of the accounts off screen and writes what they look like
//! to PNG files. It moves the home folder into the given folder first and works on two accounts
//! made there, so nothing of this computer's accounts, settings or Keychain is read or written.
//!
//! `cargo run --example snapshot_devices -- <an empty folder>`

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
use localvault_gpui::accounts_page::{RecoveryModal, Way, close_others};
use localvault_gpui::demo::open_demo_vault;
use localvault_gpui::devices_page::DevicesPage;
use localvault_gpui::engine::Engine;
use localvault_gpui::main_screen::{MainScreen, Snapshot};
use localvault_gpui::settings::{PRIMARY_ACCOUNT_ID, primary_db_path};
use localvault_gpui::vault::Vault;
use vault_desktop_engine::Command;

fn settle(cx: &mut VisualTestAppContext) {
    // The backend answers off the interface thread: give its answers a few turns to arrive.
    for _ in 0..25 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(40));
        cx.advance_clock(Duration::from_millis(40));
    }
    cx.run_until_parked();
}

pub(super) fn run() {
    let folder = PathBuf::from(std::env::args().nth(1).expect("usage: snapshot_devices <folder>"));
    let home = folder.join("home");
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(home.join(".localvault")).expect("the temporary home");
    // Nothing else runs in this process yet: the variable is set before any thread reads it.
    unsafe { std::env::set_var("HOME", &home) };
    // No relay and no announce on the local network: the pictures stay on this computer.
    std::fs::write(
        home.join(".localvault").join("settings.json"),
        r#"{"remote_relay_sync": false, "labs_lan_auto_sync": false, "profile_name": "Camille Martin", "profile_email": "camille@exemple.fr"}"#,
    )
    .expect("the settings of the temporary home");

    let account = Account { id: PRIMARY_ACCOUNT_ID.into(), name: "Camille Martin".into(), db_path: primary_db_path() };
    assert!(account.db_path.starts_with(&home), "the vault is made in the temporary home");
    let store = open_demo_vault(&account.db_path, "snapshot").expect("the demo vault");
    let engine = Engine::start("0.0.0-snapshot").expect("the backend");
    let vault = Vault::synced(&account, store).expect("the node of the demo vault");
    engine.adopt(&account.id, &vault, &account.db_path, true).expect("the backend takes the vault");
    let secret = vault_core::generate_totp_secret().unwrap();
    let password = "Tournesol-Vert-42";
    let added = engine.run(Command::RegisterAccount { account_type: Default::default(),
        email: "equipe@exemple.fr".into(), password: password.into(),
        code: vault_core::totp_now(&secret).unwrap().code, secret: secret.to_string(),
    }).unwrap();
    let added_id = added["created_account_id"].as_str().unwrap().to_string();
    let team = localvault_gpui::accounts::accounts().into_iter().find(|a| a.id == added_id).unwrap();
    assert!(engine.opened_vault(&added_id).is_none());
    let (store, _hold) = localvault_gpui::accounts::open(&team, password, localvault_gpui::accounts::Proof::Password, None).unwrap();
    let mut team_vault = Vault::synced(&team, store).unwrap();
    engine.adopt(&added_id, &team_vault, &team.db_path, true).unwrap();
    team_vault.managed_by_engine();
    engine.run(Command::UpdateAccount {
        account_id: added_id.clone(), name: "Équipe".into(), email: "equipe@exemple.fr".into(), color: "indigo".into(),
    }).unwrap();
    let team_id = added_id;
    let mut cx = VisualTestAppContext::with_asset_source(
        gpui_kit::platform::current_platform(false),
        std::sync::Arc::new(gpui_kit::assets::Assets),
    );
    cx.update(gpui_kit::init);

    // The new account administers no protected vault: its pairing code shows at once.
    let (team_engine, team) = (engine.clone(), team_id.clone());
    let pairing = cx
        .open_offscreen_window(size(px(1140.), px(760.)), move |window, cx| {
            let page = cx.new(|cx| DevicesPage::new(Some(team_engine.clone()), Some(team.clone()), window, cx));
            cx.new(|cx| Root::new(page, window, cx))
        })
        .expect("an off-screen window");
    settle(&mut cx);
    cx.capture_screenshot(pairing.into()).expect("a picture of the window").save(folder.join("devices-pairing-code.png")).expect("devices-pairing-code.png");
    // The window shows one account: the other one is closed for the backend.
    close_others(&engine, Some(PRIMARY_ACCOUNT_ID), &[&team_id]);

    let recovery_engine = engine.clone();
    let snapshot = Snapshot::of(vault).expect("the vault's lists").named(&account.name).identified(&account.id).with_engine(engine);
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

    let scroll = |cx: &mut VisualTestAppContext, x: f32, y: f32, down: f32| {
        cx.simulate_event(
            window.into(),
            ScrollEvent { position: point(px(x), px(y)), delta: ScrollDelta::Pixels(point(px(0.), px(-down))), ..Default::default() },
        );
        settle(cx);
    };
    let escape = |cx: &mut VisualTestAppContext| {
        cx.simulate_keystrokes(window.into(), "escape");
        settle(cx);
    };

    // The menu of the account, with the other account of this computer.
    click(&mut cx, 116., 69.);
    shoot(&mut cx, "menu-account.png");
    click(&mut cx, 285., 213.);
    shoot(&mut cx, "accounts-manage.png");
    click(&mut cx, 431., 509.);
    shoot(&mut cx, "accounts-confirm-disconnect.png");
    escape(&mut cx);
    escape(&mut cx);
    click(&mut cx, 116., 69.);

    // "Configurer un autre appareil…": the demo account administers a protected vault, so its
    // code waits for a proof; then the sync folder and the guardians.
    click(&mut cx, 120., 456.);
    shoot(&mut cx, "devices-pairing.png");
    click(&mut cx, 379., 327.);
    shoot(&mut cx, "devices-proof.png");
    escape(&mut cx);
    scroll(&mut cx, 600., 400., 500.);
    shoot(&mut cx, "devices-paired.png");
    click(&mut cx, 120., 143.);
    shoot(&mut cx, "devices-folder.png");
    click(&mut cx, 120., 179.);
    shoot(&mut cx, "devices-guardians.png");
    escape(&mut cx);

    // "Gérer les comptes…": the open account, the other one, then a new one.
    click(&mut cx, 116., 69.);
    click(&mut cx, 90., 419.);
    shoot(&mut cx, "accounts-open.png");
    click(&mut cx, 120., 141.);
    shoot(&mut cx, "accounts-other.png");
    click(&mut cx, 120., 177.);
    shoot(&mut cx, "accounts-add.png");
    click(&mut cx, 532., 129.);
    shoot(&mut cx, "accounts-join.png");
    escape(&mut cx);
    // Keep the fictitious account's file, without accessing the system Keychain.
    let mut settings = localvault_gpui::settings::Settings::load();
    settings.disconnect_secondary(&team_id).unwrap();
    settings.save().unwrap();
    click(&mut cx, 116., 69.);
    click(&mut cx, 120., 256.);
    shoot(&mut cx, "accounts-reconnect.png");

    // The window that gives an account back: with its recovery code, then from a guardian.
    for (way, name) in [(Way::Code, "recovery-code.png"), (Way::Guardian, "recovery-guardian.png")] {
        let (engine, team) = (recovery_engine.clone(), team_id.clone());
        let recovery = cx
            .open_offscreen_window(size(px(1140.), px(760.)), move |window, cx| {
                let modal = cx.new(|cx| RecoveryModal::new(engine.clone(), Some((team.clone(), "Équipe".into())), None, true, way, window, cx));
                cx.new(|cx| Root::new(modal, window, cx))
            })
            .expect("an off-screen window");
        settle(&mut cx);
        cx.capture_screenshot(recovery.into()).expect("a picture of the window").save(folder.join(name)).unwrap_or_else(|err| panic!("{name}: {err}"));
    }
}
}
