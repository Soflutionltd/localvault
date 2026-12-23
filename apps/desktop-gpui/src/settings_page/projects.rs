use super::*;
use crate::{
    language::tr,
    share_ui::{segment, segmented},
};
use vault_desktop_engine::{
    mcp_policy::Decision,
    projects::{Binding, Edit, Scope, Stage, View},
};
use zeroize::Zeroizing;

const TABS: [&str; 4] = ["General", "Agents", "Projects", "Activity"];

pub(super) struct Page {
    tab: usize,
    vault: String,
    view: Option<View>,
    scope: Scope,
    manage: bool,
    adding: bool,
    exceptions: bool,
    form: bool,
    compare: bool,
    stage: Stage,
    action: String,
    inputs: [Entity<InputState>; 6],
}
impl Page {
    pub(super) fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            tab: 0,
            vault: String::new(),
            view: None,
            scope: Scope::default(),
            manage: false,
            adding: false,
            exceptions: false,
            form: false,
            compare: false,
            stage: Stage::Development,
            action: "test".into(),
            inputs: std::array::from_fn(|i| {
                cx.new(|cx| InputState::new(window, cx).masked(i == 5))
            }),
        }
    }
}
fn stage_name(stage: Stage) -> &'static str {
    tr(match stage {
        Stage::Development => "Development",
        Stage::Preview => "Preproduction",
        Stage::Production => "Production",
    })
}
fn action_name(name: &str) -> SharedString {
    match name {
        "test" => tr("Run tests").into(),
        "preview" => tr("Deploy preview").into(),
        "publish" => tr("Publish to production").into(),
        _ => name.to_owned().into(),
    }
}
fn stack() -> Div {
    div().flex().flex_col().gap(px(10.)).p(px(16.))
}
fn line() -> Div {
    div().flex().items_center().gap(px(8.)).flex_wrap()
}
fn short_id(id: &str) -> String {
    let (kind, hash) = id.split_once('-').unwrap_or(("", id));
    format!(
        "{} · {}",
        if kind == "bridge" {
            tr("Shared bridge")
        } else {
            tr("Agent profile")
        },
        hash.chars().take(16).collect::<String>()
    )
}

impl SettingsPage {
    fn project_edit(&mut self, edit: Edit, window: &mut Window, cx: &mut Context<Self>) {
        let Some(account) = self.account.as_ref().map(|a| a.id.clone()) else {
            return;
        };
        let revision = self.projects.view.as_ref().map_or(0, |v| v.config.revision);
        let vault = self.projects.vault.clone();
        let write = !matches!(edit, Edit::Refresh);
        self.problem = None;
        self.run("developer-projects",move|engine|engine.project_settings(account,vault,revision,edit),
            move|this,answer,window,cx|match answer{
                Ok(view)=>{
                    let page=&mut this.projects;
                    if page.scope.agent.as_ref().is_some_and(|id|!view.config.agents.contains_key(id)){page.scope.agent=None;}
                    if page.scope.project.as_ref().is_some_and(|p|!view.config.projects().contains(p)){page.scope.project=None;}
                    if !view.config.actions.iter().any(|a|a.name==page.action && a.stage==page.stage) {
                        page.action=match page.stage {Stage::Development=>"test",Stage::Preview=>"preview",Stage::Production=>"publish"}.into();
                    }
                    page.view=Some(view);
                    if write{
                        page.form=false;page.adding=false;
                        let fields=page.inputs.clone();
                        this.clear(&fields.iter().collect::<Vec<_>>(),window,cx);
                        this.say(tr("Saved"),cx);
                    }
                }
                Err(message)=>{
                    if !write {this.projects.view=None;}
                    this.problem=Some(tr(match message.as_str(){
                        "Invalid project configuration"=>"Check the names, HTTPS endpoint and key.",
                        "Project history or settings could not be verified"=>"Project history or settings could not be verified",
                        "Project settings changed. Refresh and retry."=>"Project settings changed. Refresh and retry.",
                        _=>"Unable to open or update this vault. Check access and authentication.",
                    }).into());
                }
            },window,cx);
    }
    fn choose_vault(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.projects = Page::new(window, cx).with_tab(self.projects.tab);
        self.projects.vault = id;
        self.project_edit(Edit::Refresh, window, cx);
    }
    pub(super) fn project_blocks(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut blocks = self.tab_blocks(cx);
        if self.projects.tab == 1 {
            blocks.push(heading(tr("MCP permissions")).into_any_element());
            blocks.push(self.permission_card(cx).into_any_element());
        }
        blocks
    }
    fn tab_blocks(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let page = &self.projects;
        let mut tabs = segmented();
        for (i, key) in TABS.iter().enumerate() {
            tabs = tabs.child(
                self.armed(
                    segment(("project-tab", i), tr(key), page.tab == i)
                        .debug_selector(move || format!("project-tab-{i}"))
                        .flex_1()
                        .cursor_pointer(),
                    true,
                    cx,
                    move |this, w, cx| {
                        this.agent_menu = None;
                        this.projects.tab = i;
                        this.scroll.set_offset(point(px(0.), px(0.)));
                        let secret = this.projects.inputs[5].clone();
                        this.clear(&[&secret], w, cx);
                        this.projects.form = false;
                        if i == 1 {
                            this.load(w, cx);
                        } else if i != 0 {
                            if this.projects.vault.is_empty() || !this.allows_projects(&this.projects.vault) {
                                let vault = this
                                    .vaults
                                    .iter()
                                    .filter(|(id, _)| this.allows_projects(id))
                                    .min_by_key(|(_, name)| name.as_ref() != "Agents");
                                if let Some((id, _)) = vault {
                                    this.choose_vault(id.clone(), w, cx);
                                }
                            } else {
                                this.project_edit(Edit::Refresh, w, cx);
                            }
                        }
                        cx.notify();
                    },
                ),
            );
        }
        let mut blocks = vec![tabs.into_any_element()];
        if page.tab == 0 {
            blocks.extend(self.section_blocks(Pane::Developer, cx));
            blocks.extend(self.developer_blocks(cx));
            return blocks;
        }
        if page.tab == 1 {
            blocks.extend(self.agent_blocks(cx));
        }
        blocks.push(
            heading(tr(match page.tab {
                1 => "Project permissions",
                2 => "Projects",
                _ => "Activity",
            }))
            .into_any_element(),
        );
        if page.tab == 1 {
            blocks.push(
                note(tr(
                    "Rules apply to current and future projects in this vault.",
                ))
                .into_any_element(),
            );
        }
        if self.account.is_none() || self.vaults.is_empty() {
            blocks.push(note(tr("Unlock a vault to continue.")).into_any_element());
            return blocks;
        }
        let mut choices = segmented().flex_wrap();
        for (idx, (id, name)) in self.vaults.iter().enumerate() {
            let id = id.clone();
            let available = self.allows_projects(&id);
            choices = choices.child(self.armed(
                segment(("project-vault", idx), name.clone(), id == page.vault).cursor_pointer(),
                available,
                cx,
                move |this, w, cx| this.choose_vault(id.clone(), w, cx),
            ));
        }
        blocks.push(
            line()
                .child(choices)
                .child(self.armed(
                    small_button("projects-refresh", tr("Refresh"), ButtonTone::Ghost),
                    !page.vault.is_empty() && self.allows_projects(&page.vault),
                    cx,
                    |this, w, cx| this.project_edit(Edit::Refresh, w, cx),
                ))
                .into_any_element(),
        );
        if !self.allows_projects(&page.vault) {
            return blocks;
        }
        let Some(view) = &page.view else {
            return blocks;
        };
        match page.tab {
            1 => self.permission_blocks(view, &mut blocks, cx),
            2 => self.binding_blocks(view, &mut blocks, cx),
            _ => {
                let mut events = card();
                if view.config.events.is_empty() {
                    events = events.child(note(tr("No activity yet")).p(px(16.)));
                }
                for event in view.config.events.iter().rev() {
                    let time = chrono::DateTime::from_timestamp(event.time as i64, 0)
                        .map(|d| {
                            d.with_timezone(&chrono::Local)
                                .format("%Y-%m-%d %H:%M:%S")
                                .to_string()
                        })
                        .unwrap_or_default();
                    let outcome = tr(match event.outcome.as_str() {
                        "success" => "Succeeded",
                        "failure" => "Failed",
                        "started" => "Started",
                        "denied" => "Denied",
                        _ => "Settings updated",
                    });
                    events = events
                        .child(stack().child(line().child(time).child(outcome)).when(
                            !event.agent.is_empty(),
                            |el| {
                                el.child(note(format!(
                                    "{} · {} · {}",
                                    event.agent,
                                    event.project,
                                    action_name(&event.action)
                                )))
                            },
                        ))
                        .child(divider());
                }
                blocks.push(events.into_any_element());
            }
        }
        blocks
    }
    fn permission_blocks(&self, view: &View, blocks: &mut Vec<AnyElement>, cx: &mut Context<Self>) {
        let page = &self.projects;
        let cfg = &view.config;
        let mut people = segmented().flex_wrap();
        for (i, (agent, name)) in std::iter::once((None, tr("All verified agents").to_string()))
            .chain(
                cfg.agents
                    .iter()
                    .map(|(id, name)| (Some(id.clone()), name.clone())),
            )
            .enumerate()
        {
            people = people.child(self.armed(
                segment(("profile", i), name, agent == page.scope.agent).cursor_pointer(),
                true,
                cx,
                move |this, _, cx| {
                    this.projects.scope.agent = agent.clone();
                    cx.notify();
                },
            ));
        }
        blocks.push(
            line()
                .child(people)
                .child(self.armed(
                    small_button("manage-agents", tr("Manage agents"), ButtonTone::Ghost),
                    true,
                    cx,
                    |this, _, cx| {
                        this.projects.manage = !this.projects.manage;
                        cx.notify();
                    },
                ))
                .into_any_element(),
        );
        if cfg.agents.is_empty() && !page.manage && view.pending.is_empty() {
            blocks.push(
                note(tr(
                    "No verified agent yet. Use Manage agents to approve a connector.",
                ))
                .into_any_element(),
            );
        }
        if page.manage || !view.pending.is_empty() {
            let mut list=stack().child(note(tr("Request project actions from the connector, then refresh. A shared bridge counts as one agent.")))
                .child(note(tr("For separate permissions, use one isolated connector per agent."))).child(self.armed(
                    small_button("copy-project-vault",tr("Copy vault ID"),ButtonTone::Secondary),
                    true,cx,|this,window,cx|this.copy(this.projects.vault.clone(),tr("Vault ID copied").into(),window,cx),
                ));
            if !view.pending.is_empty() {
                list = list.child(self.field(
                    "profile-label",
                    Some(tr("Agent name")),
                    &page.inputs[0],
                    false,
                    false,
                    cx,
                ));
            }
            for (i, id) in view.pending.iter().enumerate() {
                let id = id.clone();
                list = list.child(line().child(short_id(&id)).child(self.armed(
                    small_button(
                        ("pair-agent", i),
                        tr("Approve agent"),
                        ButtonTone::Secondary,
                    ),
                    true,
                    cx,
                    move |this, w, cx| {
                        let name = this.text(&this.projects.inputs[0], cx);
                        this.project_edit(Edit::Pair(id.clone(), name), w, cx);
                    },
                )));
            }
            for (i, (id, name)) in cfg.agents.iter().enumerate() {
                let id = id.clone();
                list = list.child(line().child(name.clone()).child(note(short_id(&id))).child(
                    self.armed(
                        small_button(("remove-agent", i), tr("Revoke"), ButtonTone::Ghost),
                        true,
                        cx,
                        move |this, w, cx| this.project_edit(Edit::Revoke(id.clone()), w, cx),
                    ),
                ));
            }
            blocks.push(card().child(list).into_any_element());
        }
        let mut title = line()
            .child(heading(tr("Allowed actions")))
            .child(self.armed(
                small_button("add-action", tr("Add action"), ButtonTone::Ghost),
                true,
                cx,
                |this, _, cx| {
                    this.projects.adding = !this.projects.adding;
                    cx.notify();
                },
            ));
        if let Some(project) = &page.scope.project {
            title = title.child(note(project.clone()));
        }
        blocks.push(title.into_any_element());
        if page.adding {
            blocks.push(
                card()
                    .child(
                        stack()
                            .child(self.field(
                                "action-name",
                                Some(tr("Action name")),
                                &page.inputs[1],
                                false,
                                false,
                                cx,
                            ))
                            .child(self.stages(cx))
                            .child(self.armed(
                                small_button("action-save", tr("Add"), ButtonTone::Primary),
                                true,
                                cx,
                                |this, w, cx| {
                                    this.project_edit(
                                        Edit::AddAction(
                                            this.text(&this.projects.inputs[1], cx),
                                            this.projects.stage,
                                        ),
                                        w,
                                        cx,
                                    );
                                },
                            )),
                    )
                    .into_any_element(),
            );
        }
        let mut actions = card();
        for (index, action) in cfg.actions.iter().enumerate() {
            let active = cfg.decision(&action.name, &page.scope);
            let mut setting = segmented().flex_wrap();
            for (i, (choice, label)) in [
                (Decision::Allow, "Always allow"),
                (Decision::Ask, "Ask"),
                (Decision::Deny, "Deny"),
            ]
            .into_iter()
            .enumerate()
            {
                let name = action.name.clone();
                let scope = page.scope.clone();
                setting = setting.child(
                    self.armed(
                        segment(
                            ("project-policy", index * 3 + i),
                            tr(label),
                            active == choice,
                        )
                        .cursor_pointer(),
                        true,
                        cx,
                        move |this, w, cx| {
                            this.project_edit(
                                Edit::Rule(scope.clone(), name.clone(), Some(choice)),
                                w,
                                cx,
                            )
                        },
                    ),
                );
            }
            let mut row = line()
                .p(px(15.))
                .child(labels(action_name(&action.name), stage_name(action.stage)))
                .child(setting);
            let name = action.name.clone();
            if cfg
                .rules
                .iter()
                .any(|r| r.action == name && r.scope == page.scope)
            {
                let scope = page.scope.clone();
                row = row.child(self.armed(
                    small_button(("reset-policy", index), tr("Inherit"), ButtonTone::Ghost),
                    true,
                    cx,
                    move |this, w, cx| {
                        this.project_edit(Edit::Rule(scope.clone(), name.clone(), None), w, cx)
                    },
                ));
            } else if page.scope == Scope::default()
                && index >= 3
                && !cfg.bindings.iter().any(|b| b.action == name)
            {
                row = row.child(self.armed(
                    small_button(("remove-action", index), tr("Remove"), ButtonTone::Ghost),
                    true,
                    cx,
                    move |this, w, cx| this.project_edit(Edit::RemoveAction(name.clone()), w, cx),
                ));
            }
            actions = actions.child(row).child(divider());
        }
        actions = actions.child(
            line()
                .p(px(15.))
                .justify_between()
                .child(tr("Read or copy keys"))
                .child(note(tr("Blocked for agents"))),
        );
        blocks.push(actions.into_any_element());
        blocks.push(heading(tr("Exceptions")).into_any_element());
        let mut exceptions = stack().child(self.armed(
            small_button(
                "exception",
                tr("Add an exception for an agent or project"),
                ButtonTone::Secondary,
            ),
            true,
            cx,
            |this, _, cx| {
                this.projects.exceptions = !this.projects.exceptions;
                cx.notify();
            },
        ));
        if page.exceptions || page.scope.project.is_some() {
            let mut projects = segmented().flex_wrap();
            for (i, project) in std::iter::once(None)
                .chain(cfg.projects().into_iter().map(Some))
                .enumerate()
            {
                let label = project.clone().unwrap_or_else(|| tr("All projects").into());
                projects = projects.child(
                    self.armed(
                        segment(
                            ("exception-project", i),
                            label,
                            project == page.scope.project,
                        )
                        .cursor_pointer(),
                        true,
                        cx,
                        move |this, _, cx| {
                            this.projects.scope.project = project.clone();
                            cx.notify();
                        },
                    ),
                );
            }
            exceptions = exceptions
                .child(note(tr(
                    "Select an agent above or a project below, then change an action.",
                )))
                .child(projects);
        }
        for (i, r) in cfg.rules.iter().enumerate() {
            let scope = r.scope.clone();
            let label = format!(
                "{} · {} · {} · {}",
                scope
                    .agent
                    .as_ref()
                    .and_then(|k| cfg.agents.get(k))
                    .map_or(tr("All verified agents"), String::as_str),
                scope.project.as_deref().unwrap_or(tr("All projects")),
                action_name(&r.action),
                tr(match r.decision {
                    Decision::Ask => "Ask",
                    Decision::Deny => "Deny",
                    Decision::Allow => "Always allow",
                })
            );
            exceptions = exceptions.child(self.armed(
                button(("edit-rule", i), label, ButtonTone::Ghost),
                true,
                cx,
                move |this, _, cx| {
                    this.projects.scope = scope.clone();
                    this.scroll.set_offset(point(px(0.), px(0.)));
                    cx.notify();
                },
            ));
        }
        blocks.push(card().child(exceptions).into_any_element());
        blocks.push(
            note(tr(
                "Each project uses its own keys. Agents only receive the outcome.",
            ))
            .into_any_element(),
        );
    }

    fn stages(&self, cx: &mut Context<Self>) -> Div {
        let mut tabs = segmented().flex_wrap();
        for (i, stage) in [Stage::Development, Stage::Preview, Stage::Production]
            .into_iter()
            .enumerate()
        {
            tabs = tabs.child(
                self.armed(
                    segment(
                        ("binding-stage", i),
                        stage_name(stage),
                        self.projects.stage == stage,
                    )
                    .cursor_pointer(),
                    true,
                    cx,
                    move |this, w, cx| {
                        let secret = this.projects.inputs[5].clone();
                        this.clear(&[&secret], w, cx);
                        this.projects.stage = stage;
                        this.projects.action = match stage {
                            Stage::Development => "test",
                            Stage::Preview => "preview",
                            Stage::Production => "publish",
                        }
                        .into();
                        cx.notify();
                    },
                ),
            );
        }
        tabs
    }
    fn binding_blocks(&self, view: &View, blocks: &mut Vec<AnyElement>, cx: &mut Context<Self>) {
        let page = &self.projects;
        let cfg = &view.config;
        blocks.push(
            line()
                .child(self.stages(cx))
                .child(self.armed(
                    small_button("compare-project", tr("Compare"), ButtonTone::Ghost),
                    true,
                    cx,
                    |this, _, cx| {
                        this.projects.compare = !this.projects.compare;
                        cx.notify();
                    },
                ))
                .child(self.armed(
                    small_button("bind-action", tr("Add"), ButtonTone::Primary),
                    true,
                    cx,
                    |this, w, cx| {
                        let fields = this.projects.inputs.clone();
                        this.clear(&fields.iter().collect::<Vec<_>>(), w, cx);
                        this.projects.form = !this.projects.form;
                        cx.notify();
                    },
                ))
                .into_any_element(),
        );
        blocks.push(note(tr("Local to this Mac. Bind a key to a fixed HTTPS POST request. Only the success status is returned.")).into_any_element());
        if page.form {
            let mut actions = segmented().flex_wrap();
            for (i, a) in cfg
                .actions
                .iter()
                .enumerate()
                .filter(|(_, a)| a.stage == page.stage)
            {
                let name = a.name.clone();
                actions = actions.child(
                    self.armed(
                        segment(
                            ("choose-action", i),
                            action_name(&name),
                            name == page.action,
                        )
                        .cursor_pointer(),
                        true,
                        cx,
                        move |this, _, cx| {
                            this.projects.action = name.clone();
                            cx.notify();
                        },
                    ),
                );
            }
            let mut form = stack().child(actions);
            for (i, (id, label)) in [
                ("bind-project", "Project"),
                ("bind-variable", "Variable name"),
                ("bind-endpoint", "HTTPS endpoint"),
                ("bind-key", "Bearer token"),
            ]
            .into_iter()
            .enumerate()
            {
                form = form.child(self.field(
                    id,
                    Some(tr(label)),
                    &page.inputs[i + 2],
                    i == 3,
                    true,
                    cx,
                ));
            }
            let mut buttons = line();
            for (i, (label, once)) in [("Save", false), ("Use once", true)]
                .into_iter()
                .enumerate()
            {
                buttons = buttons.child(self.armed(
                    small_button(
                        ("project-save", i),
                        tr(label),
                        if once {
                            ButtonTone::Secondary
                        } else {
                            ButtonTone::Primary
                        },
                    ),
                    true,
                    cx,
                    move |this, w, cx| {
                        let fields = &this.projects.inputs;
                        let binding = Binding {
                            action: this.projects.action.clone(),
                            project: this.text(&fields[2], cx).trim().into(),
                            variable: this.text(&fields[3], cx).trim().into(),
                            endpoint: this.text(&fields[4], cx).trim().into(),
                        };
                        let field = fields[5].clone();
                        let token = Zeroizing::new(this.text(&field, cx));
                        this.clear(&[&field], w, cx);
                        this.project_edit(Edit::Bind(binding, token, once), w, cx);
                    },
                ));
            }
            blocks.push(card().child(form.child(note(tr("One key per project action. Saving replaces the binding. One-time keys expire after two minutes or on lock."))).child(buttons)).into_any_element());
        }
        if cfg.bindings.is_empty() {
            blocks.push(note(tr("No project actions configured.")).into_any_element());
        }
        for (i, project) in cfg.projects().iter().enumerate() {
            let mut group = stack().child(heading(project.clone()));
            if page.compare {
                for stage in [Stage::Development, Stage::Preview, Stage::Production] {
                    let missing = cfg.missing(project, stage);
                    group = group.child(note(format!(
                        "{} · {} {}",
                        stage_name(stage),
                        tr("Missing variables"),
                        if missing.is_empty() {
                            tr("None").to_owned()
                        } else {
                            missing.join(", ")
                        }
                    )));
                }
            }
            for (idx, b) in cfg.bindings.iter().enumerate().filter(|(_, b)| {
                b.project == *project
                    && cfg
                        .actions
                        .iter()
                        .any(|a| a.name == b.action && a.stage == page.stage)
            }) {
                let (p, a) = (project.clone(), b.action.clone());
                let masked = if view.once.contains(&(p.clone(), a.clone())) {
                    tr("Use once")
                } else {
                    tr("Value hidden")
                };
                let edit = b.clone();
                group = group.child(divider()).child(
                    line()
                        .child(labels(
                            format!("{} · {}", action_name(&a), b.variable),
                            b.endpoint.clone(),
                        ))
                        .child(note(masked))
                        .child(self.armed(
                            small_button(
                                ("binding-edit", idx),
                                tr("Edit item"),
                                ButtonTone::Secondary,
                            ),
                            true,
                            cx,
                            move |this, w, cx| {
                                this.projects.form = true;
                                let secret = this.projects.inputs[5].clone();
                                this.clear(&[&secret], w, cx);
                                this.projects.action = edit.action.clone();
                                for (n, value) in [
                                    edit.project.clone(),
                                    edit.variable.clone(),
                                    edit.endpoint.clone(),
                                    String::new(),
                                ]
                                .into_iter()
                                .enumerate()
                                {
                                    this.projects.inputs[n + 2]
                                        .update(cx, |field, cx| field.set_value(value, w, cx));
                                }
                                this.scroll.set_offset(point(px(0.), px(0.)));
                                cx.notify();
                            },
                        ))
                        .child(self.armed(
                            small_button(("binding-remove", idx), tr("Remove"), ButtonTone::Ghost),
                            true,
                            cx,
                            move |this, w, cx| {
                                this.project_edit(Edit::Remove(p.clone(), a.clone()), w, cx);
                            },
                        )),
                );
            }
            blocks.push(
                card()
                    .id(("project-group", i))
                    .child(group)
                    .into_any_element(),
            );
        }
    }
}
impl Page {
    fn with_tab(mut self, tab: usize) -> Self {
        self.tab = tab;
        self
    }
}
