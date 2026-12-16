//! The selector never opens a database or unlocks another account. Only sessions
//! held by the window and still open in the engine can contribute rows.
use super::*;
use crate::avatar::Avatar;
use crate::settings::Settings;

pub(super) const ALL: &str = "Tous les comptes";
pub(super) type AccountRow = (String, SharedString, Avatar);

pub(super) fn rows(id: Option<&str>, settings: &Settings) -> Vec<AccountRow> {
    if id.is_none() {
        return Vec::new();
    }
    crate::accounts::menu_accounts(settings)
        .into_iter()
        .map(|a| (a.id.clone(), a.name.into(), Avatar::load(&a.id)))
        .collect()
}

#[derive(Default)]
pub(super) struct Origins {
    pub(super) items: HashMap<Uuid, String>,
    pub(super) vaults: HashMap<Uuid, String>,
}

#[derive(Default)]
pub(super) struct Lists {
    pub vaults: Vec<VaultRow>,
    pub items: Vec<ItemRow>,
    pub origins: Origins,
    pub live: Vec<Item>,
    pub dismissed: HashSet<String>,
}

impl Lists {
    // Shared vaults can be mounted in more than one session. Keep one coherent
    // source per vault, with the window's own session taking precedence.
    fn append(&mut self, store: &Store, source: Option<&str>) -> Result<(), String> {
        let mut ids = HashSet::new();
        for vault in read_vaults(store)? {
            if self.vaults.iter().any(|v| v.id == vault.id) {
                continue;
            }
            ids.insert(vault.id);
            if let Some(id) = source {
                self.origins.vaults.insert(vault.id, id.to_owned());
            }
            self.vaults.push(vault);
        }
        let mut seen: HashSet<_> = self.items.iter().map(|row| row.id).collect();
        let mut added = HashSet::new();
        for row in read_items(store)? {
            if !ids.contains(&row.vault_id) || !seen.insert(row.id) {
                continue;
            }
            if let Some(id) = source {
                self.origins.items.insert(row.id, id.to_owned());
            }
            added.insert(row.id);
            self.items.push(row);
        }
        let error = |e| format!("Coffre illisible : {e}");
        self.live.extend(
            store
                .list_all_items()
                .map_err(error)?
                .into_iter()
                .filter(|i| added.contains(&i.id)),
        );
        self.dismissed
            .extend(store.list_dismissed_alerts().map_err(error)?);
        Ok(())
    }
}

impl MainScreen {
    pub fn select_registered(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.close_popover(cx);
        if self.account_id.as_deref() == Some(id) {
            self.leave_collection(window, cx);
            self.choose_account(false, cx);
            self.update_scope_hint(window, cx);
        } else {
            self.switch_account(id.to_owned(), window, cx);
        }
    }

    pub(super) fn menu_rows(&self) -> Vec<(Option<String>, SharedString, Avatar)> {
        let mut rows = Vec::new();
        let mut found = false;
        for (id, name, avatar) in &self.account_rows {
            if self.account_id.as_ref() == Some(id) {
                rows.push((Some(id.clone()), self.account_name.clone(), self.avatar));
                found = true;
            } else {
                rows.push((Some(id.clone()), name.clone(), *avatar));
            }
        }
        if !found {
            rows.push((
                self.account_id.clone(),
                self.account_name.clone(),
                self.avatar,
            ));
        }
        rows
    }

    pub(super) fn update_scope_hint(&self, window: &mut Window, cx: &mut Context<Self>) {
        let hint = if self.all_accounts && self.collections.active().is_none() {
            crate::language::tr("Search in all accounts").to_owned()
        } else {
            format!("{} {}", crate::language::tr("Search in"), self.scope_name())
        };
        self.search
            .update(cx, |state, cx| state.set_placeholder(hint, window, cx));
    }

    pub(super) fn reset_scope(&mut self, cx: &mut Context<Self>) {
        self.close_entry(cx);
        self.results_scroll.set_offset(point(px(0.), px(0.)));
        self.breached.clear();
        self.checked_revisions.clear();
        self.leak_request = None;
        self.watch.reset_passwords();
        self.watch.notice = None;
        if self.leaks != Leaks::Off {
            self.leaks = Leaks::Ready;
        }
    }

    /// The window calls this only after taking a hold on the session.
    pub fn include_unlocked(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.account_id.as_deref() == Some(id) || self.sessions.contains_key(id) {
            return;
        }
        let Some(changes) = self
            .engine
            .as_ref()
            .and_then(|e| e.opened_vault(id))
            .and_then(|v| v.changes())
        else {
            return;
        };
        let task = cx.spawn(async move |this, cx| {
            while changes.recv().await.is_ok() {
                if this
                    .update(cx, |s, cx| {
                        if s.all_accounts {
                            s.reload(cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        self.sessions.insert(id.to_owned(), task);
        if self.all_accounts {
            self.reload(cx);
        } else if self.popover == Some(Popover::Account) {
            cx.notify();
        }
    }

    /// Reconcile the list with the engine if a session closed before its
    /// lock event reached the window. Drop its watcher so a reopen can subscribe.
    pub(super) fn refresh_account_sessions(&mut self, cx: &mut Context<Self>) {
        let count = self.sessions.len();
        let Some(engine) = &self.engine else { return };
        self.sessions.retain(|id, _| engine.opened_vault(id).is_some());
        if self.all_accounts && self.sessions.len() != count {
            self.reload(cx);
        }
    }

    /// The checkmark is a filter. A lock describes the live session, even
    /// when the account isn't selected or its old subscription still exists.
    pub(super) fn account_unlocked(&self, id: Option<&str>) -> bool {
        if id == self.account_id.as_deref() {
            return match (id, &self.engine) {
                (Some(id), Some(engine)) => engine.opened_vault(id).is_some(),
                _ => true, // A local or demo vault is owned by this open screen.
            };
        }
        id.is_some_and(|id| self.session(id).is_some())
    }

    pub(super) fn session(&self, id: &str) -> Option<Vault> {
        self.sessions.get(id)?;
        self.engine.as_ref()?.opened_vault(id)
    }

    pub(super) fn merged_lists(&self) -> Result<Lists, String> {
        let mut lists = Lists::default();
        lists.append(&self.vault.store(), None)?;
        for (id, _, _) in &self.account_rows {
            if let Some(vault) = self.session(id) {
                lists.append(&vault.store(), Some(id))?;
            }
        }
        let order: HashMap<_, _> = self
            .account_rows
            .iter()
            .enumerate()
            .map(|(i, row)| (&row.0, i))
            .collect();
        lists.vaults.sort_by_key(|v| {
            lists
                .origins
                .vaults
                .get(&v.id)
                .or(self.account_id.as_ref())
                .and_then(|id| order.get(id))
                .copied()
        });
        Ok(lists)
    }

    pub(super) fn vault_label(&self, vault: &VaultRow) -> SharedString {
        let label = if vault.personal && vault.name.as_ref() == "Personnel" {
            SharedString::from(crate::language::tr("Personal"))
        } else {
            vault.name.clone()
        };
        if !self.all_accounts || self.sessions.is_empty() {
            return label;
        }
        let name = self
            .origins
            .vaults
            .get(&vault.id)
            .and_then(|id| self.account_rows.iter().find(|row| row.0 == *id))
            .map_or(&self.account_name, |row| &row.1);
        format!("{label} · {name}").into()
    }

    pub(super) fn item_account(&self, id: Uuid) -> Option<String> {
        self.origins
            .items
            .get(&id)
            .or(self.account_id.as_ref())
            .cloned()
    }

    pub(super) fn item_engine(&self, id: Uuid) -> Option<Engine> {
        let engine = self.engine.as_ref()?;
        Some(match self.origins.items.get(&id) {
            Some(source) => engine.for_account(source),
            None => engine.clone(),
        })
    }

    pub(super) fn with_store<T>(
        &self,
        source: Option<&String>,
        action: impl FnOnce(&mut Store) -> Result<T, vault_core::Error>,
    ) -> Result<T, vault_core::Error> {
        match source {
            Some(id) => action(&mut self.session(id).ok_or(vault_core::Error::Locked)?.store()),
            None => action(&mut self.vault.store()),
        }
    }

    pub(super) fn with_item<T>(
        &self,
        id: Uuid,
        action: impl FnOnce(&mut Store) -> Result<T, vault_core::Error>,
    ) -> Result<T, vault_core::Error> {
        if self.all_accounts && !self.items.iter().any(|item| item.id == id) {
            return Err(vault_core::Error::ItemNotFound);
        }
        self.with_store(self.origins.items.get(&id), action)
    }

    pub(super) fn notify_item(&self, id: Uuid) {
        if let Some(source) = self.origins.items.get(&id) {
            if let Some(vault) = self.session(source) {
                vault.changed();
            }
        } else {
            self.vault.changed();
        }
    }

    pub(super) fn saved_item(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.notify_item(id);
        self.reload(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::Lists;
    use uuid::Uuid;

    #[test]
    fn combined_lists_include_favorites_archives_and_trash_once_with_their_source() {
        let home = std::env::temp_dir().join(format!("lv-scope-{}", Uuid::new_v4()));
        {
            let first =
                crate::demo::open_demo_vault(&home.join("first.db"), "correct horse").unwrap();
            let mut other =
                crate::demo::open_demo_vault(&home.join("other.db"), "correct horse").unwrap();
            let rows = other.list_all_items().unwrap();
            let favorite = rows.iter().find(|row| row.favorite).unwrap().id;
            let mut regular = rows.iter().filter(|row| !row.favorite);
            let archived = regular.next().unwrap().id;
            let deleted = regular.next().unwrap().id;
            other.archive_item(archived, true).unwrap();
            other.delete_item(deleted).unwrap();

            let mut lists = Lists::default();
            lists.append(&first, None).unwrap();
            let count = lists.items.len();
            let stars = lists.items.iter().filter(|row| row.favorite).count();
            lists.append(&other, Some("team")).unwrap();
            lists.append(&other, Some("duplicate")).unwrap();
            assert_eq!(lists.items.len(), count + rows.len());
            assert_eq!(
                lists.items.iter().filter(|row| row.favorite).count(),
                stars * 2
            );
            assert!(
                lists
                    .items
                    .iter()
                    .any(|row| row.id == archived && row.archived)
            );
            assert!(
                lists
                    .items
                    .iter()
                    .any(|row| row.id == deleted && row.deleted)
            );
            assert_eq!(lists.origins.items[&favorite], "team");
            assert!(
                lists.items[..count]
                    .iter()
                    .all(|row| !lists.origins.items.contains_key(&row.id))
            );
            assert_eq!(lists.live.len(), count + rows.len() - 2);
        }
        std::fs::remove_dir_all(home).unwrap();
    }
}
