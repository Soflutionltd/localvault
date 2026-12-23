//! A staged, device-wide policy with sparse overrides for individual vaults.
use super::{SettingsPage, card, divider, note};
use crate::language::tr;
use crate::share_ui::{segment, segmented};
use crate::ui::{ButtonTone, small_button};
use gpui_kit::*;
use vault_desktop_engine::{
    Command,
    mcp_policy::{Decision, Permission, Policy},
};

pub(super) struct Editor {
    saved: Policy,
    draft: Policy,
    vault: Option<String>,
}

impl Editor {
    pub(super) fn load() -> Result<Self, String> {
        let saved = Policy::load()?;
        Ok(Self {
            draft: saved.clone(),
            saved,
            vault: None,
        })
    }
}

impl SettingsPage {
    pub(super) fn permission_card(&self, cx: &mut Context<Self>) -> Div {
        let editor = match &self.mcp_editor {
            Ok(editor) => editor,
            Err(_) => return card().child(note(tr("Cannot read MCP permissions. Reopen settings.")).p(px(16.))),
        };
        let scope = editor.vault.as_deref();
        let dirty = editor.saved != editor.draft;
        let mut vaults = segmented().flex_wrap();
        for (index, (id, name)) in std::iter::once((None, SharedString::from(tr("Defaults"))))
            .chain(
                self.vaults
                    .iter()
                    .map(|(id, name)| (Some(id.clone()), name.clone())),
            )
            .enumerate()
        {
            let selected = id == editor.vault;
            let name = if id.as_deref().is_some_and(|id| editor.draft.customized(id)) {
                SharedString::from(format!("{name} •"))
            } else {
                name
            };
            vaults = vaults.child(self.armed(
                segment(("mcp-scope", index), name, selected).cursor_pointer(),
                true,
                cx,
                move |this, _, cx| {
                    if let Ok(editor) = &mut this.mcp_editor {
                        editor.vault = id.clone();
                    }
                    cx.notify();
                },
            ));
        }
        let mut body = card().child(div().p(px(16.)).flex().flex_col().gap(px(8.))
            .child(vaults)
            .child(note(if scope.is_some() {
                tr("Actions without an override use the defaults. A dot marks vaults with custom rules.")
            } else {
                tr("These defaults apply on this device unless a vault has custom rules. Vault access limits still apply.")
            })));
        for (index, permission) in Permission::ALL.into_iter().enumerate() {
            let current = editor.draft.decision(scope, permission);
            let mut options = segmented().flex_wrap().max_w_full();
            for (choice, (decision, label)) in [
                (Decision::Allow, tr("Always allow")),
                (Decision::Ask, tr("Ask")),
                (Decision::Deny, tr("Deny")),
            ]
            .into_iter()
            .enumerate()
            {
                options = options.child(
                    self.armed(
                        segment(
                            ("mcp-action", index * 3 + choice),
                            label,
                            current == decision,
                        )
                        .cursor_pointer(),
                        true,
                        cx,
                        move |this, _, cx| {
                            if let Ok(editor) = &mut this.mcp_editor {
                                editor
                                    .draft
                                    .set(editor.vault.as_deref(), permission, decision);
                            }
                            cx.notify();
                        },
                    ),
                );
            }
            body = body.child(divider()).child(
                div()
                    .px(px(16.))
                    .py(px(9.))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .child(div().text_size(px(13.)).child(tr(permission.label())))
                    .child(options),
            );
        }
        let mut footer = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(8.));
        if scope.is_some_and(|id| editor.draft.customized(id)) {
            footer = footer.child(self.armed(
                small_button(
                    "mcp-inherit",
                    tr("Restore default rules"),
                    ButtonTone::Ghost,
                ),
                true,
                cx,
                |this, _, cx| {
                    if let Ok(editor) = &mut this.mcp_editor
                        && let Some(id) = &editor.vault
                    {
                        editor.draft.reset(id);
                    }
                    cx.notify();
                },
            ));
        }
        footer = footer
            .child(self.armed(
                small_button("mcp-cancel", tr("Cancel"), ButtonTone::Secondary),
                dirty,
                cx,
                |this, _, cx| {
                    if let Ok(editor) = &mut this.mcp_editor {
                        editor.draft = editor.saved.clone();
                    }
                    cx.notify();
                },
            ))
            .child(self.armed(
                small_button("mcp-save", tr("Save"), ButtonTone::Primary),
                dirty,
                cx,
                |this, window, cx| {
                    let Ok(editor) = &this.mcp_editor else { return };
                    let previous = editor.saved.clone();
                    let policy = editor.draft.clone();
                    this.run(
                        "mcp-policy",
                        move |engine| engine.run(Command::SetMcpPermissions { previous, policy }),
                        |this, result, _, cx| match result {
                            Ok(_) => {
                                if let Ok(editor) = &mut this.mcp_editor {
                                    editor.saved = editor.draft.clone();
                                }
                                this.say(tr("Saved"), cx);
                            }
                            Err(_) => {
                                this.problem = Some(tr("MCP permissions were not saved. Reopen settings and confirm the changes.").into());
                                cx.notify();
                            }
                        },
                        window,
                        cx,
                    );
                },
            ));
        body.child(divider()).child(div().p(px(16.)).flex().flex_col().gap(px(10.))
            .child(note(tr("Reading passwords includes notes and custom fields. Saving rules requires system confirmation.")))
            .child(footer))
    }
}
