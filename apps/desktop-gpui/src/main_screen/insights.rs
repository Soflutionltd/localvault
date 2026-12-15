//! The local journal belongs to a single entry. Do not retain events for the rest
//! of the account, or let a late response replace another entry's journal.
use super::*;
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
    let events = answer["events"].as_array().ok_or("Journal illisible.")?;
    let id = item.to_string();
    events.iter().filter(|row| row["account_id"] == account && row["item_id"] == id)
        .map(|row| serde_json::from_value(row.clone()).map_err(|_| "Journal illisible.".to_owned())).collect()
}

fn when(ms: u64) -> String {
    i64::try_from(ms).ok().and_then(|ms| Local.timestamp_millis_opt(ms).single())
        .map_or_else(String::new, |date| date.format("%d/%m/%Y · %H:%M").to_string())
}

impl MainScreen {
    // All values except the identifiers are fixed strings. Never log the contents of a field.
    pub(super) fn record_change(&mut self, id: Uuid, kind: &'static str, label: &'static str, cx: &mut Context<Self>) {
        let vault_id = self.items.iter().find(|row| row.id == id).map(|row| row.vault_id);
        let saved = self.vault.store().record_activity(kind, label, "", Some(id), vault_id);
        if let Err(err) = saved {
            self.show_toast(format!("Modification enregistrée. Journal indisponible : {err}").into(), cx);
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
        if let Some(account) = self.account_id.clone() {
            in_background(self.engine.clone().map(backend_of), window, cx, move |backend| {
                // The encrypted journal retains the most recent 500 events per account.
                let answer = backend(Command::ListActivityLog { account_id: Some(account.clone()), limit: Some(500) })?;
                events_for(&answer, &account, id)
            }, move |this, answer, _, _| {
                if this.selected == Some(id) && matches!(this.journal, Journal::Loading(token) if token == request) {
                    this.journal = Journal::Open(answer);
                }
            });
        } else {
            let item = id.to_string();
            let events = self.vault.store().list_activity(500).map_err(|err| err.to_string());
            self.journal = Journal::Open(events.map(|rows| rows.into_iter()
                .filter(|row| row.item_id.as_ref() == Some(&item)).collect()));
        }
        cx.notify();
    }

    pub(super) fn journal_card(&self, cx: &mut Context<Self>) -> Div {
        let mut card = div().flex().flex_col().gap(px(10.))
            .child(div().flex().items_center().child(
                button("item-journal", "Journal", ButtonTone::Secondary, true)
                    .on_click(cx.listener(|this, _, window, cx| this.open_journal(window, cx)))));
        match &self.journal {
            Journal::Closed => card,
            Journal::Loading(_) => card.child(note("Chargement du journal chiffré…")),
            Journal::Open(Err(err)) => card.child(problem(err.clone())),
            Journal::Open(Ok(events)) if events.is_empty() => card.child(note("Journal vide")),
            Journal::Open(Ok(events)) => {
                let mut rows = Card::default();
                for event in events {
                    rows.push(div().px(px(16.)).py(px(10.)).flex().flex_col().gap(px(3.))
                        .child(div().flex().flex_wrap().justify_between().gap(px(8.))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(event.title.clone()))
                            .child(note(when(event.created_at))))
                        .when(!event.detail.is_empty(), |row| row.child(note(event.detail.clone()))));
                }
                card = card.child(rows.build());
                card
            }
        }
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
        if let Some(account) = self.account_id.clone() {
            in_background(self.engine.clone().map(backend_of), window, cx, move |backend| {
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
        let mut section = div().flex().flex_col().gap(px(8.));
        let mut any = false;
        for (index, alert) in self.audit.report.alerts.iter().filter(|a| a.item_id.as_ref() == Some(&id)).enumerate() {
            if alert.kind == SecurityAlertKind::BreachedPassword && !current_hit {
                continue;
            }
            any = true;
            let tint = match alert.severity {
                AlertSeverity::Critical => danger_color(),
                AlertSeverity::Warning => AMBER,
                AlertSeverity::Notice => accent_color(),
            };
            let key = alert.key.clone();
            let page = alert.action_url.clone().filter(|url| alert.kind == SecurityAlertKind::TwoFaAvailable && url.starts_with("https://"));
            section = section.child(div().flex().flex_col().gap(px(8.)).rounded(px(10.)).p(px(12.)).bg(rgba_hex(tint, 0.1))
                .child(div().flex().gap(px(8.)).child(icon(paths::SHIELD, 16., tint))
                    .child(div().flex_1().min_w_0().text_size(px(13.)).child(alert.detail.clone())))
                .child(div().flex().flex_wrap().justify_end().gap(px(8.))
                    .when_some(page, |row, url| row.child(button(("item-2fa", index), "Activer la 2FA", ButtonTone::Primary, true)
                        .on_click(move |_, _, cx| cx.open_url(&url))))
                    .child(button(("ignore-alert", index), "Ignorer", ButtonTone::Secondary, true)
                        .on_click(cx.listener(move |this, _, window, cx| this.change_alerts(vec![key.clone()], false, window, cx))))));
        }
        let ignored: Vec<_> = self.audit.dismissed.iter()
            .filter(|key| key.split_once(':').is_some_and(|(_, target)| target == id)).cloned().collect();
        if !ignored.is_empty() {
            any = true;
            let count = ignored.len();
            let plural = if count > 1 { "s" } else { "" };
            section = section.child(div().flex().child(button("restore-entry-alerts",
                format!("Réafficher {count} alerte{plural} ignorée{plural}"), ButtonTone::Secondary, true)
                .on_click(cx.listener(move |this, _, window, cx| this.change_alerts(ignored.clone(), true, window, cx)))));
        }
        any.then_some(section)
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
            screen.select_item(other, cx);
            assert!(matches!(screen.journal, Journal::Closed));
            screen.open_journal(window, cx);
            assert!(matches!(&screen.journal, Journal::Open(Ok(events)) if events.is_empty()));
        });
        // Windows keeps the database file locked until the window releases its store.
        drop((screen, slot, _root));
        cx.update(|window, _| window.remove_window());
        cx.run_until_parked();
        std::fs::remove_dir_all(dir).unwrap();
    }
}
