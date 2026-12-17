//! Dispatch application menu actions to the window that owns the account.
//! Never keep an unlocked view alive through the application's global listeners.
use super::*;
use localvault_gpui::app_menu::{self, MenuAccount, MenuCommand};
use localvault_gpui::look::{Look, ZoomStep, zoom_after};
use localvault_gpui::settings::Settings;
use vault_desktop_engine::Command;

fn save_zoom(engine: Option<Engine>, step: ZoomStep) -> Result<u16, String> {
    let Some(engine) = engine else {
        let mut settings = Settings::load();
        settings.ui_zoom = zoom_after(settings.ui_zoom, step);
        settings.save()?;
        return Ok(settings.ui_zoom);
    };
    let mut settings: Settings = serde_json::from_value(engine.run(Command::GetSettings)?)
        .map_err(|err| format!("Réglages illisibles : {err}"))?;
    let zoom = zoom_after(settings.ui_zoom, step);
    settings.ui_zoom = zoom;
    engine.run(Command::SaveSettings { settings: Box::new(settings) })?;
    Ok(zoom)
}

impl UnlockScreen {
    pub(super) fn install_menu(screen: &Entity<Self>, window: &mut Window, cx: &mut App) {
        let handle = window.window_handle();
        let owner = screen.downgrade();
        let (zoom, steps) = async_channel::unbounded();
        app_menu::listen(cx, move |command, cx| {
            let Some(screen) = owner.upgrade() else { return };
            if let MenuCommand::Zoom(step) = command {
                let _ = zoom.try_send(step);
                return;
            }
            // The action may originate inside the same window's key event.
            cx.defer(move |cx| {
                handle.update(cx, |_, window, cx| {
                    screen.update(cx, |this, cx| this.handle_menu(command, window, cx));
                }).ok();
            });
        });
        screen.update(cx, |this, cx| {
            this.refresh_menu(cx);
            // Fast repeated key presses must build on the preceding saved percentage.
            cx.spawn_in(window, async move |this, cx| {
                while let Ok(step) = steps.recv().await {
                    let Ok(engine) = this.update(cx, |this, _| this.engine.clone()) else { break };
                    let outcome = cx.background_spawn(async move { save_zoom(engine, step) }).await;
                    if this.update(cx, |this, cx| {
                        match outcome {
                            Ok(percent) => {
                                this.gate_text = 14. * f32::from(percent) / 100.;
                                if let Phase::Open(screen) = &this.phase {
                                    screen.update(cx, |screen, cx| screen.apply_zoom(percent, cx));
                                }
                                cx.notify();
                            }
                            Err(message) => this.menu_error(message, cx),
                        }
                    }).is_err() {
                        break;
                    }
                }
            }).detach();
        });
    }

    pub(super) fn refresh_menu(&mut self, cx: &mut Context<Self>) {
        if matches!(self.target, Target::Account(_)) {
            self.choices = accounts::accounts();
        }
        let menu = if matches!(self.phase, Phase::Open(_)) {
            accounts::menu_accounts(&localvault_gpui::settings::Settings::load())
        } else { Vec::new() };
        let accounts: Vec<_> = menu.iter().map(|account| MenuAccount {
            id: account.id.clone(),
            name: account.name.clone(),
            unlocked: self.holds.contains_key(&account.id),
        }).collect();
        cx.set_menus(app_menu::menus(&accounts));
        self.gate_text = Look::saved().base_text();
    }

    pub(super) fn menu_error(&mut self, message: String, cx: &mut Context<Self>) {
        match &mut self.phase {
            Phase::Locked { error } => *error = Some(message.into()),
            Phase::Open(screen) => screen.update(cx, |screen, cx| screen.say(message, cx)),
            Phase::Opening => return,
        }
        cx.notify();
    }

    fn handle_menu(&mut self, command: MenuCommand, window: &mut Window, cx: &mut Context<Self>) {
        if self.browser_busy() && (!command.works_locked() || matches!(command, MenuCommand::Account(_))) {
            return;
        }
        if !command.works_locked() {
            if let Phase::Open(screen) = &self.phase {
                self.last_activity.set(Instant::now());
                screen.update(cx, |screen, cx| screen.menu(&command, window, cx));
            } else {
                let message = if matches!(command, MenuCommand::Settings) {
                    app_menu::LOCKED_SETTINGS
                } else {
                    app_menu::LOCKED_ACTION
                };
                self.menu_error(message.into(), cx);
            }
            return;
        }
        match command {
            MenuCommand::Lock => {
                self.lock(window, cx);
            }
            MenuCommand::Hide => cx.hide(),
            MenuCommand::HideOthers => cx.hide_other_apps(),
            MenuCommand::ShowAll => cx.unhide_other_apps(),
            MenuCommand::Quit => cx.quit(),
            MenuCommand::CloseWindow => {
                if self.may_close(window, cx) {
                    window.remove_window();
                }
            }
            MenuCommand::Minimize => window.minimize_window(),
            MenuCommand::ZoomWindow => window.zoom_window(),
            MenuCommand::Fullscreen => window.toggle_fullscreen(),
            MenuCommand::ShowWindow => tray::show(window, cx),
            MenuCommand::Account(id) => {
                if let Phase::Open(screen) = &self.phase {
                    if !screen.read(cx).busy_with_form(cx) {
                        screen.update(cx, |screen, cx| screen.select_registered(&id, window, cx));
                    }
                } else {
                    self.show_account(&id, window, cx);
                }
            }
            MenuCommand::ReportIssue => cx.open_url(app_menu::ISSUES_URL),
            MenuCommand::OpenDataFolder => {
                if let Some(engine) = self.engine.clone() {
                    let job = cx.background_spawn(async move { engine.run(Command::OpenDataFolder) });
                    cx.spawn(async move |this, cx| {
                        if let Err(message) = job.await {
                            this.update(cx, |this, cx| this.menu_error(message, cx)).ok();
                        }
                    }).detach();
                } else if let Some(folder) = localvault_gpui::settings::settings_path().parent() {
                    cx.reveal_path(folder);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    #[gpui_kit::test]
    fn application_actions_reach_the_locked_gate_without_opening_a_vault(cx: &mut gpui_kit::TestAppContext) {
        use super::{Phase, Target, UnlockScreen, app_menu};
        use gpui_kit::*;
        use localvault_gpui::main_screen::OpenSettings;

        cx.update(gpui_kit::component::init);
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let copy = slot.clone();
        let (_root, cx) = cx.add_window_view(move |window, cx| {
            let path = std::env::temp_dir().join("localvault-locked-menu-test").join("vault.db");
            let screen = cx.new(|cx| UnlockScreen::new(Target::Demo(path), window, cx));
            UnlockScreen::install_menu(&screen, window, cx);
            *copy.borrow_mut() = Some(screen.clone());
            gpui_kit::component::Root::new(screen, window, cx)
        });
        let screen = slot.borrow().clone().unwrap();
        cx.dispatch_action(OpenSettings);
        cx.run_until_parked();
        screen.read_with(cx, |screen, _| {
            assert!(matches!(&screen.phase, Phase::Locked { error: Some(message) } if message.as_str() == app_menu::LOCKED_SETTINGS));
            assert!(screen.engine.is_none());
        });
        cx.dispatch_action(app_menu::NewOfKind { kind: "login" });
        cx.run_until_parked();
        screen.read_with(cx, |screen, _| {
            assert!(matches!(&screen.phase, Phase::Locked { error: Some(message) } if message.as_str() == app_menu::LOCKED_ACTION));
            assert!(screen.engine.is_none());
        });
        let generation = screen.update(cx, |screen, _| {
            screen.phase = Phase::Opening;
            screen.revealed = true;
            screen.unlock_generation
        });
        cx.dispatch_action(localvault_gpui::main_screen::LockVault);
        cx.run_until_parked();
        screen.read_with(cx, |screen, _| {
            assert_ne!(screen.unlock_generation, generation);
            assert!(matches!(screen.phase, Phase::Locked { .. }));
            assert!(screen.awaiting_code.is_none());
            assert!(!screen.revealed);
        });
    }
}
