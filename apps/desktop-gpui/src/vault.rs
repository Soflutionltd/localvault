//! An opened vault as the screens hold it: alone on this computer (the demo vault, the tests),
//! or with its sync node, which exchanges changes with the owner's other devices and with the
//! people the vaults are shared with, exactly as the shipped app does.

use std::sync::{Mutex, MutexGuard, OnceLock};

use vault_core::Store;
use vault_sync::{Node, NodeOptions, SyncMode};

use crate::accounts::Account;
use crate::device::device_name;
use crate::settings::{Settings, account_peers_path};

pub struct Vault {
    inner: Inner,
    shutdown_on_drop: bool,
}

enum Inner {
    Local(Box<Mutex<Store>>),
    Synced(Node),
}

/// The sync node runs on Tokio; the window runs on its own executor. One runtime serves every
/// account opened by this process.
pub fn runtime() -> Result<&'static tokio::runtime::Runtime, String> {
    static RUNTIME: OnceLock<Result<tokio::runtime::Runtime, String>> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_name("localvault-sync")
                .build()
                .map_err(|err| format!("Synchronisation indisponible : {err}"))
        })
        .as_ref()
        .map_err(Clone::clone)
}

impl Vault {
    /// A vault that stays on this computer.
    pub fn local(store: Store) -> Self {
        Self { inner: Inner::Local(Box::new(Mutex::new(store))), shutdown_on_drop: false }
    }

    /// Starts the sync of an opened account with the settings the shipped app uses: its list
    /// of known devices, the relay and the local network if they are on, the sync folder and
    /// the automatic backups. Blocks while the node binds: call it off the window's thread.
    pub fn synced(account: &Account, store: Store) -> Result<Self, String> {
        let settings = Settings::load();
        let mut options = NodeOptions::new(device_name(), account_peers_path(&account.id));
        options.auto_backup = settings.auto_backup_enabled;
        options.local_backup_dir = options.peer_db.parent().map(|dir| dir.to_owned());
        let folder = settings.sync_folder_for_account(&account.id);
        if !folder.trim().is_empty() {
            options.sync_folder = Some(folder.trim().into());
        }
        options.auto_sync =
            settings.labs_lan_auto_sync || settings.remote_relay_sync || options.sync_folder.is_some();
        options.mode = if settings.remote_relay_sync { SyncMode::Relay } else { SyncMode::LocalOnly };
        Self::bound(store, options)
    }

    fn bound(store: Store, options: NodeOptions) -> Result<Self, String> {
        let node = runtime()?
            .block_on(Node::bind(store, options))
            .map_err(|err| format!("Synchronisation impossible à démarrer : {err}"))?;
        Ok(Self { inner: Inner::Synced(node), shutdown_on_drop: true })
    }

    /// A vault the backend opened by itself: the screens read it through the same node.
    pub fn shared(node: Node) -> Self {
        Self { inner: Inner::Synced(node), shutdown_on_drop: false }
    }

    /// The engine keeps this node alive when the user changes accounts.
    pub fn managed_by_engine(&mut self) {
        self.shutdown_on_drop = false;
    }

    /// The node that syncs this vault, for the backend that runs commands on it; none for a
    /// vault that stays on this computer.
    pub fn node(&self) -> Option<Node> {
        match &self.inner {
            Inner::Local(_) => None,
            Inner::Synced(node) => Some(node.clone()),
        }
    }

    pub fn store(&self) -> MutexGuard<'_, Store> {
        match &self.inner {
            Inner::Local(store) => store.as_ref(),
            Inner::Synced(node) => node.store(),
        }
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Tells the other devices that this one changed the vault.
    pub fn changed(&self) {
        if let Inner::Synced(node) = &self.inner {
            node.notify_local_change();
        }
    }

    /// One message each time the vault changes, whoever changed it. Nothing for a local vault.
    pub fn changes(&self) -> Option<async_channel::Receiver<()>> {
        let Inner::Synced(node) = &self.inner else {
            return None;
        };
        let mut revisions = node.subscribe_changes();
        let (tx, rx) = async_channel::bounded(1);
        runtime().ok()?.spawn(async move {
            loop {
                tokio::select! {
                    _ = tx.closed() => break,
                    changed = revisions.changed() => if changed.is_err() { break; }
                }
                // A full channel already promises a reload; a closed one means the screen left.
                if tx.try_send(()).is_err() && tx.is_closed() {
                    break;
                }
            }
        });
        Some(rx)
    }
}

impl Drop for Vault {
    /// A locked account stops talking to the other devices.
    fn drop(&mut self) {
        if self.shutdown_on_drop && let (Inner::Synced(node), Ok(runtime)) = (&self.inner, runtime()) {
            let node = node.clone();
            runtime.spawn(async move { node.shutdown().await });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_synced_vault_tells_its_screen_when_it_changes() {
        let dir = std::env::temp_dir().join(format!("localvault-gpui-vault-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = crate::demo::open_demo_vault(&dir.join("vault.db"), "correct horse").unwrap();
        let before = store.list_all_items().unwrap().len();
        let mut options = NodeOptions::new("Test", dir.join("peers.db"));
        options.auto_sync = false;
        options.auto_backup = false;
        let vault = Vault::bound(store, options).unwrap();
        let changes = vault.changes().expect("a synced vault reports its changes");
        assert!(changes.try_recv().is_err(), "nothing changed yet");

        // The screens read the store through the node, and a change reaches whoever listens.
        assert_eq!(vault.store().list_all_items().unwrap().len(), before);
        vault.changed();
        changes.recv_blocking().unwrap();

        // A local vault has nobody to tell.
        let local = crate::demo::open_demo_vault(&dir.join("local.db"), "correct horse").unwrap();
        assert!(Vault::local(local).changes().is_none());
        drop(vault);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
