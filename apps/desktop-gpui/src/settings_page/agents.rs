//! Vault-wide rights are synchronized. Locked reads and MCP overrides belong to this device.
use super::*;
use crate::{
    editor::agent_permission,
    language::tr,
    share_ui::{segment, segmented},
};
use vault_core::AgentAccess;

fn row() -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(15.))
        .py(px(9.))
}

fn rule(vault: &Value) -> Option<AgentAccess> {
    AgentAccess::parse(vault["access"]["agents"].as_str()?)
}

fn can_read(vault: &Value) -> bool {
    vault["role"]
        .as_str()
        .and_then(vault_core::Role::parse)
        .is_some_and(|role| role.can_reveal_secret())
}

impl SettingsPage {
    fn agent_toggle(
        &self,
        key: &'static str,
        title: &'static str,
        detail: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let on = self.values[key].as_bool().unwrap_or(false);
        let control = Self::toggle_control(key, title, detail, on)
            .debug_selector(move || format!("agent-toggle-{key}"));
        self.armed(control, !self.loading, cx, move |this, window, cx| {
            this.problem = None;
            this.run(
                key,
                move |engine| save_patch(engine, &json!({key: !on})),
                |this, answer, _, cx| match answer {
                    Ok(values) => {
                        this.values = values;
                        cx.emit(SettingsEvent::Saved);
                    }
                    Err(_) => {
                        this.problem =
                            Some(tr("Could not save this setting. Refresh and try again.").into())
                    }
                },
                window,
                cx,
            );
        })
        .into_any_element()
    }

    pub(super) fn allows_projects(&self, id: &str) -> bool {
        self.engine_vaults.as_array().is_some_and(|vaults| {
            vaults.iter().any(|v| {
                v["id"] == id
                    && v["account_id"].as_str() == self.account.as_ref().map(|a| a.id.as_str())
                    && can_read(v)
                    && matches!(rule(v), Some(AgentAccess::Read | AgentAccess::Write))
            })
        })
    }

    fn change_agent_access(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(account) = self.account_id() else {
            return;
        };
        let shared_rule = matches!(command, Command::SetVaultAgentAccess { .. });
        self.agent_menu = None;
        self.problem = None;
        self.run(
            "agent-vault",
            move |engine| {
                // Serialize device enrollment with the read-modify-write of the master switches.
                let _turn = SAVING.lock().unwrap_or_else(|err| err.into_inner());
                engine.for_account(&account).run(command)
            },
            move |this, answer, window, cx| {
                match answer {
                    Ok(_) => {
                        if shared_rule {
                            cx.emit(SettingsEvent::VaultsChanged);
                        }
                        this.say(tr("Saved"), cx);
                    }
                    Err(message) => {
                        this.problem = Some(
                            if message == "Agent permissions changed. Review before saving again." {
                                tr("Agent permissions changed. Review before saving again.").into()
                            } else {
                                tr("Unable to open or update this vault. Check access and authentication.").into()
                            },
                        );
                    }
                }
                // Refetch even on conflict. Never reuse the previous rule for a second edit.
                this.engine_vaults = Value::Null;
                this.load(window, cx);
            },
            window,
            cx,
        );
    }

    pub(super) fn agent_blocks(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut blocks = vec![
            card().child(self.agent_toggle("mcp_enabled", "Allow MCP clients",
                "This device only. Vault permissions still apply.", cx))
                .child(divider())
                .child(self.agent_toggle("mcp_block_when_locked", "Block MCP reads when locked",
                    "When off, authorized agents can read only the vaults you select below while LocalVault is locked. Changes still require unlocking.", cx))
                .into_any_element()
        ];
        let Some(account) = self.account_id() else {
            return blocks;
        };
        let locked = logic::agent_vaults(&self.engine_vaults, &account, &self.values);
        let blocked =
            self.values["mcp_block_when_locked"] != false || self.values["mcp_enabled"] != true;
        blocks.push(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(heading(tr("Agent permissions")))
                .child(self.armed(
                    small_button("reload-access", tr("Refresh"), ButtonTone::Ghost),
                    !self.loading,
                    cx,
                    |this, window, cx| {
                        this.agent_menu = None;
                        this.load(window, cx);
                    },
                ))
                .into_any_element(),
        );
        let Some(vaults) = self.engine_vaults.as_array() else {
            blocks.push(
                note(if self.loading {
                    tr("Loading vault permissions…")
                } else {
                    tr("Vault permissions unavailable. Refresh to try again.")
                })
                .into_any_element(),
            );
            return blocks;
        };
        let mut table = card().debug_selector(|| "agent-table".into()).child(
            row()
                .bg(rgb(subtle_color()))
                .font_weight(FontWeight::SEMIBOLD)
                .child(note(tr("Vault")).flex_1().min_w_0())
                .child(note(tr("Agent access")).w(px(173.)).flex_none())
                .child(note(tr("Read while locked")).w(px(132.)).flex_none()),
        );
        for (index, vault) in vaults
            .iter()
            .enumerate()
            .filter(|(_, v)| v["account_id"] == account)
        {
            let Some(id) = vault["id"].as_str() else {
                continue;
            };
            let name = vault["name"].as_str().unwrap_or_default().to_owned();
            let current = rule(vault);
            let manage = vault["can_manage"] == true && current.is_some();
            let expanded = manage && self.agent_menu.as_deref() == Some(id);
            let label = current
                .map(agent_permission)
                .unwrap_or_else(|| tr("Unavailable vault"));
            let access = div().w(px(173.)).flex_none().flex().items_center();
            let access = if manage {
                let key = id.to_owned();
                access.child(
                    self.armed(
                        button(("rule", index), label, ButtonTone::Secondary)
                            .debug_selector(move || format!("agent-rule-{index}"))
                            .child(if expanded { "▴" } else { "▾" }),
                        !self.loading,
                        cx,
                        move |this, _, cx| {
                            this.agent_menu = (!expanded).then(|| key.clone());
                            cx.notify();
                        },
                    ),
                )
            } else {
                access.child(note(label))
            };
            let toggle = div()
                .w(px(132.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center();
            let toggle = if let Some(entry) = locked
                .iter()
                .find(|entry| entry.id == id && (entry.open || can_read(vault)))
            {
                let (vault_id, open) = (entry.id.clone(), entry.open);
                toggle.child(
                    self.armed(
                        div()
                            .id(("agent-vault", index))
                            .debug_selector(move || format!("agent-locked-{index}"))
                            .px(px(10.))
                            .py(px(4.))
                            .child(switch(open)),
                        !self.loading && (!blocked || (open && !can_read(vault))),
                        cx,
                        move |this, window, cx| {
                            this.change_agent_access(
                                Command::SetAgentOpenVault {
                                    vault_id: vault_id.clone(),
                                    open: !open,
                                },
                                window,
                                cx,
                            );
                        },
                    ),
                )
            } else {
                toggle.child(note(tr("Not available")))
            };
            table = table.child(divider()).child(
                row()
                    .child(div().flex_1().min_w_0().text_size(px(13.)).child(name))
                    .child(access)
                    .child(toggle),
            );
            if let Some(expected) = current.filter(|_| expanded) {
                let mut options = segmented().flex_wrap().max_w_full();
                for (idx, choice) in [AgentAccess::None, AgentAccess::Read, AgentAccess::Write]
                    .into_iter()
                    .enumerate()
                {
                    let vault_id = id.to_owned();
                    let control = segment(
                        ("agent-choice", idx),
                        agent_permission(choice),
                        expected == choice,
                    )
                    .debug_selector(move || format!("agent-choice-{idx}"));
                    options =
                        options.child(self.armed(control, true, cx, move |this, window, cx| {
                            if choice == expected {
                                this.agent_menu = None;
                                cx.notify();
                                return;
                            }
                            this.change_agent_access(
                                Command::SetVaultAgentAccess {
                                    vault_id: vault_id.clone(),
                                    expected: expected.as_str().into(),
                                    agents: choice.as_str().into(),
                                },
                                window,
                                cx,
                            );
                        }));
                }
                table = table.child(
                    div()
                        .px(px(15.))
                        .pb(px(10.))
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(note(tr(
                            "Changes apply to all vault members when their devices sync.",
                        )))
                        .child(options),
                );
            }
        }
        blocks.push(table.into_any_element());
        blocks.push(note(tr("Locked reads apply only to this device. Disabled switches keep their saved setting.")).into_any_element());
        blocks
    }
}
