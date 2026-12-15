//! Fetch only missing icons, once per window. Save a manual override only once
//! the item itself has been committed and has a stable identifier.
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

impl MainScreen {
    pub(super) fn load_icons(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.icons.enabled = enabled;
        let Some(engine) = self.engine.clone() else { return };
        let mut ids = Vec::new();
        let mut hosts = HashSet::new();
        for row in &self.items {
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
        if ids.is_empty() && hosts.is_empty() {
            return;
        }
        let task = cx.background_spawn(async move { Cache::load(&engine, ids, hosts) });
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

    pub(super) fn persist_logo(&mut self, id: Uuid, edit: Edit, cx: &mut Context<Self>) {
        if matches!(edit, Edit::Keep) {
            return;
        }
        let Some(engine) = self.engine.clone() else {
            if self.account_id.is_none() {
                Arc::make_mut(&mut self.icons.cache).apply(id, &edit);
            } else {
                self.show_toast(crate::share_data::NO_BACKEND.into(), cx);
            }
            return;
        };
        self.icons.saving.insert(id);
        let write = cx.background_spawn(async move {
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
