//! Derived navigation only. No additional secrets are loaded for the sidebar.
use super::*;
use crate::language::tr;
use vault_core::AgentAccess;

const CLOCK: &str = "M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0M12 6v6l4 2";
const BOT: &str =
    "M12 3v4M5 7h14a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V9a2 2 0 0 1 2-2ZM9 12v3m6-3v3";
const CALENDAR: &str =
    "M5 5h14q2 0 2 2v12q0 2-2 2H5q-2 0-2-2V7q0-2 2-2M7 3v4m10-4v4M3 10h18M9 14h6m-6 3h3";
const EXPIRED: &str =
    "M5 5h14q2 0 2 2v12q0 2-2 2H5q-2 0-2-2V7q0-2 2-2M7 3v4m10-4v4M3 10h18M10 14l4 4m0-4-4 4";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Quick {
    Codes,
    Agents,
    Expired,
    Upcoming,
}

impl Quick {
    pub(super) fn dated(self) -> bool {
        matches!(self, Self::Expired | Self::Upcoming)
    }
}

fn bucket(days: i64) -> Option<Quick> {
    match days {
        ..0 => Some(Quick::Expired),
        0..=30 => Some(Quick::Upcoming),
        _ => None,
    }
}

impl MainScreen {
    pub(super) fn dated_view(&self) -> bool {
        matches!(self.nav, Nav::Quick(view) if view.dated())
    }

    pub(super) fn list_order(&self) -> SortMode {
        if self.dated_view() {
            self.date_sort
        } else {
            self.sort
        }
    }

    pub(super) fn quick_match(&self, view: Quick, item: &ItemRow) -> bool {
        match view {
            Quick::Codes => item.has_totp,
            Quick::Agents => self
                .vaults
                .iter()
                .any(|v| v.id == item.vault_id && v.agents != AgentAccess::None),
            Quick::Expired | Quick::Upcoming => item
                .expiry
                .is_some_and(|date| bucket((date - self.today).num_days()) == Some(view)),
        }
    }

    pub(super) fn quick_row(&self, view: Quick, cx: &mut Context<Self>) -> Stateful<Div> {
        let (id, label, path, color) = match view {
            Quick::Codes => ("nav-codes", "2FA codes", CLOCK, accent_color()),
            Quick::Agents => ("nav-agents", "Agent access", BOT, 0x965cda),
            Quick::Expired => ("nav-expired", "Expired items", EXPIRED, danger_color()),
            Quick::Upcoming => ("nav-upcoming", "Next 30 days", CALENDAR, 0xe58912),
        };
        let count = self.count(|row| self.quick_match(view, row));
        let nav = Nav::Quick(view);
        self.nav_item(
            id,
            icon(path, 17., color).into_any_element(),
            tr(label).into(),
            self.nav == nav,
            nav,
            cx,
        )
        .debug_selector(move || id.to_string())
        .child(if view.dated() && count > 0 {
            div()
                .px(px(6.))
                .py(px(1.))
                .rounded(px(6.))
                .bg(rgb(if view == Quick::Expired {
                    0xd33935
                } else {
                    0xbb6100
                }))
                .text_color(rgb(0xffffff))
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(count.to_string())
        } else {
            Self::nav_count(count)
        })
    }

    pub(super) fn deadlines(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                div()
                    .id("expiry-group")
                    .h(px(26.))
                    .px(px(9.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .rounded(px(7.))
                    .hover(|s| s.bg(neutral_tint(HOVER_ALPHA)))
                    .child(section_heading(tr("Expiration")))
                    .child(icon(
                        if self.dates_open {
                            paths::CHEVRON_DOWN
                        } else {
                            paths::CHEVRON_RIGHT
                        },
                        12.,
                        secondary_color(),
                    ))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.dates_open = !this.dates_open;
                        cx.notify();
                    })),
            )
            .when(self.dates_open, |section| {
                section
                    .child(self.quick_row(Quick::Expired, cx))
                    .child(self.quick_row(Quick::Upcoming, cx))
            })
    }

    pub(super) fn expiry_badge(&self, date: chrono::NaiveDate, active: bool) -> Option<Div> {
        let days = (date - self.today).num_days();
        let expired = bucket(days)? == Quick::Expired;
        let label = if expired {
            tr("Expired").to_owned()
        } else if days == 0 {
            tr("Today").to_owned()
        } else {
            tr("{days}d").replace("{days}", &days.to_string())
        };
        let color = match (expired, crate::ui::is_dark()) {
            (true, true) => 0xff9991,
            (true, false) => 0xbf3028,
            (false, true) => 0xffbd66,
            (false, false) => 0x994909,
        };
        Some(
            div()
                .rounded(px(6.))
                .px(px(5.))
                .py(px(2.))
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(if active { 0xffffff } else { color }))
                .bg(if active {
                    rgba_hex(0xffffff, 0.22)
                } else {
                    rgba_hex(color, 0.11)
                })
                .child(label),
        )
    }

    pub(super) fn recovery_row(
        &self,
        id: Uuid,
        index: usize,
        title: String,
        codes: Vec<crate::editor::RecoveryCode>,
        cx: &mut Context<Self>,
    ) -> Div {
        let key = SharedString::from(format!("recovery-{id}-{index}"));
        let shown = self.revealed.contains(&key);
        let count = codes.iter().filter(|entry| !entry.used).count();
        let head = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(icon(paths::SHIELD, 20., accent_color()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(14.))
                            .child(title),
                    )
                    .child(row_label(
                        tr(if count == 1 {
                            "1 unused"
                        } else {
                            "{count} unused"
                        })
                        .replace("{count}", &count.to_string()),
                    )),
            )
            .child(
                small_button(
                    ("recovery-toggle", index),
                    tr(if shown { "Hide" } else { "Show" }),
                    ButtonTone::Secondary,
                )
                .debug_selector(move || format!("recovery-toggle-{index}"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.selected == Some(id) {
                        this.toggle_reveal(key.clone(), cx);
                    }
                })),
            );
        let mut row = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .py(px(13.))
            .px(px(16.))
            .child(head);
        if shown {
            for (position, entry) in codes.into_iter().enumerate() {
                let code = Zeroizing::new(entry.code);
                let mut line = div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(13.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family(FONT_MONO)
                            .child(code.to_string()),
                    );
                line = if entry.used {
                    line.text_color(rgb(secondary_color()))
                        .child(row_label(tr("Used")))
                } else {
                    line.child(
                        small_button(
                            SharedString::from(format!("recovery-copy-{index}-{position}")),
                            tr("Copy"),
                            ButtonTone::Secondary,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.selected == Some(id) {
                                this.copy(tr("Recovery codes"), code.clone(), cx);
                            }
                        })),
                    )
                };
                row = row.child(line);
            }
        }
        row
    }

    pub(super) fn expiry_row(
        &self,
        index: usize,
        field: &vault_core::CustomField,
        date: chrono::NaiveDate,
        cx: &mut Context<Self>,
    ) -> Div {
        let value = field.value.clone();
        let label = if crate::language::code() == "fr" {
            format!("{} {}", crate::share_data::day_text(date), date.year())
        } else {
            date.to_string()
        };
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .py(px(13.))
            .px(px(16.))
            .child(icon(CALENDAR, 20., accent_color()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(row_label(field.name.clone()))
                    .child(div().text_size(px(14.)).child(label)),
            )
            .children(self.expiry_badge(date, false))
            .child(
                small_button(("expiry-copy", index), tr("Copy"), ButtonTone::Secondary).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.copy(tr("Expiration date"), value.clone(), cx)
                    }),
                ),
            )
    }

    pub(super) fn agent_rule(&self, vault: &VaultRow, cx: &mut Context<Self>) -> Div {
        let id = vault.id;
        let label = crate::editor::agent_permission(vault.agents);
        // The sharing center belongs to the active account only.
        let local = self.engine.is_some() && !self.origins.vaults.contains_key(&id);
        div()
            .flex()
            .items_center()
            .px(px(16.))
            .py(px(13.))
            .gap(px(12.))
            .child(icon(BOT, 20., 0x965cda))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(row_label(tr("Vault agent rule")))
                    .child(div().text_size(px(14.)).child(label))
                    .when(!self.mcp_enabled, |column| {
                        column.child(row_label(tr("MCP is off on this device.")))
                    }),
            )
            .when(local, |row| {
                row.child(
                    small_button(
                        "agent-settings",
                        tr("Vault settings"),
                        ButtonTone::Secondary,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if !this.origins.vaults.contains_key(&id)
                            && this.detail.as_ref().is_some_and(|i| i.vault_id == id)
                        {
                            this.center.update(cx, |center, cx| {
                                center.open_vault_page(id, Tab::Integrations, window, cx)
                            });
                        }
                    })),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{Quick, bucket};
    #[test]
    fn today_is_included_and_expiry_filters_do_not_overlap() {
        assert_eq!(bucket(-1), Some(Quick::Expired));
        assert_eq!(bucket(0), Some(Quick::Upcoming));
        assert_eq!(bucket(30), Some(Quick::Upcoming));
        assert_eq!(bucket(31), None);
    }
}
