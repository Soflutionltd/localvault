//! Only the live, unlocked sessions can supply rows for this local journal.
use super::*;
use crate::{
    language::tr,
    share_ui::{button, note, problem},
};
use chrono::{Local, TimeZone};
use std::collections::BTreeMap;
use vault_core::security::ActivityEvent;
use vault_desktop_engine::SecurityActivity;

const PAGE: usize = 30;
const SOURCES: [&str; 5] = ["All activity", "App", "AI agents", "Browser", "Alerts"];

#[derive(Default)]
pub(super) struct ActivityLog {
    rows: Vec<SecurityActivity>,
    request: Option<uuid::Uuid>,
    failed: bool,
    expanded: bool,
    account: Option<String>,
    vault: Option<(String, String)>,
    source: usize,
    extra: usize,
}

fn source(kind: &str) -> usize {
    match kind {
        "agent" => 2,
        "agent_alert" => 4,
        "passkey_sign" | "browser_read" | "browser_fill" | "browser_totp" => 3,
        _ => 1,
    }
}

pub(crate) fn action(event: &ActivityEvent) -> String {
    let label = match event.kind.as_str() {
        "agent_alert" if event.detail == "locked" => "Automatic lock following AI agent activity",
        "agent_alert" => "Agent read threshold reached",
        "agent" => match event.detail.as_str() {
            detail if detail.starts_with("two-factor") => "Two-factor code read",
            "password read by an agent" => "Password read",
            detail if detail.starts_with("file ") && event.is_usage() => "Attachment read",
            detail if detail.starts_with("field ") => "Field read",
            "created by an agent" => "Created",
            "updated by an agent" => "Edited",
            "password changed by an agent" => "Password changed",
            "archived by an agent" => "Item archived",
            "restored by an agent" => "Restored",
            "moved to the trash by an agent" => "Moved to trash",
            "file attached by an agent" => "Attachment added",
            "deleted permanently by an agent" => "Permanently deleted",
            "copied by an agent" => "Item copied",
            "moved by an agent" => "Item moved",
            _ if event.is_usage() => "Item read",
            _ => "Activity",
        },
        "item_created" => "Created",
        "item_updated" => "Edited",
        "item_archived" => "Item archived",
        "item_unarchived" => "Unarchived",
        "item_deleted" => "Moved to trash",
        "item_restored" => "Restored",
        "item_shared" => "Item shared.",
        "field_copy" => "Field copied",
        "field_view" => "Field revealed",
        "browser_fill" => "Credentials supplied for autofill",
        "browser_read" => "Item read",
        "browser_totp" => "Two-factor code read",
        "passkey_sign" => "Passkey used",
        "unlock" | "unlock_success" => "Vault unlocked",
        "unlock_failed" => "Unlock failed",
        "export" => "Export",
        "tfa_refresh" => "Two-factor directory updated",
        "hibp_check" | "breach_check" => "Breach check",
        "device_confirmed" => "Device confirmed",
        "master_password_changed" => "Password changed",
        "totp_enabled" | "totp_replaced" => "Two-factor settings changed",
        "recovery_code_created" | "recovery_code_revoked" => "Recovery settings changed",
        _ => return event.title.clone(),
    };
    let actor = source(&event.kind);
    if actor == 4 {
        return tr(label).to_owned();
    }
    let actor = if actor == 2 {
        "AI agent"
    } else {
        SOURCES[actor]
    };
    format!("{} · {}", tr(actor), tr(label))
}

fn stamp(ms: u64) -> String {
    i64::try_from(ms)
        .ok()
        .and_then(|ms| Local.timestamp_millis_opt(ms).single())
        .map_or_else(
            || tr("Unknown date").to_owned(),
            |d| {
                d.format(if crate::language::code() == "en" {
                    "%Y-%m-%d · %H:%M:%S"
                } else {
                    "%d/%m/%Y · %H:%M:%S"
                })
                .to_string()
            },
        )
}

fn tone(selected: bool) -> ButtonTone {
    if selected {
        ButtonTone::Primary
    } else {
        ButtonTone::Secondary
    }
}

impl ActivityLog {
    fn accepts(&self, row: &SecurityActivity) -> bool {
        self.account.as_ref().is_none_or(|id| id == &row.0)
            && self.vault.as_ref().is_none_or(|(account, vault)| {
                account == &row.0 && row.3.vault_id.as_ref() == Some(vault)
            })
            && (self.source == 0
                || self.source == source(&row.3.kind)
                || (self.source == 2 && row.3.kind == "agent_alert"))
    }
}

impl SettingsPage {
    pub(super) fn refresh_activity(&mut self, cx: &mut Context<Self>) {
        let Some(engine) = self.engine.clone() else {
            return;
        };
        let request = uuid::Uuid::new_v4();
        self.activity_log.request = Some(request);
        self.activity_log.failed = false;
        self.activity_log.rows.clear();
        let job = cx.background_spawn(async move { engine.security_activity() });
        cx.spawn(async move |this, cx| {
            let rows = job.await;
            this.update(cx, |this, cx| {
                let log = &mut this.activity_log;
                if log.request != Some(request) {
                    return;
                }
                log.request = None;
                log.failed = rows.is_err();
                if let Ok(rows) = rows {
                    log.rows = rows
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(super) fn activity_block(&self, cx: &mut Context<Self>) -> AnyElement {
        let log = &self.activity_log;
        let mut panel = div()
            .flex()
            .flex_col()
            .p(px(16.))
            .gap(px(10.))
            .rounded(px(12.))
            .bg(rgb(surface_color()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(tr("Security activity")),
                    )
                    .child(
                        button(
                            "activity-toggle",
                            if log.expanded {
                                tr("Hide history")
                            } else {
                                tr("View history")
                            },
                            ButtonTone::Secondary,
                            true,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.activity_log.expanded = !this.activity_log.expanded;
                            if this.activity_log.expanded {
                                this.refresh_activity(cx)
                            }
                            cx.notify();
                        })),
                    ),
            )
            .child(note(format!(
                "{} · {}",
                tr("Encrypted on this device"),
                match std::env::consts::OS {
                    "macos" => "macOS",
                    "windows" => "Windows",
                    "linux" => "Linux",
                    other => other,
                }
            )));
        if log.request.is_some() {
            return panel.child(note(tr("Loading history…"))).into_any_element();
        }
        if log.failed {
            panel = panel.child(problem(tr("Local activity unavailable.")))
        }
        let scope = |row: &&SecurityActivity| log.account.as_ref().is_none_or(|id| id == &row.0);
        for (key, kinds) in [
            (
                "Last unlock on this device",
                &["unlock", "unlock_success"][..],
            ),
            ("Agent read threshold reached", &["agent_alert"][..]),
        ] {
            if let Some((_, name, _, event)) = log
                .rows
                .iter()
                .filter(scope)
                .find(|row| kinds.contains(&row.3.kind.as_str()))
            {
                let label = if event.kind == "agent_alert" {
                    action(event)
                } else {
                    tr(key).to_owned()
                };
                let text = format!("{} · {} · {}", label, name, stamp(event.created_at));
                panel = panel.child(if event.kind == "agent_alert" {
                    problem(text)
                } else {
                    note(text)
                });
            }
        }
        if !log.expanded {
            return panel.into_any_element();
        }
        let strip = || div().flex().flex_wrap().gap(px(6.));
        let accounts: BTreeMap<_, _> = log
            .rows
            .iter()
            .map(|row| (row.0.clone(), row.1.clone()))
            .collect();
        let vaults: BTreeMap<_, _> = log
            .rows
            .iter()
            .filter(scope)
            .filter_map(|row| {
                Some((
                    (row.0.clone(), row.3.vault_id.clone()?),
                    if log.account.is_none() && accounts.len() > 1 {
                        format!("{} · {}", row.1, row.2)
                    } else {
                        row.2.clone()
                    },
                ))
            })
            .collect();
        let mut account_bar = strip().child(
            button(
                "activity-refresh",
                tr("Refresh"),
                ButtonTone::Secondary,
                true,
            )
            .on_click(cx.listener(|this, _, _, cx| this.refresh_activity(cx))),
        );
        for (index, (account, name)) in std::iter::once((None, tr("All accounts").to_owned()))
            .chain(accounts.into_iter().map(|(id, name)| (Some(id), name)))
            .enumerate()
        {
            account_bar = account_bar.child(
                button(
                    ("log-account", index),
                    name,
                    tone(log.account == account),
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.activity_log.account = account.clone();
                    this.activity_log.vault = None;
                    this.activity_log.extra = 0;
                    cx.notify();
                })),
            );
        }
        panel = panel.child(account_bar);
        let mut vault_bar = strip();
        for (index, (vault, name)) in std::iter::once((None, tr("All vaults").to_owned()))
            .chain(vaults.into_iter().map(|(id, name)| (Some(id), name)))
            .enumerate()
        {
            vault_bar = vault_bar.child(
                button(("log-vault", index), name, tone(log.vault == vault), true).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.activity_log.vault = vault.clone();
                        this.activity_log.extra = 0;
                        cx.notify();
                    }),
                ),
            );
        }
        panel = panel.child(vault_bar);
        let mut source_bar = strip();
        for (index, label) in SOURCES.into_iter().enumerate() {
            source_bar = source_bar.child(
                button(
                    ("log-source", index),
                    tr(label),
                    tone(log.source == index),
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.activity_log.source = index;
                    this.activity_log.extra = 0;
                    cx.notify();
                })),
            );
        }
        panel = panel.child(source_bar);
        let mut rows = log.rows.iter().filter(|row| log.accepts(row)).peekable();
        if rows.peek().is_none() && !log.failed {
            panel = panel.child(note(tr("No activity")))
        }
        for (_, name, vault, event) in rows.by_ref().take(PAGE + log.extra) {
            let mut context = vec![name.as_str()];
            if !vault.is_empty() {
                context.push(vault)
            }
            if event.item_id.is_some() && !event.kind.starts_with("item_") {
                context.push(&event.title)
            }
            panel = panel.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .py(px(6.))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(4.))
                            .child(div().font_weight(FontWeight::MEDIUM).child(action(event)))
                            .child(note(stamp(event.created_at))),
                    )
                    .child(note(context.join(" · "))),
            );
        }
        panel
            .when(rows.next().is_some(), |panel| {
                panel.child(
                    button(
                        "activity-next",
                        tr("Show more"),
                        ButtonTone::Secondary,
                        true,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.activity_log.extra += PAGE;
                        cx.notify()
                    })),
                )
            })
            .into_any_element()
    }
}
