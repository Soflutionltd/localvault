//! Native menu bar for the single GPUI window. Only the real application
//! installs the event handlers. Offscreen renderers never create system UI.
use super::*;
use localvault_gpui::{login, settings::Settings};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};

#[derive(Default)]
pub(super) struct Tray {
    icon: Option<TrayIcon>,
    menu_on_click: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Action { Open, Lock, Quit, LeftClick }

fn command(id: &str) -> Option<Action> {
    match id {
        "tray_open" => Some(Action::Open),
        "tray_lock" => Some(Action::Lock),
        "tray_quit" => Some(Action::Quit),
        _ => None,
    }
}

fn icon() -> Result<Icon, Box<dyn std::error::Error>> {
    let png = ::image::load_from_memory(include_bytes!("../assets/tray.png"))?.into_rgba8();
    let (width, height) = png.dimensions();
    Ok(Icon::from_rgba(png.into_raw(), width, height)?)
}

fn create(menu_on_click: bool) -> Result<TrayIcon, Box<dyn std::error::Error>> {
    let open = MenuItem::with_id("tray_open", "Ouvrir LocalVault", true, None);
    let lock = MenuItem::with_id("tray_lock", "Verrouiller LocalVault", true, None);
    let separator = PredefinedMenuItem::separator();
    let quit = MenuItem::with_id("tray_quit", "Quitter complètement LocalVault", true, None);
    let menu = Menu::with_items(&[&open, &lock, &separator, &quit])?;
    Ok(TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("LocalVault")
        .with_menu_on_left_click(menu_on_click)
        .with_icon(icon()?)
        .build()?)
}

fn listen() -> async_channel::Receiver<Action> {
    let (sender, events) = async_channel::unbounded();
    let menu = sender.clone();
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        if let Some(action) = command(event.id().as_ref()) {
            let _ = menu.try_send(action);
        }
    }));
    TrayIconEvent::set_event_handler(Some(move |event| {
        if matches!(event, TrayIconEvent::Click {
            button: MouseButton::Left, button_state: MouseButtonState::Up, ..
        }) {
            let _ = sender.try_send(Action::LeftClick);
        }
    }));
    events
}

pub(super) fn show(window: &mut Window, cx: &mut App) {
    #[cfg(target_os = "macos")]
    cx.set_activation_policy(ActivationPolicy::Regular);
    cx.activate(true);
    window.activate_window();
    // Returning from accessory mode can show an active app with no key window.
    // Repair that single transition, never take focus from another app or dialog.
    #[cfg(target_os = "macos")]
    window.on_next_frame(|window, _| {
        let Some(mtm) = objc2::MainThreadMarker::new() else { return };
        let Some(native) = native_window(window) else { return };
        let app = objc2_app_kit::NSApplication::sharedApplication(mtm);
        if app.isActive() && app.keyWindow().is_none() && native.isVisible() && !native.isMiniaturized() {
            native.makeKeyWindow();
        }
    });
}

impl UnlockScreen {
    pub(super) fn configure_tray(&mut self, keep: bool, menu: bool, cx: &mut Context<Self>) {
        self.tray.menu_on_click = menu;
        if !keep {
            self.tray.icon = None;
        } else if let Some(icon) = &self.tray.icon {
            icon.set_show_menu_on_left_click(menu);
        } else {
            match create(menu) {
                Ok(icon) => self.tray.icon = Some(icon),
                // The system tray is optional on Linux. On desktops without a watcher
                // keep the window accessible and let its close button quit the app.
                Err(err) if cfg!(target_os = "linux") && err.to_string().contains("StatusNotifierWatcher") => {
                    self.tray.icon = None;
                }
                Err(_) => self.menu_error("Barre de menus indisponible.".into(), cx),
            }
        }
    }

    /// The window can only disappear if the user has a way back to it.
    pub(super) fn may_close(&mut self, window: &mut Window, cx: &mut App) -> bool {
        self.stop_touch();
        if self.tray.icon.is_none() {
            return true;
        }
        if cfg!(target_os = "macos") {
            cx.hide();
            #[cfg(target_os = "macos")]
            cx.set_activation_policy(ActivationPolicy::Accessory);
        } else {
            window.minimize_window();
        }
        false
    }

    pub(super) fn install_tray(&mut self, hidden: bool, window: &mut Window, cx: &mut Context<Self>) {
        let settings = Settings::load().normalized();
        let events = listen();
        self.configure_tray(settings.keep_in_menu_bar || hidden, settings.menu_bar_click_action == "menu", cx);
        let owner = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            owner.update(cx, |this, cx| this.may_close(window, cx)).unwrap_or(true)
        });
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(action) = events.recv().await {
                if this.update_in(cx, |this, window, cx| match action {
                    Action::LeftClick if this.tray.menu_on_click => {}
                    Action::Open | Action::LeftClick => this.show_window(window, cx),
                    Action::Lock => this.lock(window, cx),
                    Action::Quit => cx.quit(),
                }).is_err() {
                    break;
                }
            }
        }).detach();
        // Windows also has its own startup switch. Only change it on an explicit settings edit.
        if !cfg!(windows) && matches!(self.target, Target::Account(_)) && self.engine.is_some() {
            let sync = cx.background_spawn(async move { login::apply(settings.launch_at_login) });
            cx.spawn(async move |this, cx| {
                if let Err(message) = sync.await {
                    this.update(cx, |this, cx| this.menu_error(message, cx)).ok();
                }
            }).detach();
        }
        if !hidden {
            cx.activate(true);
        } else if self.may_close(window, cx) {
            self.show_window(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_known_items_are_dispatched_and_the_bundled_icon_decodes() {
        use super::{command, icon, Action};
        assert_eq!(command("tray_open"), Some(Action::Open));
        assert_eq!(command("tray_lock"), Some(Action::Lock));
        assert_eq!(command("tray_quit"), Some(Action::Quit));
        assert_eq!(command("quit"), None);
        assert!(icon().is_ok());
    }
}
