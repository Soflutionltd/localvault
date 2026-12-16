//! "Navigateur" and "Développeur": the browser extension, what it may see on a shared computer,
//! the programs waiting to be allowed, and the MCP server of the agents.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::json;
use vault_desktop_engine::Command;
use zeroize::Zeroizing;

use super::{Restriction, SettingsEvent, SettingsPage, card, checkbox, code_block, divider, heading, labels, logic, note, switch};
use crate::ui::{subtle_color, ButtonTone, FONT_MONO, secondary_color, tertiary_color, icon, paths, rgba_hex, small_button};

const CHROME_WEB_STORE_URL: &str = "https://chromewebstore.google.com/detail/localvault/dklehdpjfphipppijcanlfhklnammneb";

/// `MCP_TOOLS`: what an allowed client may ask.
const MCP_TOOLS: [(&str, &str); 5] = [
    ("list_vaults", "Lister les coffres : nom, type et rôle."),
    ("list_items", "Lister les éléments, sans montrer les mots de passe."),
    ("search_items", "Rechercher par titre, identifiant ou domaine."),
    ("get_item", "Lire les champs autorisés d’une fiche."),
    ("get_totp", "Obtenir le code de double authentification en cours."),
];

impl Restriction {
    /// The restriction as the settings hold it.
    fn saved(values: &serde_json::Value) -> Self {
        Self {
            restricted: values["browser_restricted_mode"].as_bool().unwrap_or(false),
            autofill_only: values["browser_autofill_only"].as_bool().unwrap_or(false),
            hide_eye: values["browser_hide_page_eye"].as_bool().unwrap_or(true),
            allowed: values["browser_allowed_vault_ids"]
                .as_array()
                .map(|ids| ids.iter().filter_map(|id| id.as_str().map(str::to_string)).collect())
                .unwrap_or_default(),
        }
    }
}

impl SettingsPage {
    /// Runs a command whose answer only matters when it fails.
    fn act(&mut self, name: &'static str, command: Command, said: Option<&'static str>, window: &mut Window, cx: &mut Context<Self>) {
        self.run(
            name,
            move |engine| engine.run(command),
            move |this, answer, window, cx| match answer {
                Ok(_) => {
                    if let Some(said) = said {
                        this.say(said, cx);
                    }
                    this.load(window, cx);
                }
                Err(message) => this.problem = Some(message.into()),
            },
            window,
            cx,
        );
    }

    /// The program that asks to talk to LocalVault, with the two answers. `None`: nobody waits.
    fn pending_host(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let key = self.status["pending_host"].as_str().filter(|key| !key.is_empty())?;
        let (allow, deny) = (key.to_string(), key.to_string());
        Some(
            div()
                .flex_none()
                .px(px(14.))
                .py(px(11.))
                .gap(px(12.))
                .rounded(px(10.))
                .bg(rgba_hex(0xff9500, 0.12))
                .border_1()
                .border_color(rgba_hex(0xff9500, 0.35))
                .flex()
                .items_center()
                .child(div().flex_1().min_w_0().text_size(px(13.)).child(logic::pending_host_label(key)))
                .child(self.armed(small_button("host-allow", "Autoriser", ButtonTone::Primary), true, cx, move |this, window, cx| {
                    this.act("host", Command::ApproveHost { accept: true, expected_key: Some(allow.clone()) }, Some("Client autorisé."), window, cx);
                }))
                .child(self.armed(small_button("host-refuse", "Refuser", ButtonTone::Danger), true, cx, move |this, window, cx| {
                    this.act("host", Command::ApproveHost { accept: false, expected_key: Some(deny.clone()) }, None, window, cx);
                }))
                .into_any_element(),
        )
    }

    /// A switch of a form that is only saved with the rest of it.
    fn draft_row(
        &self,
        id: &'static str,
        on: bool,
        title: &'static str,
        detail: &'static str,
        cx: &mut Context<Self>,
        flip: impl Fn(&mut Restriction) + 'static,
    ) -> Stateful<Div> {
        div().id(id).px(px(16.)).py(px(11.)).gap(px(14.)).flex().items_center().child(labels(title, detail)).child(switch(on)).on_click(
            cx.listener(move |this, _, _, cx| {
                let mut draft = this.restriction.clone().unwrap_or_else(|| Restriction::saved(&this.values));
                flip(&mut draft);
                this.restriction = Some(draft);
                cx.notify();
            }),
        )
    }

    pub(super) fn browser_blocks(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut blocks = Vec::new();

        blocks.push(heading("Extension Chrome").into_any_element());
        blocks.push(
            note("Installez l'extension depuis le Chrome Web Store (Chrome, Brave, Edge) : elle se connecte toute seule à cette application, par la messagerie native chiffrée, sans aucun serveur.")
                .into_any_element(),
        );
        let mut extension = card().child(div().p(px(16.)).flex().child(self.armed(
            small_button("store", "Installer depuis le Chrome Web Store", ButtonTone::Primary),
            true,
            cx,
            |this, window, cx| {
                this.act("store", Command::OpenExternalUrl { url: CHROME_WEB_STORE_URL.into() }, None, window, cx);
            },
        )))
        .child(divider())
        .child(
            div()
                .id("manual-extension")
                .px(px(16.))
                .py(px(11.))
                .gap(px(8.))
                .flex()
                .items_center()
                .child(icon(if self.manual_extension { paths::CHEVRON_DOWN } else { paths::CHEVRON_RIGHT }, 13., tertiary_color()))
                .child(div().flex_1().min_w_0().font_weight(FontWeight::MEDIUM).child("Extension chargée à la main (développement)"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.manual_extension = !this.manual_extension;
                    cx.notify();
                })),
        );
        if self.manual_extension {
            extension = extension.child(
                div()
                    .px(px(16.))
                    .pb(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(note("Seulement pour une copie de l'extension que vous avez construite vous-même : collez son identifiant pour l'autoriser."))
                    .child(self.field("host-path", None, &self.fields.host_path, false, true, cx))
                    .child(self.field("extension-id", None, &self.fields.extension_id, false, true, cx))
                    .children(self.error_line("install"))
                    .child(div().flex().child(self.armed(
                        small_button("install-host", "Autoriser cette extension", ButtonTone::Secondary),
                        true,
                        cx,
                        |this, window, cx| {
                            this.errors.remove("install");
                            let host_path = this.text(&this.fields.host_path, cx);
                            let extension_id = this.text(&this.fields.extension_id, cx).trim().to_string();
                            this.run(
                                "install",
                                move |engine| engine.run(Command::InstallHost {
                                    host_path: crate::login::manual_host_path(host_path)?, extension_id,
                                }),
                                |this, answer, _, cx| match answer {
                                    Ok(_) => this.say("Manifeste installé.", cx),
                                    Err(message) => {
                                        this.errors.insert("install", message.into());
                                    }
                                },
                                window,
                                cx,
                            );
                        },
                    ))),
            );
        }
        blocks.push(extension.into_any_element());

        if self.account.is_some() {
            blocks.push(heading("Restriction navigateur (poste partagé)").into_any_element());
            blocks.push(
                note("Limite strictement ce que l'extension Chrome peut voir et remplir sur ce Mac. Imposé côté application et protégé par votre mot de passe.")
                    .into_any_element(),
            );
            blocks.push(self.restriction_card(cx));
        }

        blocks.push(heading("Clients autorisés").into_any_element());
        blocks.push(
            note(format!(
                "{} client(s) local(aux) autorisé(s) sur le socket IPC.",
                self.status["trusted_hosts_count"].as_u64().unwrap_or(0)
            ))
            .into_any_element(),
        );
        blocks.extend(self.pending_host(cx));
        blocks
    }

    fn restriction_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let draft = self.restriction.clone().unwrap_or_else(|| Restriction::saved(&self.values));
        let mut vaults = div().flex().flex_col();
        for (index, (id, name)) in self.vaults.iter().enumerate() {
            let (id, allowed) = (id.clone(), draft.allowed.contains(id));
            vaults = vaults.child(
                div()
                    .id(("allowed-vault", index))
                    .px(px(16.))
                    .py(px(8.))
                    .gap(px(10.))
                    .flex()
                    .items_center()
                    .child(checkbox(allowed))
                    .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let mut draft = this.restriction.clone().unwrap_or_else(|| Restriction::saved(&this.values));
                        if !draft.allowed.remove(&id) {
                            draft.allowed.insert(id.clone());
                        }
                        this.restriction = Some(draft);
                        cx.notify();
                    })),
            );
        }
        card()
            .child(self.draft_row(
                "restrict-on",
                draft.restricted,
                "Activer la restriction navigateur",
                "L'extension Chrome n'accédera qu'aux coffres cochés ci-dessous, même si quelqu'un ouvre les options de Chrome.",
                cx,
                |draft| draft.restricted = !draft.restricted,
            ))
            .child(divider())
            .child(self.draft_row(
                "restrict-autofill",
                draft.autofill_only,
                "Mode Remplissage seul (masquer les mots de passe dans Chrome)",
                "Désactive l'affichage et la copie des mots de passe, la liste globale et la modification dans l'extension. Seules les suggestions et le remplissage du site ouvert restent actifs.",
                cx,
                |draft| draft.autofill_only = !draft.autofill_only,
            ))
            .child(divider())
            .child(self.draft_row(
                "restrict-eye",
                draft.hide_eye,
                "Masquer le bouton « œil » sur les pages web après remplissage",
                "Masque les boutons standards « afficher le mot de passe » à côté du champ rempli et bloque la copie du champ (atténuation anti-curiosité).",
                cx,
                |draft| draft.hide_eye = !draft.hide_eye,
            ))
            .child(divider())
            .child(
                div()
                    .px(px(16.))
                    .pt(px(11.))
                    .pb(px(3.))
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(secondary_color()))
                    .child("Coffres autorisés dans Chrome"),
            )
            .child(vaults)
            .child(
                div()
                    .p(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(self.field("restriction-password", None, &self.fields.restriction_password, true, false, cx))
                    .children(self.error_line("restriction"))
                    .child(div().flex().child(self.armed(
                        small_button("restriction-save", "Enregistrer la restriction navigateur", ButtonTone::Primary),
                        true,
                        cx,
                        move |this, window, cx| this.save_restriction(draft.clone(), window, cx),
                    ))),
            )
            .into_any_element()
    }

    /// Saves the browser restriction: the backend checks the password before it writes anything.
    fn save_restriction(&mut self, draft: Restriction, window: &mut Window, cx: &mut Context<Self>) {
        let password = Zeroizing::new(self.text(&self.fields.restriction_password, cx));
        if password.is_empty() {
            self.errors.insert("restriction", "Saisissez votre mot de passe pour valider.".into());
            cx.notify();
            return;
        }
        self.errors.remove("restriction");
        let restricted = draft.restricted;
        self.run(
            "restriction",
            move |engine| {
                engine.run(Command::SetBrowserRestriction {
                    password: password.to_string(),
                    restricted_mode: draft.restricted,
                    allowed_vault_ids: draft.allowed.into_iter().collect(),
                    autofill_only: draft.autofill_only,
                    hide_page_eye: draft.hide_eye,
                })
            },
            move |this, answer, window, cx| match answer {
                Ok(values) => {
                    this.values = values;
                    this.restriction = None;
                    this.clear(&[&this.fields.restriction_password.clone()], window, cx);
                    this.say(
                        if restricted { "Restriction navigateur activée et verrouillée." } else { "Restriction navigateur désactivée." },
                        cx,
                    );
                    cx.emit(SettingsEvent::Saved);
                }
                Err(message) => {
                    this.errors.insert("restriction", message.into());
                }
            },
            window,
            cx,
        );
    }

    /// `appendMcpSetup()`, the terminal page and the vaults agents may read while locked.
    pub(super) fn developer_blocks(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut blocks: Vec<AnyElement> = self.pending_host(cx).into_iter().collect();
        let snippet = logic::mcp_config_snippet(&self.status);
        let step = |number: &'static str, body: Div| {
            div()
                .p(px(16.))
                .gap(px(12.))
                .flex()
                .items_start()
                .child(
                    div()
                        .size(px(22.))
                        .flex_none()
                        .rounded_full()
                        .bg(rgba_hex(0x10b981, 0.16))
                        .text_color(rgb(0x0f8a63))
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(number),
                )
                .child(body.flex_1().min_w_0().flex().flex_col().gap(px(8.)))
        };
        let strong = |text: &'static str| div().font_weight(FontWeight::SEMIBOLD).child(text);
        let mcp_on = self.values["mcp_enabled"].as_bool().unwrap_or(false);
        let to_copy = snippet.clone();
        blocks.push(heading("Serveur MCP").into_any_element());
        blocks.push(
            card()
                .child(step(
                    "1",
                    div().child(strong("Intégrer le serveur MCP aux outils de développement")).child(
                        div()
                            .id("mcp_enabled")
                            .gap(px(14.))
                            .flex()
                            .items_center()
                            .child(labels(
                                "Autoriser les clients MCP",
                                "Cursor, Claude Code ou McpHub peuvent lire et modifier vos coffres tant que LocalVault est déverrouillé. Chaque modification montre d'abord un plan, appliqué seulement après accord.",
                            ))
                            .child(switch(mcp_on))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let said = if mcp_on { "Serveur MCP désactivé." } else { "Serveur MCP activé." };
                                this.save(json!({ "mcp_enabled": !mcp_on }), Some(said.into()), window, cx);
                            })),
                    ),
                ))
                .child(divider())
                .child(step(
                    "2",
                    div()
                        .child(strong("Collez cette configuration dans le client"))
                        .child(note("Par exemple dans ~/.cursor/mcp.json pour Cursor, ou dans le fichier mcp.json du projet."))
                        .child(code_block(snippet))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(8.))
                                .child(self.armed(
                                    small_button("mcp-copy", "Copier la configuration", ButtonTone::Secondary),
                                    true,
                                    cx,
                                    move |this, window, cx| this.copy(to_copy.clone(), "Configuration MCP copiée.".into(), window, cx),
                                ))
                                .child(self.armed(
                                    small_button("mcp-clear", "Révoquer les clients", ButtonTone::Secondary),
                                    true,
                                    cx,
                                    |this, window, cx| this.act("mcp-clear", Command::ClearMcpAuth, Some("Clients MCP révoqués."), window, cx),
                                )),
                        ),
                ))
                .child(divider())
                .child(step(
                    "3",
                    div().child(strong("Redémarrez le client et approuvez la première connexion")).child(note(
                        "LocalVault demande une confirmation la première fois qu'un client se connecte. Quand l’application est verrouillée, seuls les coffres explicitement ouverts aux agents restent accessibles en lecture.",
                    )),
                ))
                .into_any_element(),
        );

        blocks.push(heading("Autorisations MCP").into_any_element());
        blocks.push(self.permission_card(cx).into_any_element());
        blocks.push(heading("Exemples d’outils").into_any_element());
        blocks.push(
            note("Ces outils sont proposés aux clients autorisés. Les autorisations ci-dessus s’appliquent à chaque demande.")
                .into_any_element(),
        );
        let mut tools = card();
        for (index, (name, description)) in MCP_TOOLS.into_iter().enumerate() {
            tools = tools.when(index > 0, |tools| tools.child(divider())).child(
                div()
                    .px(px(16.))
                    .py(px(9.))
                    .gap(px(12.))
                    .flex()
                    .items_center()
                    .child(div().flex_1().min_w_0().text_size(px(13.)).child(description))
                    .child(
                        div()
                            .flex_none()
                            .px(px(7.))
                            .py(px(2.))
                            .rounded(px(6.))
                            .bg(rgb(subtle_color()))
                            .font_family(FONT_MONO)
                            .text_size(px(11.5))
                            .child(name),
                    ),
            );
        }
        blocks.push(tools.into_any_element());

        let (list_command, generate_command) = logic::cli_commands(&self.status);
        let to_copy = list_command.clone();
        blocks.push(heading("CLI").into_any_element());
        blocks.push(note("Le terminal lit un fichier de coffre sur cet ordinateur. Il ne passe pas par un serveur.").into_any_element());
        blocks.push(
            card()
                .p(px(16.))
                .gap(px(10.))
                .child(div().text_size(px(13.)).child(
                    "Deux commandes utiles. Le mot de passe du coffre se demande dans le terminal, il n'est pas écrit dans la commande.",
                ))
                .child(code_block(list_command))
                .child(code_block(generate_command))
                .child(div().flex().child(self.armed(
                    small_button("cli-copy", "Copier la commande de liste", ButtonTone::Secondary),
                    true,
                    cx,
                    move |this, window, cx| this.copy(to_copy.clone(), "Commande copiée.".into(), window, cx),
                )))
                .into_any_element(),
        );

        let open_vaults = self.account.as_ref().map(|account| logic::agent_vaults(&self.engine_vaults, &account.id, &self.values)).unwrap_or_default();
        if !open_vaults.is_empty() {
            blocks.push(heading("Lisible par les agents même quand LocalVault est verrouillé").into_any_element());
            blocks.push(
                note("Sur cet ordinateur, les agents peuvent lire les coffres sélectionnés après verrouillage. Les autorisations MCP continuent de s’appliquer. Chaque lecture est consignée. Pour modifier une fiche, déverrouillez LocalVault.")
                    .into_any_element(),
            );
            if !mcp_on {
                blocks.push(
                    note("Les agents IA sont désactivés sur cet ordinateur : aucun agent ne voit ce coffre pour l'instant. Activez-les dans la section Développeur de la barre latérale.")
                        .into_any_element(),
                );
            }
            let mut list = card();
            for (index, vault) in open_vaults.into_iter().enumerate() {
                let (vault_id, name, open) = (vault.id.clone(), vault.name.clone(), vault.open);
                list = list.when(index > 0, |list| list.child(divider())).child(self.armed(
                    div()
                        .id(("agent-vault", index))
                        .px(px(16.))
                        .py(px(11.))
                        .gap(px(14.))
                        .flex()
                        .items_center()
                        .child(labels(vault.name, ""))
                        .child(switch(open)),
                    true,
                    cx,
                    move |this, window, cx| {
                        let (vault_id, name) = (vault_id.clone(), name.clone());
                        this.run(
                            "agent-vault",
                            move |engine| engine.run(Command::SetAgentOpenVault { vault_id, open: !open }),
                            move |this, answer, window, cx| match answer {
                                Ok(_) => {
                                    this.say(
                                        if open {
                                            format!("« {name} » se ferme aux agents avec le reste de LocalVault.")
                                        } else {
                                            format!("« {name} » reste lisible par les agents quand LocalVault est verrouillé.")
                                        },
                                        cx,
                                    );
                                    this.load(window, cx);
                                }
                                Err(message) => this.problem = Some(message.into()),
                            },
                            window,
                            cx,
                        );
                    },
                ));
            }
            blocks.push(list.into_any_element());
        }
        blocks
    }
}
