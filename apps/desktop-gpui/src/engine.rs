//! The backend of the shipped app, running inside this window.
//!
//! The window opens an account by itself; this module hands that account to the backend, so
//! every command the shipped interface sends (`Command`) answers here too, on the same open
//! vault. What the backend asks of the window (a file panel, a task for the window's thread)
//! comes back as a [`Request`] the window serves.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;
use vault_desktop_engine::host::{FileDialog, Host, HostFuture, MainThreadTask, PathChosen};
use vault_desktop_engine::settings::Settings;
use vault_desktop_engine::{AppState, Command, dispatch, handle_ipc_async, lock_account};
use vault_native_host::{
    host_key_path, load_or_create_host_key, load_trusted_hosts, public_key_of, save_trusted_hosts,
    socket_path, trusted_hosts_path,
};

use crate::accounts::{self, Serving};

use crate::vault::{Vault, runtime};

/// What the backend asks of the window, for the thread that owns it.
pub enum Request {
    /// Something happened that an interface may show.
    Event(String, Value),
    /// Work to run on the window's thread.
    Task(MainThreadTask),
    /// Bring the window in front.
    ShowWindow,
    MenuBar { keep: bool, menu: bool },
    PickFile(FileDialog, PathChosen),
    SaveFile(FileDialog, PathChosen),
    PickFolder(FileDialog, PathChosen),
}

struct WindowHost {
    requests: async_channel::Sender<Request>,
}

impl WindowHost {
    /// Queues a request; a window that is gone has nothing left to serve.
    fn ask(&self, request: Request) -> Result<(), String> {
        self.requests.try_send(request).map_err(|_| "la fenêtre est fermée".to_string())
    }
}

impl Host for WindowHost {
    fn emit(&self, event: &str, payload: Value) {
        let _ = self.ask(Request::Event(event.to_string(), payload));
    }

    fn spawn(&self, future: HostFuture) {
        // The runtime exists: the engine was started on it.
        if let Ok(runtime) = runtime() {
            runtime.spawn(future);
        }
    }

    fn run_on_main_thread(&self, task: MainThreadTask) -> Result<(), String> {
        self.ask(Request::Task(task))
    }

    /// The Touch ID view of this window is its own: the backend has none to embed.
    fn main_window_ns_ptr(&self) -> Option<*mut std::ffi::c_void> {
        None
    }

    fn show_main_window(&self) {
        let _ = self.ask(Request::ShowWindow);
    }

    fn focus_main_window(&self) {
        let _ = self.ask(Request::ShowWindow);
    }

    fn refresh_app_menu(&self, _state: &AppState) {
        self.emit("refresh-app-menu", Value::Null);
    }

    fn apply_menu_bar_settings(&self, keep: bool, menu: bool) {
        let _ = self.ask(Request::MenuBar { keep, menu });
    }

    fn set_launch_at_login(&self, enabled: bool) -> Result<(), String> {
        crate::login::apply(enabled)
    }

    fn downloads_dir(&self) -> Option<PathBuf> {
        let folder = PathBuf::from(std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?).join("Downloads");
        folder.is_dir().then_some(folder)
    }

    fn pick_file(&self, dialog: FileDialog, chosen: PathChosen) {
        if let Err(async_channel::TrySendError::Closed(Request::PickFile(_, chosen))) =
            self.requests.try_send(Request::PickFile(dialog, chosen))
        {
            chosen(None);
        }
    }

    fn save_file(&self, dialog: FileDialog, chosen: PathChosen) {
        if let Err(async_channel::TrySendError::Closed(Request::SaveFile(_, chosen))) =
            self.requests.try_send(Request::SaveFile(dialog, chosen))
        {
            chosen(None);
        }
    }

    fn pick_folder(&self, dialog: FileDialog, chosen: PathChosen) {
        if let Err(async_channel::TrySendError::Closed(Request::PickFolder(_, chosen))) =
            self.requests.try_send(Request::PickFolder(dialog, chosen))
        {
            chosen(None);
        }
    }
}

/// The backend and what it asks of the window. Its copies all drive the same backend.
#[derive(Clone)]
pub struct Engine {
    account: Option<String>,
    state: Arc<AppState>,
    host: Arc<dyn Host>,
    requests: async_channel::Receiver<Request>,
    /// Held while an account is being closed: an opening waits for it, so a late closing never
    /// takes away the account that was just opened again.
    closing: Arc<tokio::sync::Mutex<()>>,
}

impl Engine {
    /// Starts the backend with no account open, on the settings of this computer.
    pub fn start(app_version: &'static str) -> Result<Self, String> {
        runtime()?;
        let mut trusted = load_trusted_hosts(&trusted_hosts_path())
            .map_err(|err| format!("Liste des navigateurs autorisés illisible : {err}"))?;
        // The native host of this computer is trusted, as the shipped app trusts it at each start.
        if let Ok(key) = load_or_create_host_key(&host_key_path())
            && trusted.insert(public_key_of(&key))
        {
            let _ = save_trusted_hosts(&trusted_hosts_path(), &trusted);
        }
        let state = Arc::new(AppState::new(trusted, Settings::load().normalized(), app_version));
        let (sender, requests) = async_channel::unbounded();
        let host: Arc<dyn Host> = Arc::new(WindowHost { requests: sender });
        *state.host.lock().unwrap_or_else(|err| err.into_inner()) = Some(host.clone());
        Ok(Self { state, host, requests, closing: Arc::default(), account: None })
    }

    /// Starts answering the browser extension and the agents, unless another LocalVault
    /// already does: starting would take its socket away. Returns whether this window answers.
    pub fn serve_extension(&self) -> bool {
        if accounts::shipped_app_running() {
            return false;
        }
        let Ok(runtime) = runtime() else {
            return false;
        };
        accounts::set_serving(Some(Serving::Starting));
        let (state, host) = (self.state.clone(), self.host.clone());
        let server = state.server.clone();
        runtime.spawn(async move {
            let _ = server
                .serve_async(&socket_path(), move |request| {
                    let (state, host) = (state.clone(), host.clone());
                    async move {
                        let caching_icon = request["cmd"] == "cache_favicon";
                        let reply = handle_ipc_async(state, Some(host.clone()), request).await?;
                        if caching_icon && reply["cached"] == true {
                            // The icon cache is local and does not change the vault revision.
                            host.emit("site-icon-cached", reply["host"].clone());
                        }
                        Ok(reply)
                    }
                })
                .await;
            // The socket could not be made, or stopped: this window no longer answers.
            accounts::set_serving(None);
        });
        runtime.spawn(async {
            // The socket exists a moment after the task starts: note which one is this window's.
            for _ in 0..50 {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                if accounts::socket_answers() {
                    if let Some(mark) = accounts::socket_mark() {
                        accounts::set_serving(Some(Serving::Bound(mark)));
                    }
                    return;
                }
            }
        });
        true
    }

    /// The vault of an account the backend opened by itself, at the browser's request.
    pub fn opened_vault(&self, account_id: &str) -> Option<Vault> {
        self.state.session_node(account_id).map(Vault::shared)
    }

    /// What the backend asks of the window, in order. Serve it on the window's thread.
    pub fn requests(&self) -> async_channel::Receiver<Request> {
        self.requests.clone()
    }

    /// Hands an account this window opened to the backend. `with_password` tells the password
    /// was typed, not released by Touch ID.
    pub fn adopt(&self, account_id: &str, vault: &Vault, path: &Path, with_password: bool) -> Result<(), String> {
        let node = vault.node().ok_or("ce coffre ne se synchronise pas : le moteur ne peut pas le prendre en charge")?;
        runtime()?.block_on(async {
            let _closed = self.closing.lock().await;
            // This window writes the settings too: the backend must not save an older copy.
            self.state.reload_settings();
            self.state.adopt_session(account_id, node, path, with_password).await
        })
    }

    /// Closes an account for the backend: its commands are refused again. Call it from the
    /// window's thread, never from a task of the runtime. The closing itself runs in the
    /// background; an opening that follows waits for it.
    pub fn lock(&self, account_id: &str) {
        self.close_sessions(Some(account_id.to_string()));
    }

    pub fn agents_suspended(&self) -> bool {
        self.state.agents_suspended()
    }

    #[cfg(target_os = "macos")]
    pub fn collect_pending_passkeys(&self, account_id: &str) {
        self.state.collect_pending_macos_passkeys(account_id);
    }

    pub fn lock_all(&self) {
        self.close_sessions(None);
    }

    pub fn closing(&self) -> bool {
        self.closing.try_lock().is_err()
    }

    fn close_sessions(&self, account_id: Option<String>) {
        let closing = self.closing.clone().blocking_lock_owned();
        let state = self.state.clone();
        if let Ok(runtime) = runtime() {
            runtime.spawn(async move {
                // Closing may save the settings: on today's copy, not the one read at start.
                state.reload_settings();
                lock_account(&state, account_id.as_deref()).await;
                drop(closing);
            });
        }
    }

    /// Waits until the accounts being closed are closed. Blocks: call it off the window's
    /// thread and off the runtime.
    pub fn wait_closed(&self) {
        drop(self.closing.blocking_lock());
    }

    /// Pin commands created by this screen, even after the visible account changes.
    pub fn for_account(&self, id: &str) -> Self {
        Self { account: Some(id.to_string()), ..self.clone() }
    }

    /// Runs one command of the shipped interface and waits for its answer. Blocks: call it off
    /// the window's thread. The settings are read again first, since this window writes them too.
    pub fn security_activity(&self) -> Result<Vec<vault_desktop_engine::SecurityActivity>, String> {
        self.state.security_activity()
    }

    pub(crate) fn project_settings(&self, account: String, vault: String, revision: u64,
        edit: vault_desktop_engine::projects::Edit,
    ) -> Result<vault_desktop_engine::projects::View, String> {
        self.state.reload_settings();
        let id = uuid::Uuid::parse_str(&vault).map_err(|_| "Invalid vault")?;
        runtime()?.block_on(self.state.project_settings(account, id, revision, edit))
    }

    pub fn run(&self, command: Command) -> Result<Value, String> {
        self.state.reload_settings();
        if let Some(id) = &self.account {
            runtime()?.block_on(vault_desktop_engine::dispatch_for_account(
                &self.state, &self.host, id.clone(), command,
            ))
        } else {
            runtime()?.block_on(dispatch(&self.state, &self.host, command))
        }
    }
}
