//! Offline selector and combined favorites. Pass a fresh output folder, then
//! optionally --second to open the second account first.
// GPUI only exposes VisualTestAppContext on macOS.
#[cfg(not(target_os = "macos"))]
fn main() -> Result<(), &'static str> {
    Err("Cet exemple de capture nécessite macOS.")
}

#[cfg(target_os = "macos")]
fn main() {
    capture::run();
}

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
        let folder = PathBuf::from(
            std::env::args()
                .nth(1)
                .expect("usage: account_snapshot <folder>"),
        );
        std::fs::create_dir_all(&folder).expect("the folder for the pictures");
        let home = folder.join("home");
        let data = home.join(".localvault");
        assert!(!home.exists(), "Use a fresh output folder");
        std::fs::create_dir_all(&data).unwrap();
        // Set HOME before starting GPUI or the engine. Use only synthetic accounts.
        unsafe { std::env::set_var("HOME", &home) };
        let other_path = data.join("team/vault.db");
        let settings = serde_json::json!({
            "remote_relay_sync": false, "labs_lan_auto_sync": false, "auto_backup_enabled": false,
            "show_website_icons": false, "auto_update": false,
            "profile_name": "Camille Martin", "profile_email": "camille@example.org",
            "active_account_id": "team",
            "accounts": [{"id":"team","name":"Atelier","email":"atelier@example.org","color":"blue","db_path":other_path}]
        });
        std::fs::write(data.join("settings.json"), settings.to_string()).unwrap();
        let engine = localvault_gpui::engine::Engine::start("0.0.0-test").unwrap();
        let first = localvault_gpui::accounts::Account {
            id: "primary".into(),
            name: "Camille Martin".into(),
            db_path: data.join("vault.db"),
        };
        let second = localvault_gpui::accounts::Account {
            id: "team".into(),
            name: "Atelier".into(),
            db_path: other_path,
        };
        for account in [&first, &second] {
            let mut store = demo::open_demo_vault(&account.db_path, "snapshot").unwrap();
            let personal = store.ensure_personal_vault().unwrap();
            store
                .put_item(
                    personal,
                    vault_core::ItemDraft {
                        id: None,
                        kind: vault_core::ItemKind::Login,
                        title: format!("Favori · {}", account.name),
                        username: format!("{}@example.org", account.id),
                        urls: vec![],
                        password: "example".to_owned().into(),
                        totp_uri: None,
                        notes: String::new().into(),
                        custom_fields: vec![],
                        tags: vec![],
                        favorite: true,
                        attachments: vec![],
                        passkeys: vec![],
                    },
                )
                .unwrap();
            let mut vault = localvault_gpui::vault::Vault::synced(account, store).unwrap();
            engine
                .adopt(&account.id, &vault, &account.db_path, true)
                .unwrap();
            vault.managed_by_engine();
        }
        let (active, other) = if std::env::args().nth(2).as_deref() == Some("--second") {
            (&second, &first)
        } else {
            (&first, &second)
        };
        let snapshot = Snapshot::of(engine.opened_vault(&active.id).unwrap())
            .unwrap()
            .named(&active.name)
            .identified(&active.id)
            .with_engine(engine.for_account(&active.id));
        let mut cx = VisualTestAppContext::with_asset_source(
            gpui_kit::platform::current_platform(false),
            std::sync::Arc::new(gpui_kit::assets::Assets),
        );
        cx.update(gpui_kit::init);
        let mut snapshot = Some(snapshot);
        let mut view = None;
        let window = cx
            .open_offscreen_window(size(px(1140.), px(760.)), |window, cx| {
                let screen =
                    cx.new(|cx| MainScreen::new(snapshot.take().expect("one window"), window, cx));
                screen.update(cx, |s, cx| s.include_unlocked(&other.id, cx));
                view = Some(screen.clone());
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
        settle(&mut cx);
        click(&mut cx, 96., 59.);
        shoot(&mut cx, "account.png");
        click(&mut cx, 102., 123.);
        click(&mut cx, 96., 140.);
        shoot(&mut cx, "favorites.png");
        click(&mut cx, 96., 59.);
        shoot(&mut cx, "all.png");
        if active.id == first.id {
            // The newest favorite belongs to the other session. Toggle it through
            // the normal menu command and check both stores, not just the list.
            let favorites = |id: &str| {
                engine
                    .opened_vault(id)
                    .unwrap()
                    .store()
                    .list_all_items()
                    .unwrap()
                    .into_iter()
                    .filter(|item| item.favorite)
                    .count()
            };
            let before = (favorites(&first.id), favorites(&second.id));
            click(&mut cx, 410., 160.);
            click(&mut cx, 410., 160.);
            shoot(&mut cx, "other-entry.png");
            let view = view.unwrap();
            cx.update_window(window.into(), |_, window, cx| {
                view.update(cx, |s, cx| {
                    s.menu(
                        &localvault_gpui::app_menu::MenuCommand::ToggleFavorite,
                        window,
                        cx,
                    )
                });
            })
            .unwrap();
            settle(&mut cx);
            assert_eq!(
                (favorites(&first.id), favorites(&second.id)),
                (before.0, before.1 - 1)
            );
            click(&mut cx, 96., 59.);
            click(&mut cx, 104., 168.);
            shoot(&mut cx, "back.png");
            click(&mut cx, 96., 59.);
            click(&mut cx, 102., 123.);
            click(&mut cx, 96., 386.);
            cx.update_window(window.into(), |_, window, cx| {
                view.update(cx, |s, cx| {
                    s.menu(
                        &localvault_gpui::app_menu::MenuCommand::NewKind(
                            vault_core::ItemKind::Login,
                        ),
                        window,
                        cx,
                    )
                });
            })
            .unwrap();
            shoot(&mut cx, "destination.png");
        } else {
            click(&mut cx, 410., 160.);
            engine.lock(&other.id);
            engine.wait_closed();
            assert!(engine.opened_vault(&other.id).is_none());
            click(&mut cx, 96., 59.);
            shoot(&mut cx, "locked-menu.png");
            click(&mut cx, 104., 212.);
            click(&mut cx, 96., 59.);
            click(&mut cx, 102., 123.);
            shoot(&mut cx, "locked.png");
        }
        engine.lock_all();
        engine.wait_closed();
    }
}
