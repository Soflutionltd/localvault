//! A staged, device-wide policy with sparse overrides for individual vaults.
use super::{SettingsPage, card, divider, note};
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
            Err(error) => return card().child(note(error.clone()).p(px(16.))),
        };
        let scope = editor.vault.as_deref();
        let dirty = editor.saved != editor.draft;
        let mut vaults = segmented().flex_wrap();
        for (index, (id, name)) in std::iter::once((None, SharedString::from("Par défaut")))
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
                "Les actions non personnalisées suivent les réglages par défaut. Le point indique un coffre personnalisé."
            } else {
                "Ces règles s’appliquent à tous les coffres de cet appareil, sauf exception. Les droits du coffre restent prioritaires."
            })));
        for (index, permission) in Permission::ALL.into_iter().enumerate() {
            let current = editor.draft.decision(scope, permission);
            let mut options = segmented();
            for (choice, (decision, label)) in [
                (Decision::Allow, "Toujours autoriser"),
                (Decision::Ask, "Me demander"),
                (Decision::Deny, "Interdire"),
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
                    .child(div().text_size(px(13.)).child(permission.label()))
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
                    "Rétablir les règles par défaut",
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
                small_button("mcp-cancel", "Annuler", ButtonTone::Secondary),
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
                small_button("mcp-save", "Enregistrer", ButtonTone::Primary),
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
                                this.say("Autorisations MCP enregistrées.", cx);
                            }
                            Err(error) => {
                                this.problem = Some(error.into());
                                cx.notify();
                            }
                        },
                        window,
                        cx,
                    );
                },
            ));
        body.child(divider()).child(div().p(px(16.)).flex().flex_col().gap(px(10.))
            .child(note("La lecture des mots de passe inclut les notes et les champs personnalisés. L’enregistrement des règles nécessite une confirmation système."))
            .child(footer))
    }
}
