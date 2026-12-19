//! Fetch missing icons on first use and retry misses when the browser supplies one.
//! Save a manual override only once the item has a stable identifier.
use super::*;
use crate::site_icons::{Badge, Cache, Edit};

#[derive(Default)]
pub(super) struct Icons {
    pub(super) cache: Arc<Cache>,
    edited: HashSet<Uuid>,
    ids: HashSet<Uuid>,
    hosts: HashSet<String>,
    pub(super) saving: HashSet<Uuid>,
    pub(super) enabled: bool,
}

impl Icons {
    fn retry_missing_host(&mut self, host: &str) -> bool {
        !self.cache.sites.contains_key(host) && self.hosts.remove(host)
    }
}

impl MainScreen {
    pub fn site_icon_cached(&mut self, host: &str, cx: &mut Context<Self>) {
        if self.icons.retry_missing_host(host) && self.icons.enabled {
            self.load_icons(self.icons.enabled, cx);
        }
    }

    pub(super) fn load_icons(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.icons.enabled = enabled;
        let Some(engine) = self.engine.clone() else { return };
        let mut batches: HashMap<Option<String>, (Vec<Uuid>, HashSet<String>)> = HashMap::new();
        for row in &self.items {
            let (ids, hosts) = batches.entry(self.origins.items.get(&row.id).cloned()).or_default();
            if self.icons.ids.insert(row.id) {
                ids.push(row.id);
            }
            if enabled {
                for host in &row.hosts {
                    if self.icons.hosts.insert(host.clone()) {
                        hosts.insert(host.clone());
                    }
                }
            }
        }
        batches.retain(|_, (ids, hosts)| !ids.is_empty() || !hosts.is_empty());
        if batches.is_empty() { return; }
        let task = cx.background_spawn(async move {
            let mut merged = Cache::default();
            for (account, (ids, hosts)) in batches {
                let source = account.map_or_else(|| engine.clone(), |id| engine.for_account(&id));
                let cache = Cache::load(&source, ids, hosts)?;
                merged.sites.extend(cache.sites);
                merged.items.extend(cache.items);
            }
            Ok::<_, String>(merged)
        });
        cx.spawn(async move |this, cx| {
            let loaded = task.await;
            this.update(cx, |this, cx| {
                match loaded {
                    Ok(cache) => {
                        let current = Arc::make_mut(&mut this.icons.cache);
                        current.sites.extend(cache.sites);
                        for (id, icon) in cache.items {
                            if !this.icons.saving.contains(&id) && !this.icons.edited.contains(&id) {
                                current.items.insert(id, icon);
                            }
                        }
                        if let Some(Modal::Editor(editor)) = &this.modal {
                            editor.update(cx, |editor, cx| {
                                editor.set_icons(this.icons.cache.clone(), this.icons.enabled, this.engine.clone());
                                cx.notify();
                            });
                        }
                    }
                    Err(message) => {
                        this.icons.ids.clear();
                        this.icons.hosts.clear();
                        this.show_toast(message.into(), cx);
                    }
                }
                cx.notify();
            }).ok();
        }).detach();
    }

    pub(super) fn persist_logo(&mut self, id: Uuid, previous: Option<Uuid>, edit: Edit, cx: &mut Context<Self>) {
        let edit = match (edit, previous) {
            (Edit::Keep, None) => return,
            (Edit::Keep, Some(old)) => self.icons.cache.items.get(&old).cloned().map_or(Edit::Keep, Edit::Replace),
            (change, _) => change,
        };
        let Some(engine) = self.item_engine(id) else {
            if self.account_id.is_none() {
                Arc::make_mut(&mut self.icons.cache).apply(id, &edit);
            } else {
                self.show_toast(crate::share_data::NO_BACKEND.into(), cx);
            }
            return;
        };
        self.icons.saving.insert(id);
        let write = cx.background_spawn(async move {
            // A move may beat the initial batch of icons back from the engine.
            let edit = if matches!(edit, Edit::Keep) && let Some(old) = previous {
                Cache::load(&engine, vec![old], HashSet::new())?.items.remove(&old).map_or(Edit::Keep, Edit::Replace)
            } else {
                edit
            };
            edit.write(&engine, id)?;
            Ok::<_, String>(edit)
        });
        cx.spawn(async move |this, cx| {
            let result = write.await;
            this.update(cx, |this, cx| {
                this.icons.saving.remove(&id);
                match result {
                    Ok(edit) => {
                        this.icons.edited.insert(id);
                        Arc::make_mut(&mut this.icons.cache).apply(id, &edit);
                    }
                    Err(message) => {
                        this.icons.ids.remove(&id);
                        this.load_icons(this.icons.enabled, cx);
                        this.show_toast(format!("Fiche enregistrée. Logo non modifié : {message}").into(), cx);
                    }
                }
                cx.notify();
            }).ok();
        }).detach();
    }

    pub(super) fn badge(&self, id: Uuid, kind: ItemKind, title: &str, hosts: &[String], size: BadgeSize) -> Option<Div> {
        Badge {
            custom: self.icons.cache.items.get(&id),
            sites: &self.icons.cache.sites,
            enabled: self.icons.enabled,
            kind, title, hosts,
        }.draw(size)
    }
}

#[cfg(test)]
mod tests {
    use super::Icons;

    #[test]
    fn browser_delivery_only_retries_the_matching_cache_miss() {
        let mut icons = Icons::default();
        icons.hosts.extend(["login.example.org".into(), "example.org".into()]);
        assert!(!icons.retry_missing_host("other.example.org"));
        assert!(icons.retry_missing_host("login.example.org"));
        assert!(!icons.retry_missing_host("login.example.org"));
        assert!(icons.hosts.contains("example.org"));
    }
}
