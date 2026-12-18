//! The local journal belongs to a single entry. Do not retain events for the rest
//! of the account, or let a late response replace another entry's journal.
use super::*;
use crate::language::tr;
use vault_core::{ItemAction, ItemEvent};
use crate::share_ui::{button, in_background, note, problem};
use vault_core::security::{ActivityEvent, AlertSeverity, SecurityAlertKind};
use vault_desktop_engine::Command;

#[derive(Default)]
pub(super) enum Journal {
    #[default]
    Closed,
    Loading(Uuid),
    Open(Result<Vec<ActivityEvent>, String>),
}

fn events_for(answer: &serde_json::Value, account: &str, item: Uuid) -> Result<Vec<ActivityEvent>, String> {
    let events = answer["events"].as_array().ok_or(tr("History unavailable"))?;
    let id = item.to_string();
    events.iter().filter(|row| row["account_id"] == account && row["item_id"] == id)
        .map(|row| serde_json::from_value(row.clone()).map_err(|_| tr("History unavailable").to_owned())).collect()
}

pub(super) fn when(ms: u64) -> String {
    i64::try_from(ms).ok().and_then(|ms| Local.timestamp_millis_opt(ms).single())
        .map_or_else(|| tr("Unknown date").to_owned(), |date| date.format(if crate::language::code() == "en" { "%Y-%m-%d · %H:%M:%S" } else { "%d/%m/%Y · %H:%M:%S" }).to_string())
}

fn action_name(action: ItemAction) -> &'static str {
    match action {
        ItemAction::Created => tr("Created"),
        ItemAction::Edited => tr("Edited"),
        ItemAction::PasswordChanged => tr("Password changed"),
        ItemAction::PasskeyAdded => tr("Passkey added"),
        ItemAction::PasskeyRemoved => tr("Passkey removed"),
        ItemAction::PasskeyUsed => tr("Passkey used"),
        ItemAction::AttachmentAdded => tr("Attachment added"),
        ItemAction::AttachmentRemoved => tr("Attachment removed"),
        ItemAction::Favorited => tr("Added to favorites"),
        ItemAction::Unfavorited => tr("Removed from favorites"),
        ItemAction::Archived => tr("Item archived"),
        ItemAction::Unarchived => tr("Unarchived"),
        ItemAction::Deleted => tr("Moved to trash"),
        ItemAction::Restored => tr("Restored"),
        ItemAction::Rekeyed => tr("Encryption key renewed"),
        ItemAction::Purged | ItemAction::Unknown => tr("Saved version"),
    }
}

fn author(event: &ItemEvent, owner: &str) -> String {
    use vault_core::{ItemOrigin, ItemPlatform};
    let origin = match event.origin {
        ItemOrigin::Agent => tr("MCP agent"),
        ItemOrigin::Desktop => tr("Desktop app"),
        ItemOrigin::Mobile => tr("Mobile app"),
        ItemOrigin::Browser => tr("Browser extension"),
        ItemOrigin::Import => tr("Data import"),
        ItemOrigin::Cli => tr("Command line"),
        ItemOrigin::System => tr("System"),
        ItemOrigin::Unknown => tr("Unknown source"),
    };
    let platform = match event.platform {
        ItemPlatform::Mac => "macOS",
        ItemPlatform::Windows => "Windows",
        ItemPlatform::Linux => "Linux",
        ItemPlatform::Ios => "iOS",
        ItemPlatform::Android => "Android",
        ItemPlatform::Unknown => "",
    };
    let account = if event.own_account {
        if owner.is_empty() { tr("Your account") } else { owner }
    } else {
        event.member.as_deref().unwrap_or_else(|| tr("Unknown author"))
    };
    [account, origin, platform].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
}

fn event_row(label: &'static str, event: &ItemEvent, owner: &str) -> Div {
    div().px(px(16.)).py(px(10.)).flex().flex_col().gap(px(3.))
        .child(div().flex().flex_wrap().justify_between().gap(px(8.))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(label))
            .child(note(when(event.timestamp_ms))))
        .child(div().flex().gap(px(6.)).items_center()
            .child(icon(match event.origin {
                vault_core::ItemOrigin::Agent => "M12 3v4M5 7h14a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V9a2 2 0 0 1 2-2ZM9 12v3m6-3v3",
                vault_core::ItemOrigin::Browser => "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0ZM3 12h18M12 3q-8 9 0 18 8-9 0-18Z",
                vault_core::ItemOrigin::Import => paths::IMPORT,
                vault_core::ItemOrigin::Cli => paths::CODE,
                vault_core::ItemOrigin::Desktop => "M3 4H21V17H3ZM12 17V21M8 21H16",
                vault_core::ItemOrigin::Mobile => "M6 2H18V22H6ZM11 18H13",
                vault_core::ItemOrigin::System => paths::SETTINGS,
                vault_core::ItemOrigin::Unknown => "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0ZM12 7v5l3 2",
            }, 15., accent_color()))
            .child(note(author(event, owner)).flex_1().min_w_0()))
}

fn timeline(events: Option<&[ItemEvent]>, owner: &str) -> Div {
    let Some(events) = events.filter(|events| !events.is_empty()) else {
        return note(tr("History unavailable"));
    };
    let mut rows = Card::default();
    for event in events {
        rows.push(event_row(action_name(event.action), event, owner));
    }
    rows.build()
}

impl MainScreen {
    pub(super) fn load_timeline(&mut self, cx: &mut Context<Self>) {
        self.timeline = None;
        self.last_use = None;
        self.timeline_request = None;
        let Some(id) = self.detail.as_ref().map(|item| item.id) else { return };
        let node = match self.origins.items.get(&id) {
            Some(account) => self.session(account).and_then(|vault| vault.node()),
            None => self.vault.node(),
        };
        let Some(node) = node else {
            // The local demo has no shared sync node.
            self.timeline = self.with_item(id, |store| store.item_history(id)).ok();
            self.last_use = self.with_item(id, |store| store.item_activity(id)).ok()
                .and_then(|events| events.into_iter().find(ActivityEvent::is_usage));
            return;
        };
        let token = Uuid::new_v4();
        self.timeline_request = Some(token);
        let account = self.item_account(id);
        let job = cx.background_spawn(async move {
            let store = node.store().lock().ok()?;
            Some((store.item_history(id).ok(), store.item_activity(id).ok()
                .and_then(|events| events.into_iter().find(ActivityEvent::is_usage))))
        });
        cx.spawn(async move |this, cx| {
            let (history, last_use) = job.await.unwrap_or_default();
            this.update(cx, |this, cx| {
                if this.timeline_request != Some(token) { return }
                this.timeline_request = None;
                if this.selected == Some(id) && this.item_account(id) == account {
                    this.timeline = history;
                    this.last_use = last_use;
                }
                cx.notify();
            }).ok();
        }).detach();
    }

    pub(super) fn log_usage(&mut self, kind: &'static str, cx: &mut Context<Self>) {
        let Some(item) = self.detail.as_ref() else { return };
        let id = item.id;
        if self.with_item(id, |store| store.record_activity(kind, &item.title, "", Some(id), Some(item.vault_id))).is_err() {
            self.show_toast(tr("Local activity unavailable.").into(), cx);
            return;
        }
        self.journal = Journal::Closed;
        self.load_timeline(cx);
    }

    // All values except the identifiers are fixed strings. Never log the contents of a field.
    pub(super) fn record_change(&mut self, id: Uuid, kind: &'static str, label: &'static str, cx: &mut Context<Self>) {
        let vault_id = self.items.iter().find(|row| row.id == id).map(|row| row.vault_id);
        let saved = self.with_item(id, |store| store.record_activity(kind, label, "", Some(id), vault_id));
        if saved.is_err() {
            self.show_toast(tr("Change saved. Local activity could not be recorded.").into(), cx);
        }
    }

    fn open_journal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.journal, Journal::Closed) {
            self.journal = Journal::Closed;
            cx.notify();
            return;
        }
        let Some(id) = self.selected else { return };
        let request = Uuid::new_v4();
        self.journal = Journal::Loading(request);
        if let Some(account) = self.item_account(id) {
            in_background(self.item_engine(id).map(backend_of), window, cx, move |backend| {
                let answer = backend(Command::ListItemActivity { account_id: account.clone(), item_id: id })?;
                events_for(&answer, &account, id)
            }, move |this, answer, _, _| {
                if this.selected == Some(id) && matches!(this.journal, Journal::Loading(token) if token == request) {
                    this.journal = Journal::Open(answer);
                }
            });
        } else {
            self.journal = Journal::Open(self.vault.store().item_activity(id).map_err(|err| err.to_string()));
        }
        cx.notify();
    }

    pub(super) fn journal_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let expanded = !matches!(self.journal, Journal::Closed);
        let tone = if expanded { ButtonTone::Primary } else { ButtonTone::Secondary };
        small_button("item-journal", tr("History"), tone)
            .when(expanded, |button| button.border_1().border_color(rgb(accent_color())))
            .debug_selector(|| "item-journal".into())
            .on_click(cx.listener(|this, _, window, cx| this.open_journal(window, cx)))
    }

    pub(super) fn last_use_note(&self) -> Option<Div> {
        self.last_use.as_ref().map(|event| {
            note(format!("{} · {} · {}", tr("Last use on this device"), when(event.created_at),
                crate::settings_page::activity::action(event)))
        })
    }

    pub(super) fn journal_card(&self) -> Option<Stateful<Div>> {
        if matches!(self.journal, Journal::Closed) {
            return None;
        }
        let owner = self.selected.and_then(|id| self.item_account(id))
            .and_then(|id| self.account_rows.iter().find(|row| row.0 == id).map(|row| row.1.as_ref()))
            .unwrap_or(self.account_name.as_ref());
        let card = div().flex().flex_col().gap(px(10.))
            .child(if self.timeline_request.is_some() {
                note(tr("Loading history…"))
            } else {
                timeline(self.timeline.as_deref(), owner)
            });
        let content = match &self.journal {
            Journal::Loading(_) if self.timeline_request.is_some() => card,
            Journal::Closed => card,
            Journal::Loading(_) => card.child(note(tr("Loading history…"))),
            Journal::Open(Err(_)) => card.child(problem(tr("Local activity unavailable."))),
            Journal::Open(Ok(events)) if events.is_empty() => card,
            Journal::Open(Ok(events)) => {
                let mut rows = Card::default();
                for event in events {
                    rows.push(div().px(px(16.)).py(px(10.)).flex().flex_col().gap(px(3.))
                        .child(div().flex().flex_wrap().justify_between().gap(px(8.))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(crate::settings_page::activity::action(event)))
                            .child(note(when(event.created_at)))));

                }
                card.child(note(tr("Recent local activity"))).child(rows.build())
            }
        };
        Some(div().id("entry-activity-scroll")
            .debug_selector(|| "entry-activity-scroll".into())
            .max_h(px(320.)).overflow_y_scroll().child(content))
    }

    fn change_alerts(&mut self, keys: Vec<String>, restore: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.selected else { return };
        let id = item.to_string();
        if keys.is_empty() || !keys.iter().all(|key| key.split_once(':').is_some_and(|(_, target)| target == id)) {
            return;
        }
        let count = keys.len();
        let done = move |this: &mut Self, result: Result<(), String>, cx: &mut Context<Self>| {
            this.reload_items(None, cx);
            match result {
                Err(message) => this.show_toast(message.into(), cx),
                Ok(()) if this.selected == Some(item) => {
                    let message = match (restore, count) {
                        (false, _) => "Alerte ignorée.",
                        (true, 1) => "Alerte ignorée réaffichée.",
                        _ => "Alertes ignorées réaffichées.",
                    };
                    this.show_toast(message.into(), cx);
                }
                Ok(()) => {}
            }
        };
        if let Some(account) = self.item_account(item) {
            in_background(self.item_engine(item).map(backend_of), window, cx, move |backend| {
                for alert_key in keys {
                    let account_id = Some(account.clone());
                    backend(if restore {
                        Command::RestoreSecurityAlert { account_id, alert_key }
                    } else {
                        Command::DismissSecurityAlert { account_id, alert_key }
                    })?;
                }
                Ok(())
            }, move |this, result, _, cx| done(this, result, cx));
        } else {
            let result = {
                let store = self.vault.store();
                keys.iter().try_for_each(|key| if restore { store.restore_alert(key) } else { store.dismiss_alert(key) })
            };
            done(self, result.map_err(|err| err.to_string()), cx);
        }
    }

    pub(super) fn entry_alerts(&self, item: &Item, cx: &mut Context<Self>) -> Option<Div> {
        if !self.check_health || item.deleted || item.archived {
            return None;
        }
        let id = item.id.to_string();
        // The audit can outlive a failed refresh. Never apply an old hit to new credentials.
        let current_hit = self.breached.contains_key(&item.id)
            && password_revision(item).is_some_and(|rev| self.checked_revisions.get(&item.id) == Some(&rev));
        let active: Vec<_> = self.audit.report.alerts.iter()
            .filter(|a| a.item_id.as_ref() == Some(&id)
                && (a.kind != SecurityAlertKind::BreachedPassword || current_hit))
            .collect();
        let ignored: Vec<_> = self.audit.dismissed.iter()
            .filter(|key| key.split_once(':').is_some_and(|(_, target)| target == id)).cloned().collect();
        let incident = self.watch.feeds.incidents.incident(&item.urls);
        if active.is_empty() && ignored.is_empty() && incident.is_none() { return None }
        let count = active.len() + usize::from(incident.is_some());
        let critical = active.iter().any(|a| a.severity == AlertSeverity::Critical);
        let color = if critical { danger_color() } else { accent_color() };
        let target = Popover::Alerts(item.id);
        let open = self.popover == Some(target);
        let bell = div().relative().flex_none().child(
            div().id("entry-notifications").cursor_pointer().relative().size(px(38.)).rounded_full()
                .flex().justify_center().items_center()
                .bg(if open { rgba_hex(color, 0.13) } else { neutral_tint(0.045) })
                .hover(move |d| d.bg(rgba_hex(color, 0.12)))
                .child(icon(paths::BELL, 19., if count == 0 { secondary_color() } else { color }))
                .when(count > 0, |d| d.child(div().absolute().top(px(-3.)).right(px(-3.)).rounded_full()
                    .min_w(px(17.)).h(px(17.)).px(px(4.)).bg(rgb(color)).text_color(rgb(0xffffff))
                    .text_size(px(11.)).font_weight(FontWeight::BOLD).flex().items_center().justify_center()
                    .child(count.to_string())))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_popover(target, cx))));
        if !open { return Some(bell) }
        let mut section = Self::column_popover("entry-alerts").right_0().top(px(45.)).w(px(332.))
            .max_h(px(320.)).p(px(10.)).gap(px(8.))
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(div().flex_none().flex().items_center().justify_between().pl(px(4.))
                .child(div().font_weight(FontWeight::SEMIBOLD).child("Sécurité de cette fiche"))
                .child(icon_button("close-entry-alerts", paths::CLOSE, 14., secondary_color())
                    .on_click(cx.listener(|this, _, _, cx| this.close_popover(cx)))));
        if let Some(date) = incident {
            let when = chrono::NaiveDate::parse_from_str(&date, "%Y-%m-%d")
                .map(|day| day.format("%d/%m/%Y").to_string()).unwrap_or(date);
            section = section.child(div().flex_none().rounded(px(10.)).p(px(12.)).bg(rgba_hex(AMBER, 0.1))
                .text_size(px(13.)).child(format!("Fuite de données du {when} sur un site associé à cette fiche. Vérifiez votre compte. Cette alerte ne confirme pas que votre mot de passe a fuité.")));
        }
        for (index, alert) in active.into_iter().enumerate() {
            let tint = match alert.severity {
                AlertSeverity::Critical => danger_color(),
                AlertSeverity::Warning => AMBER,
                AlertSeverity::Notice => accent_color(),
            };
            let key = alert.key.clone();
            let page = alert.action_url.clone().filter(|url| alert.kind == SecurityAlertKind::TwoFaAvailable && url.starts_with("https://"));
            section = section.child(div().flex_none().flex().flex_col().gap(px(8.)).rounded(px(10.)).p(px(12.)).bg(rgba_hex(tint, 0.1))
                .child(div().flex().gap(px(8.)).child(icon(paths::SHIELD, 16., tint))
                    .child(div().flex_1().min_w_0().text_size(px(13.)).child(alert.detail.clone())))
                .child(div().flex().flex_wrap().justify_end().gap(px(8.))
                    .when_some(page, |row, url| row.child(button(("item-2fa", index), "Activer la 2FA", ButtonTone::Primary, true)
                        .on_click(move |_, _, cx| cx.open_url(&url))))
                    .child(button(("ignore-alert", index), "Ignorer", ButtonTone::Secondary, true)
                        .on_click(cx.listener(move |this, _, window, cx| this.change_alerts(vec![key.clone()], false, window, cx))))));
        }
        if !ignored.is_empty() {
            let count = ignored.len();
            let plural = if count > 1 { "s" } else { "" };
            section = section.child(div().flex().child(button("restore-entry-alerts",
                format!("Réafficher {count} alerte{plural} ignorée{plural}"), ButtonTone::Secondary, true)
                .on_click(cx.listener(move |this, _, window, cx| this.change_alerts(ignored.clone(), true, window, cx)))));
        }
        Some(bell.child(deferred(section).with_priority(1)))
    }
}

#[cfg(test)]
mod tests {
    use super::{Uuid, events_for};
    use serde_json::json;

    #[test]
    fn journal_filters_both_account_and_entry_and_reports_unreadable_data() {
        let id = Uuid::new_v4();
        let event = json!({"id": 1, "created_at": 123, "title": "Élément enregistré.", "kind": "item_created",
            "detail": "", "account_id": "a", "item_id": id, "vault_id": null});
        let answer = json!({"events": [
            {"account_id": "b", "item_id": id}, {"account_id": "a", "item_id": Uuid::new_v4()},
            {"account_id": "a", "item_id": null}, event
        ]});
        let rows = events_for(&answer, "a", id).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].kind, "item_created");
        assert!(events_for(&json!({}), "a", id).is_err());
    }

    #[gpui_kit::test]
    fn journal_and_ignored_alerts_stay_with_their_entry(cx: &mut gpui_kit::TestAppContext) {
        use super::{Journal, MainScreen, Snapshot};
        use gpui_kit::AppContext as _;
        cx.update(gpui_kit::component::init);
        let dir = std::env::temp_dir().join(format!("localvault-journal-{}", Uuid::new_v4()));
        let mut store = crate::demo::open_demo_vault(&dir.join("vault.db"), "correct horse").unwrap();
        let other = store.list_all_items().unwrap()[0].id;
        let vault = store.list_vaults().unwrap()[0].id;
        let entry = store.put_item(vault, vault_core::ItemDraft {
            id: None, kind: vault_core::ItemKind::Login, title: "Forum".into(), username: "Camille".into(),
            urls: vec!["http://forum.exemple.fr".into()], password: "abc".to_string().into(),
            totp_uri: None, notes: String::new().into(), custom_fields: Vec::new(), tags: Vec::new(),
            favorite: false, attachments: Vec::new(), passkeys: Vec::new(),
        }).unwrap();
        let snapshot = Snapshot::read(store).unwrap();
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let copy = slot.clone();
        let (_root, cx) = cx.add_window_view(move |window, cx| {
            let screen = cx.new(|cx| MainScreen::new(snapshot, window, cx));
            *copy.borrow_mut() = Some(screen.clone());
            gpui_kit::component::Root::new(screen, window, cx)
        });
        let screen = slot.borrow().clone().unwrap();
        screen.update_in(cx, |screen, window, cx| {
            screen.select_item(entry.id, cx);
            screen.check_health = true;
            let key = format!("weak_password:{}", entry.id);
            let unrelated = format!("weak_password:{other}");
            assert!(screen.entry_alerts(&entry, cx).is_some());
            let alert_menu = super::Popover::Alerts(entry.id);
            screen.toggle_popover(alert_menu, cx);
            assert!(screen.entry_alerts(&entry, cx).is_some());
            screen.select_item(other, cx);
            assert!(screen.popover.is_none());
            screen.select_item(entry.id, cx);
            screen.check_health = false;
            assert!(screen.entry_alerts(&entry, cx).is_none());
            screen.check_health = true;
            screen.change_alerts(vec![unrelated.clone()], false, window, cx);
            assert!(!screen.audit.dismissed.contains(&unrelated));
            screen.change_alerts(vec![key.clone()], false, window, cx);
            assert!(screen.audit.dismissed.contains(&key));
            assert!(!screen.audit.report.alerts.iter().any(|a| a.key == key));
            screen.change_alerts(vec![key.clone()], true, window, cx);
            assert!(screen.audit.report.alerts.iter().any(|a| a.key == key));
            // Inject an old result, without ever making a network request.
            let request = Uuid::new_v4();
            screen.leaks = super::Leaks::Checking;
            screen.leak_request = Some(request);
            let mut older = super::password_revision(&entry).unwrap();
            older.1 = older.1.wrapping_add(1);
            // Keep the last report in memory, as on a failed audit refresh.
            let revision = super::password_revision(&entry).unwrap();
            screen.checked_revisions.insert(entry.id, revision);
            screen.breached.insert(entry.id, 4);
            screen.reload(cx);
            screen.audit.report.alerts.retain(|a| a.kind == super::SecurityAlertKind::BreachedPassword);
            assert!(screen.entry_alerts(&entry, cx).is_some());
            screen.checked_revisions.insert(entry.id, older);
            assert!(screen.entry_alerts(&entry, cx).is_none());
            screen.breached.clear();
            screen.checked_revisions.clear();
            screen.finish_check(request, [(entry.id, older)].into(), Ok([(entry.id, 4)].into()), cx);
            assert!(screen.breached.is_empty() && screen.leaks == super::Leaks::Ready);
            assert!(!screen.watch.password_check_recorded());
            screen.leak_request = Some(request);
            screen.leaks = super::Leaks::Checking;
            screen.set_leak_check(false, cx);
            screen.finish_check(request, [(entry.id, super::password_revision(&entry).unwrap())].into(), Ok([(entry.id, 4)].into()), cx);
            assert!(screen.breached.is_empty() && screen.leaks == super::Leaks::Off);
            screen.set_archived(entry.id, true, cx);
            screen.set_archived(entry.id, false, cx);
            screen.select_item(entry.id, cx);
            screen.open_journal(window, cx);
            let Journal::Open(Ok(events)) = &screen.journal else { panic!("journal unavailable") };
            assert_eq!(events[0].kind, "item_unarchived");
            assert_eq!(events[1].kind, "item_archived");
            assert!(events.iter().all(|e| e.detail.is_empty()));
            screen.log_usage("field_view", cx);
            assert_eq!(screen.last_use.as_ref().unwrap().kind, "field_view");
            screen.select_item(other, cx);
            assert!(screen.last_use.is_none());
            assert!(matches!(screen.journal, Journal::Closed));
            screen.open_journal(window, cx);
            assert!(matches!(&screen.journal, Journal::Open(Ok(events)) if events.is_empty()));
        });
        cx.run_until_parked();
        let history = cx.debug_bounds("item-journal").expect("history action");
        let panel = cx.debug_bounds("entry-activity-scroll").expect("expanded history");
        assert!(panel.top() >= history.bottom());
        cx.simulate_click(history.center(), gpui_kit::Modifiers::none());
        cx.run_until_parked();
        assert!(cx.debug_bounds("entry-activity-scroll").is_none());
        assert_eq!(cx.debug_bounds("item-journal"), Some(history));
        cx.simulate_click(history.center(), gpui_kit::Modifiers::none());
        cx.run_until_parked();
        assert!(cx.debug_bounds("entry-activity-scroll").is_some());
        // Windows keeps the database file locked until the window releases its store.
        drop((screen, slot, _root));
        cx.update(|window, _| window.remove_window());
        cx.run_until_parked();
        std::fs::remove_dir_all(dir).unwrap();
    }
}
