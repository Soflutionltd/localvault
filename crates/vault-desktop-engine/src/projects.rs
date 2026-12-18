//! Device-local, use-only project credentials. This store has no item/reveal/export API.
//! The caller can choose a binding, never supply a URL, command, headers or request body.
use super::{AppState, agent_open, mcp_policy::Decision, settings, touch, with_account_store};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};
use uuid::Uuid;
use vault_core::AgentVaultKeys;
use vault_native_host::{PEER_KEY_FIELD, project_identity};
use zeroize::Zeroizing;

const REFUSED: &str = "Project action unavailable";
const INVALID: &str = "Invalid project configuration";
const CHANGED: &str = "Project settings changed. Refresh and retry.";
const CORRUPT: &str = "Project history or settings could not be verified";
type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Stage {
    Development,
    Preview,
    Production,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Action {
    pub name: String,
    pub stage: Stage,
    pub default: Decision,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct Scope {
    pub agent: Option<String>,
    pub project: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Rule {
    pub action: String,
    pub scope: Scope,
    pub decision: Decision,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Binding {
    pub project: String,
    pub action: String,
    pub variable: String,
    pub endpoint: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Event {
    pub time: u64,
    pub agent: String,
    pub project: String,
    pub action: String,
    pub outcome: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Config {
    pub revision: u64,
    pub agents: BTreeMap<String, String>,
    pub actions: Vec<Action>,
    pub rules: Vec<Rule>,
    pub bindings: Vec<Binding>,
    pub events: Vec<Event>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            revision: 0,
            agents: BTreeMap::new(),
            rules: vec![],
            bindings: vec![],
            events: vec![],
            actions: [
                ("test", Stage::Development),
                ("preview", Stage::Preview),
                ("publish", Stage::Production),
            ]
            .map(|(name, stage)| Action {
                name: name.into(),
                stage,
                default: if stage == Stage::Production {
                    Decision::Ask
                } else {
                    Decision::Allow
                },
            })
            .to_vec(),
        }
    }
}

impl Config {
    pub fn decision(&self, action: &str, scope: &Scope) -> Decision {
        let Some(base) = self.actions.iter().find(|a| a.name == action) else {
            return Decision::Deny;
        };
        // An exception for this pair wins. Independent exceptions combine conservatively.
        let mut selected = None;
        for rule in self.rules.iter().filter(|r| r.action == action) {
            if rule.scope == *scope {
                return rule.decision;
            }
            if rule.scope.agent.is_some() && rule.scope.agent != scope.agent
                || rule.scope.project.is_some() && rule.scope.project != scope.project
            {
                continue;
            }
            selected = Some(match (selected, rule.decision) {
                (Some(Decision::Deny), _) | (_, Decision::Deny) => Decision::Deny,
                (Some(Decision::Ask), _) | (_, Decision::Ask) => Decision::Ask,
                _ => Decision::Allow,
            });
        }
        selected.unwrap_or(base.default)
    }
    pub fn projects(&self) -> Vec<String> {
        let mut projects: Vec<_> = self.bindings.iter().map(|b| b.project.clone()).collect();
        projects.sort();
        projects.dedup();
        projects
    }
    pub fn missing(&self, project: &str, stage: Stage) -> Vec<String> {
        let mut vars = std::collections::BTreeSet::new();
        let mut present = std::collections::BTreeSet::new();
        for b in self.bindings.iter().filter(|b| b.project == project) {
            vars.insert(b.variable.clone());
            if self
                .actions
                .iter()
                .any(|a| a.name == b.action && a.stage == stage)
            {
                present.insert(b.variable.clone());
            }
        }
        vars.difference(&present).cloned().collect()
    }
    fn record(&mut self, agent: &str, project: &str, action: &str, outcome: &str) {
        self.events.push(Event {
            time: project_identity::now(),
            agent: agent.to_string(),
            project: project.into(),
            action: action.into(),
            outcome: outcome.into(),
        });
        if self.events.len() > 1000 {
            self.events.remove(0);
        }
    }
}

pub struct View {
    pub config: Config,
    pub pending: Vec<String>,
    pub once: Vec<(String, String)>,
}
pub enum Edit {
    Refresh,
    Pair(String, String),
    Revoke(String),
    Rule(Scope, String, Option<Decision>),
    AddAction(String, Stage),
    RemoveAction(String),
    Bind(Binding, Zeroizing<String>, bool),
    Remove(String, String),
}

#[derive(Serialize, Deserialize, Default)]
struct Store {
    config: Config,
    // These values never appear in Config, the UI model, regular vault items or MCP replies.
    values: BTreeMap<String, String>,
}
impl Drop for Store {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        for secret in self.values.values_mut() {
            secret.zeroize();
        }
    }
}
#[derive(Serialize, Deserialize)]
struct Packet {
    version: u32,
    cipher: Vec<u8>,
}
struct Once {
    generation: u64,
    until: Instant,
    secret: Zeroizing<String>,
}
#[derive(Default)]
pub(super) struct Runtime {
    pending: BTreeMap<(String, String), Instant>,
    nonces: HashMap<(String, String), u64>,
    once: HashMap<(String, String), Once>,
    memory: HashMap<String, Packet>,
}

fn valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 80
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
}
fn key(project: &str, action: &str) -> String {
    format!("{project}/{action}")
}
fn endpoint(value: &str) -> Result<reqwest::Url> {
    let url = reqwest::Url::parse(value).map_err(|_| INVALID)?;
    if value.len() > 1024
        || url.scheme() != "https"
        || url.host_str().is_none()
        || url.password().is_some()
        || !url.username().is_empty()
        || url.fragment().is_some()
        || url.query().is_some()
        || url.port().is_some()
        || value.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(INVALID.into());
    }
    Ok(url)
}

impl Store {
    fn seal(&self, keys: &AgentVaultKeys, context: &str) -> Result<Packet> {
        let (version, secret) = keys.project_key(None).map_err(|_| REFUSED)?;
        let bytes = Zeroizing::new(serde_json::to_vec(self).map_err(|_| INVALID)?);
        let cipher =
            vault_core::seal_local(&secret, context.as_bytes(), &bytes).map_err(|_| INVALID)?;
        Ok(Packet { version, cipher })
    }
    fn open(keys: &AgentVaultKeys, context: &str, packet: &Packet) -> Result<Self> {
        let (_, secret) = keys
            .project_key(Some(packet.version))
            .map_err(|_| REFUSED)?;
        let bytes = Zeroizing::new(
            vault_core::open_local(&secret, context.as_bytes(), &packet.cipher)
                .map_err(|_| CORRUPT)?,
        );
        serde_json::from_slice(&bytes).map_err(|_| CORRUPT.into())
    }
    fn change(
        &mut self,
        edit: Edit,
        pending: &[String],
    ) -> Result<Option<(String, Zeroizing<String>)>> {
        let cfg = &mut self.config;
        let mut once = None;
        match edit {
            Edit::Refresh => return Ok(None),
            Edit::Pair(id, name) => {
                if !valid(&name)
                    || !pending.contains(&id)
                    || cfg.agents.values().any(|n| n == &name)
                {
                    return Err(INVALID.into());
                }
                cfg.agents.insert(id, name);
            }
            Edit::Revoke(id) => {
                cfg.agents.remove(&id).ok_or(INVALID)?;
                cfg.rules.retain(|r| r.scope.agent.as_ref() != Some(&id));
            }
            Edit::AddAction(name, stage) => {
                if !valid(&name) || cfg.actions.iter().any(|a| a.name == name) {
                    return Err(INVALID.into());
                }
                cfg.actions.push(Action {
                    name,
                    stage,
                    default: Decision::Ask,
                });
            }
            Edit::RemoveAction(name) => {
                if matches!(name.as_str(), "test" | "preview" | "publish")
                    || cfg.bindings.iter().any(|b| b.action == name)
                {
                    return Err(INVALID.into());
                }
                cfg.actions.retain(|a| a.name != name);
                cfg.rules.retain(|r| r.action != name);
            }
            Edit::Rule(scope, action, decision) => {
                if scope
                    .agent
                    .as_ref()
                    .is_some_and(|id| !cfg.agents.contains_key(id))
                    || scope
                        .project
                        .as_ref()
                        .is_some_and(|p| !cfg.bindings.iter().any(|b| b.project == *p))
                {
                    return Err(INVALID.into());
                }
                let base = cfg
                    .actions
                    .iter_mut()
                    .find(|a| a.name == action)
                    .ok_or(INVALID)?;
                if scope == Scope::default() {
                    base.default = decision.ok_or(INVALID)?;
                } else {
                    cfg.rules.retain(|r| r.scope != scope || r.action != action);
                    if let Some(decision) = decision {
                        cfg.rules.push(Rule {
                            action,
                            scope,
                            decision,
                        });
                    }
                }
            }
            Edit::Bind(binding, secret, temporary) => {
                endpoint(&binding.endpoint)?;
                if !valid(&binding.project)
                    || !valid(&binding.variable)
                    || secret.is_empty()
                    || secret.len() > 8192
                    || !secret.bytes().all(|c| c.is_ascii_graphic())
                    || !cfg.actions.iter().any(|a| a.name == binding.action)
                {
                    return Err(INVALID.into());
                }
                let slot = key(&binding.project, &binding.action);
                if temporary {
                    if self.values.contains_key(&slot) {
                        return Err(INVALID.into());
                    }
                    once = Some((slot, secret));
                } else {
                    let _previous = self
                        .values
                        .insert(slot, secret.to_string())
                        .map(Zeroizing::new);
                }
                if let Some(old) = cfg
                    .bindings
                    .iter_mut()
                    .find(|b| b.action == binding.action && b.project == binding.project)
                {
                    if temporary && old != &binding {
                        return Err(INVALID.into());
                    }
                    *old = binding;
                } else {
                    cfg.bindings.push(binding);
                }
            }
            Edit::Remove(project, action) => {
                let _previous = self
                    .values
                    .remove(&key(&project, &action))
                    .map(Zeroizing::new);
                cfg.bindings
                    .retain(|b| b.project != project || b.action != action);
                if !cfg.bindings.iter().any(|b| b.project == project) {
                    cfg.rules
                        .retain(|r| r.scope.project.as_ref() != Some(&project));
                }
            }
        }
        cfg.revision = cfg.revision.checked_add(1).ok_or(INVALID)?;
        cfg.record("", "", "", "settings");
        Ok(once)
    }
}

struct Context {
    account: String,
    id: String,
    keys: AgentVaultKeys,
}
impl Context {
    fn open(state: &AppState, account: &str, vault: Uuid, locked: bool) -> Result<Self> {
        let keys = if locked {
            agent_open::project_keys(state, account, vault)?
        } else {
            with_account_store(state, account, |store| {
                if !super::ui(store.list_vaults())?
                    .iter()
                    .any(|v| v.id == vault)
                {
                    return Err(REFUSED.into());
                }
                super::ui(store.agent_vault_keys(vault))
            })?
        };
        Ok(Self {
            account: account.to_string(),
            keys,
            id: format!("projects-{}-{vault}", hex::encode(account)),
        })
    }
    fn for_agent(state: &AppState, vault: Uuid) -> Result<Self> {
        let accounts: Vec<_> = state
            .sessions
            .lock()
            .map_err(|_| REFUSED)?
            .keys()
            .cloned()
            .collect();
        if accounts.is_empty() {
            let ids: Vec<_> = state
                .settings
                .lock()
                .map_err(|_| REFUSED)?
                .agent_open_vaults
                .iter()
                .filter(|v| v.vault_id == vault.to_string())
                .map(|v| v.account_id.clone())
                .collect();
            if ids.len() != 1 {
                return Err(REFUSED.into());
            }
            return Self::open(state, &ids[0], vault, true);
        }
        let mut candidates = accounts
            .iter()
            .filter_map(|account| Self::open(state, account, vault, false).ok());
        let first = candidates.next().ok_or(REFUSED)?;
        if candidates.next().is_some() {
            return Err(REFUSED.into());
        }
        Ok(first)
    }
    fn path(&self) -> std::path::PathBuf {
        settings::settings_path().with_file_name(format!("{}.json", self.id))
    }
    fn read(&self, state: &AppState, runtime: &Runtime) -> Result<Store> {
        if !state.persist_settings {
            return runtime.memory.get(&self.id).map_or_else(
                || Ok(Store::default()),
                |packet| Store::open(&self.keys, &self.id, packet),
            );
        }
        match std::fs::read(self.path()) {
            Ok(raw) => Store::open(
                &self.keys,
                &self.id,
                &serde_json::from_slice(&raw).map_err(|_| CORRUPT)?,
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Store::default()),
            Err(_) => Err(CORRUPT.into()),
        }
    }
    fn save(&self, state: &AppState, runtime: &mut Runtime, store: &Store) -> Result<()> {
        let packet = store.seal(&self.keys, &self.id)?;
        if state.persist_settings {
            settings::save_to_path(&packet, &self.path())?;
        } else {
            runtime.memory.insert(self.id.clone(), packet);
        }
        Ok(())
    }
}
impl Runtime {
    pub(super) fn clear_once(&mut self) {
        self.once.clear();
    }
    fn expire(&mut self, generation: u64) {
        self.once
            .retain(|_, v| v.generation == generation && v.until > Instant::now());
        self.pending.retain(|_, expiry| *expiry > Instant::now());
        self.nonces
            .retain(|_, expiry| *expiry >= project_identity::now());
    }
    fn identity(&mut self, req: &Value) -> Result<String> {
        let peer = req[PEER_KEY_FIELD].as_str().ok_or(REFUSED)?;
        if peer.len() != 64 || hex::decode(peer).is_err() {
            return Err(REFUSED.into());
        }
        if req.get("proof").is_none() {
            return Ok(format!("bridge-{peer}"));
        }
        let (id, nonce, expiry) = project_identity::verify(req, peer).ok_or(REFUSED)?;
        if self.nonces.len() >= 4096 || self.nonces.insert((id.clone(), nonce), expiry).is_some() {
            return Err(REFUSED.into());
        }
        Ok(format!("profile-{id}-{peer}"))
    }
}

impl AppState {
    /// Local settings surface only. No IPC path accepts Edit or returns a View.
    pub async fn project_settings(
        &self,
        account: String,
        vault: Uuid,
        revision: u64,
        edit: Edit,
    ) -> Result<View> {
        let generation = self.generation();
        let write = !matches!(edit, Edit::Refresh);
        let _guard = if write {
            let guard = self.touch_unlock_lock.lock().await;
            if self.persist_settings {
                touch::confirm_presence("LocalVault · Project permissions and keys").await?;
            }
            Some(guard)
        } else {
            None
        };
        let mut runtime = self.projects.lock().map_err(|_| REFUSED)?;
        runtime.expire(generation);
        let ctx = Context::open(self, &account, vault, false)?;
        let mut store = ctx.read(self, &runtime)?;
        if self.generation() != generation || (write && revision != store.config.revision) {
            return Err(CHANGED.into());
        }
        let mut pending: Vec<_> = runtime
            .pending
            .keys()
            .filter(|(v, _)| *v == ctx.id)
            .map(|(_, id)| id.clone())
            .collect();
        if write {
            let clear = match &edit {
                Edit::Bind(b, _, _) => Some(key(&b.project, &b.action)),
                Edit::Remove(p, a) => Some(key(p, a)),
                _ => None,
            };
            let temporary = store.change(edit, &pending)?;
            ctx.save(self, &mut runtime, &store)?;
            if let Some(slot) = clear {
                runtime.once.remove(&(ctx.id.clone(), slot));
            }
            if let Some((slot, secret)) = temporary {
                let weak = std::sync::Arc::downgrade(&self.projects);
                let until = Instant::now() + Duration::from_secs(120);
                tokio::spawn(async move {
                    tokio::time::sleep_until(until.into()).await;
                    if let Some(active) = weak.upgrade() {
                        active
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .once
                            .retain(|_, entry| entry.until > Instant::now());
                    }
                });
                runtime.once.insert(
                    (ctx.id.clone(), slot),
                    Once {
                        generation,
                        until,
                        secret,
                    },
                );
            }
            pending.retain(|id| !store.config.agents.contains_key(id));
            runtime
                .pending
                .retain(|(v, id), _| *v != ctx.id || pending.contains(id));
        }
        // A spent or expired one-time binding is not an available variable.
        store.config.bindings.retain(|b| {
            let slot = key(&b.project, &b.action);
            store.values.contains_key(&slot) || runtime.once.contains_key(&(ctx.id.clone(), slot))
        });
        let once = store
            .config
            .bindings
            .iter()
            .filter(|b| {
                runtime
                    .once
                    .contains_key(&(ctx.id.clone(), key(&b.project, &b.action)))
            })
            .map(|b| (b.project.clone(), b.action.clone()))
            .collect();
        Ok(View {
            config: std::mem::take(&mut store.config),
            pending,
            once,
        })
    }
}

enum Plan {
    List(Value),
    Ask(String, String, u64),
    Execute(String, String, String, Zeroizing<String>),
}
fn plan(
    state: &AppState,
    request: &Value,
    vault: Uuid,
    generation: u64,
    agent: &str,
    approved: Option<(&str, u64)>,
) -> Result<Plan> {
    if !state.settings.lock().map_err(|_| REFUSED)?.mcp_enabled
        || state.agents_suspended()
        || !agent_open::from_mcp_bridge(state, request)
        || state.generation() != generation
    {
        return Err(REFUSED.into());
    }
    let mut runtime = state.projects.lock().map_err(|_| REFUSED)?;
    runtime.expire(generation);
    // Permission to read a locked vault never delegates external side effects.
    if request["cmd"] == "project_run" && state.sessions.lock().map_err(|_| REFUSED)?.is_empty() {
        return Err(REFUSED.into());
    }
    let ctx = Context::for_agent(state, vault)?;
    let mut store = ctx.read(state, &runtime)?;
    let cfg = &mut store.config;
    let Some(name) = cfg.agents.get(agent).cloned() else {
        if runtime.pending.len() < 32 {
            runtime.pending.insert(
                (ctx.id.clone(), agent.into()),
                Instant::now() + Duration::from_secs(300),
            );
        }
        return Err(REFUSED.into());
    };
    let project = request["project"].as_str().unwrap_or("");
    let scope = |p: &str| Scope {
        agent: Some(agent.to_owned()),
        project: Some(p.into()),
    };
    if request["cmd"] == "project_list" {
        let actions:Vec<_>=cfg.bindings.iter().filter(|b|project.is_empty()||b.project==project).filter_map(|b|{
            let decision=cfg.decision(&b.action,&scope(&b.project));
            let available=store.values.contains_key(&key(&b.project,&b.action))||runtime.once.contains_key(&(ctx.id.clone(),key(&b.project,&b.action)));
            (available && decision!=Decision::Deny).then(||json!({"project":b.project,"action":b.action,"approval_required":decision==Decision::Ask}))
        }).collect();
        return Ok(Plan::List(json!({"ok":true,"actions":actions})));
    }
    let action = request["action"].as_str().ok_or(REFUSED)?;
    if !valid(action) || !valid(project) || request["cmd"] != "project_run" {
        return Err(REFUSED.into());
    }
    let decision = cfg.decision(action, &scope(project));
    let binding = cfg
        .bindings
        .iter()
        .find(|b| b.project == project && b.action == action)
        .ok_or(REFUSED)?;
    let target = binding.endpoint.clone();
    if let Some((context, revision)) = approved
        && (context != ctx.id || revision != cfg.revision)
    {
        return Err(CHANGED.into());
    }
    match decision {
        Decision::Deny => {
            cfg.record(&name, project, action, "denied");
            ctx.save(state, &mut runtime, &store)?;
            return Err(REFUSED.into());
        }
        Decision::Ask if approved.is_none() => {
            let host = endpoint(&target)?.host_str().ok_or(REFUSED)?.to_string();
            return Ok(Plan::Ask(
                format!("LocalVault · {name} · {project} · {action} · {host}"),
                ctx.id,
                cfg.revision,
            ));
        }
        _ => {}
    }
    let slot = key(project, action);
    let temp_id = (ctx.id.clone(), slot.clone());
    if !runtime.once.contains_key(&temp_id) && !store.values.contains_key(&slot) {
        return Err(REFUSED.into());
    }
    let digest = <sha2::Sha256 as sha2::Digest>::digest(format!("{}:{slot}", ctx.id).as_bytes());
    let id = Uuid::from_slice(&digest[..16]).map_err(|_| REFUSED)?;
    if state.observe_agent_read(&ctx.account, id, state.agent_limits())? == Some("locked")
        || state.generation() != generation
    {
        return Err(REFUSED.into());
    }
    cfg.record(&name, project, action, "started");
    ctx.save(state, &mut runtime, &store)?;
    // Reserve a one-shot value before yielding to the network. A failure consumes it too.
    let secret = runtime
        .once
        .remove(&temp_id)
        .map(|v| v.secret)
        .or_else(|| store.values.remove(&slot).map(Zeroizing::new))
        .ok_or(REFUSED)?;
    Ok(Plan::Execute(ctx.id, name, target, secret))
}

fn client_request(target: &str, secret: &str) -> Result<reqwest::RequestBuilder> {
    let client = reqwest::Client::builder()
        .https_only(true)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|_| REFUSED)?;
    let auth = Zeroizing::new(format!("Bearer {secret}"));
    let mut header = reqwest::header::HeaderValue::from_str(&auth).map_err(|_| REFUSED)?;
    header.set_sensitive(true);
    Ok(client
        .post(endpoint(target)?)
        .header(reqwest::header::AUTHORIZATION, header))
}

pub(super) async fn dispatch(state: &AppState, request: &Value) -> Result<Value> {
    let generation = state.generation();
    let vault =
        Uuid::parse_str(request["vault_id"].as_str().ok_or(REFUSED)?).map_err(|_| REFUSED)?;
    let agent = {
        let mut runtime = state.projects.lock().map_err(|_| REFUSED)?;
        runtime.expire(generation);
        runtime.identity(request)?
    };
    let mut next = plan(state, request, vault, generation, &agent, None)?;
    if let Plan::Ask(reason, context, revision) = next {
        let _guard = state.touch_unlock_lock.lock().await;
        touch::confirm_presence(&reason).await?;
        next = plan(
            state,
            request,
            vault,
            generation,
            &agent,
            Some((&context, revision)),
        )?;
    }
    match next {
        Plan::List(list) => Ok(list),
        Plan::Ask(..) => Err(REFUSED.into()),
        Plan::Execute(origin, name, target, secret) => {
            let req = client_request(&target, &secret)?;
            drop(secret);
            if state.generation() != generation || state.agents_suspended() {
                return Err(REFUSED.into());
            }
            let completed = req.send().await.is_ok_and(|r| r.status().is_success());
            let mut runtime = state.projects.lock().map_err(|_| REFUSED)?;
            if let Ok(ctx) = Context::for_agent(state, vault)
                && ctx.id == origin
            {
                let mut store = ctx.read(state, &runtime)?;
                store.config.record(
                    &name,
                    request["project"].as_str().ok_or(REFUSED)?,
                    request["action"].as_str().ok_or(REFUSED)?,
                    if completed { "success" } else { "failure" },
                );
                ctx.save(state, &mut runtime, &store)?;
            }
            Ok(json!({"ok":true,"completed":completed}))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn binding(project: &str, action: &str) -> Binding {
        Binding {
            project: project.into(),
            action: action.into(),
            endpoint: "https://api.example.org/run".into(),
            variable: "TOKEN".into(),
        }
    }
    fn synthetic() -> Zeroizing<String> {
        Zeroizing::new(hex::encode(vault_core::random_secret().unwrap().as_slice()))
    }
    #[test]
    fn current_and_future_projects_inherit_with_exceptions_and_revocation() {
        let mut store = Store::default();
        for name in ["alpha", "beta"] {
            store
                .change(Edit::Pair(name.into(), name.into()), &[name.into()])
                .unwrap();
        }
        let first = Scope {
            agent: Some("alpha".into()),
            project: Some("current".into()),
        };
        let second = Scope {
            agent: Some("beta".into()),
            project: Some("current".into()),
        };
        store
            .change(
                Edit::Bind(binding("current", "publish"), synthetic(), false),
                &[],
            )
            .unwrap();
        assert_eq!(store.config.decision("publish", &first), Decision::Ask);
        store
            .change(
                Edit::Rule(Scope::default(), "publish".into(), Some(Decision::Allow)),
                &[],
            )
            .unwrap();
        store
            .change(
                Edit::Bind(binding("future", "publish"), synthetic(), false),
                &[],
            )
            .unwrap();
        for project in store.config.projects() {
            assert_eq!(
                store.config.decision(
                    "publish",
                    &Scope {
                        project: Some(project),
                        ..first.clone()
                    }
                ),
                Decision::Allow
            );
        }
        let agent = Scope {
            agent: first.agent.clone(),
            project: None,
        };
        store
            .change(
                Edit::Rule(agent.clone(), "publish".into(), Some(Decision::Deny)),
                &[],
            )
            .unwrap();
        assert_eq!(store.config.decision("publish", &first), Decision::Deny);
        assert_eq!(store.config.decision("publish", &second), Decision::Allow);
        store
            .change(
                Edit::Rule(first.clone(), "publish".into(), Some(Decision::Ask)),
                &[],
            )
            .unwrap();
        assert_eq!(store.config.decision("publish", &first), Decision::Ask);
        store
            .change(Edit::Rule(first.clone(), "publish".into(), None), &[])
            .unwrap();
        assert_eq!(store.config.decision("publish", &first), Decision::Deny);
        store.change(Edit::Revoke("alpha".into()), &[]).unwrap();
        assert!(store.config.rules.is_empty() && !store.config.agents.contains_key("alpha"));
        assert_eq!(store.config.missing("future", Stage::Preview), ["TOKEN"]);
        assert!(store.config.missing("future", Stage::Production).is_empty());
    }
    #[test]
    fn connector_cannot_claim_another_identity_or_replay() {
        let mut runtime = Runtime::default();
        let mut request = json!({"agent":"trusted","project":"example","action":"test"});
        assert!(runtime.identity(&request).is_err());
        let peer = "a".repeat(64);
        request[PEER_KEY_FIELD] = json!(peer);
        assert_eq!(
            runtime.identity(&request).unwrap(),
            format!("bridge-{peer}")
        );
        project_identity::sign(&mut request, &peer, &[3; 32]).unwrap();
        let id = runtime.identity(&request).unwrap();
        assert!(id.starts_with("profile-"));
        assert!(runtime.identity(&request).is_err());
        request["proof"] = Value::Null;
        assert!(runtime.identity(&request).is_err());
    }
    #[test]
    fn store_is_bound_to_vault_and_context_and_never_projects_values() {
        let mut store = Store::default();
        let secret = synthetic();
        store
            .change(
                Edit::Bind(binding("demo", "test"), secret.clone(), false),
                &[],
            )
            .unwrap();
        assert!(
            !serde_json::to_string(&store.config)
                .unwrap()
                .contains(secret.as_str())
        );
        let raw = Zeroizing::new(format!("1:{}", synthetic().as_str()));
        let keys = AgentVaultKeys::from_secret_string(Uuid::new_v4(), &raw).unwrap();
        let mut packet = store.seal(&keys, "current").unwrap();
        assert!(Store::open(&keys, "current", &packet).is_ok());
        assert!(Store::open(&keys, "other", &packet).is_err());
        let other = AgentVaultKeys::from_secret_string(Uuid::new_v4(), &raw).unwrap();
        assert!(Store::open(&other, "current", &packet).is_err());
        packet.cipher[25] ^= 1;
        assert!(Store::open(&keys, "current", &packet).is_err());
    }
    #[tokio::test]
    async fn approval_expires_on_policy_change_and_lock_discards_ephemeral_keys() {
        let (state, vault, dir) = crate::tests::agent_test_state().await;
        let account = super::super::PRIMARY_ACCOUNT_ID.to_owned();
        let mut req = json!({"cmd":"project_run","client":"mcp","vault_id":vault,"project":"sample","action":"publish"});
        req[PEER_KEY_FIELD] = json!("b".repeat(64));
        assert!(dispatch(&state, &req).await.is_err());
        let view = state
            .project_settings(account.clone(), vault, 0, Edit::Refresh)
            .await
            .unwrap();
        let id = view.pending[0].clone();
        state
            .project_settings(
                account.clone(),
                vault,
                0,
                Edit::Pair(id.clone(), "sample".into()),
            )
            .await
            .unwrap();
        state
            .project_settings(
                account.clone(),
                vault,
                1,
                Edit::Bind(binding("sample", "publish"), synthetic(), true),
            )
            .await
            .unwrap();
        let generation = state.generation();
        let Plan::Ask(_, context, revision) =
            plan(&state, &req, vault, generation, &id, None).unwrap()
        else {
            panic!("Production must ask by default");
        };
        state
            .project_settings(
                account,
                vault,
                revision,
                Edit::Rule(Scope::default(), "publish".into(), Some(Decision::Deny)),
            )
            .await
            .unwrap();
        assert!(
            plan(
                &state,
                &req,
                vault,
                generation,
                &id,
                Some((&context, revision))
            )
            .is_err()
        );
        assert_eq!(state.projects.lock().unwrap().once.len(), 1);
        super::super::lock_account(&state, None).await;
        assert!(state.projects.lock().unwrap().once.is_empty());
        assert!(plan(&state, &req, vault, state.generation(), &id, None).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn output_is_a_fixed_bearer_post_with_no_body_or_query() {
        for value in [
            "http://example.org",
            "https://user@example.org",
            "https://example.org/?q=a",
            "https://example.org/#a",
            "file:///tmp/x",
        ] {
            assert!(endpoint(value).is_err());
        }
        let req = client_request("https://example.org/run", &synthetic())
            .unwrap()
            .build()
            .unwrap();
        assert_eq!(req.method(), reqwest::Method::POST);
        assert!(req.body().is_none());
        assert!(req.headers()[reqwest::header::AUTHORIZATION].is_sensitive());
    }
    #[tokio::test]
    async fn bridge_end_to_end_without_network() {
        let (state, vault, dir) = crate::tests::agent_test_state().await;
        let account = super::super::PRIMARY_ACCOUNT_ID.to_owned();
        let peer = "a".repeat(64);
        let mut req =
            json!({"cmd":"project_list","client":"mcp","vault_id":vault,"agent":"forged"});
        req[PEER_KEY_FIELD] = json!(peer);
        assert!(dispatch(&state, &req).await.is_err());
        let view = state
            .project_settings(account.clone(), vault, 0, Edit::Refresh)
            .await
            .unwrap();
        let id = view.pending[0].clone();
        state
            .project_settings(
                account.clone(),
                vault,
                0,
                Edit::Pair(id.clone(), "Synthetic".into()),
            )
            .await
            .unwrap();
        let secret = synthetic();
        state
            .project_settings(
                account.clone(),
                vault,
                1,
                Edit::Bind(binding("demo", "test"), secret.clone(), true),
            )
            .await
            .unwrap();
        assert!(
            state
                .project_settings(account.clone(), vault, 1, Edit::Revoke(id.clone()))
                .await
                .is_err()
        );
        let list = dispatch(&state, &req).await.unwrap();
        assert_eq!(list["actions"][0]["approval_required"], false);
        assert!(!list.to_string().contains(secret.as_str()));
        req["cmd"] = json!("project_run");
        req["project"] = json!("demo");
        req["action"] = json!("test");
        let run = || plan(&state, &req, vault, state.generation(), &id, None);
        assert!(matches!(run(),Ok(Plan::Execute(_,_,_,value)) if value.as_str()==secret.as_str()));
        assert!(run().is_err());
        state
            .project_settings(
                account.clone(),
                vault,
                2,
                Edit::Bind(binding("demo", "test"), synthetic(), false),
            )
            .await
            .unwrap();
        assert!(run().is_ok() && run().is_ok());
        state.settings.lock().unwrap().mcp_enabled = false;
        assert!(run().is_err());
        state.settings.lock().unwrap().mcp_enabled = true;
        state
            .project_settings(account, vault, 3, Edit::Revoke(id.clone()))
            .await
            .unwrap();
        assert!(run().is_err());
        super::super::lock_account(&state, None).await;
        assert!(run().is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
