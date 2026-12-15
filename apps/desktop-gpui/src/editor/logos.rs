//! The item owns its override. The editor only holds a preview until Save.
use super::*;
use crate::site_icons::{self, Badge, Cache, Edit};

#[derive(Default)]
pub(super) struct LogoEditor {
    pub(super) cache: Arc<Cache>,
    pub(super) show_sites: bool,
    pub(super) engine: Option<crate::engine::Engine>,
    pub(super) edit: Edit,
    pub(super) loading: bool,
    pub(super) menu: bool,
    pub(super) watches: HashMap<usize, Subscription>,
    suggestion: Option<String>,
}

impl ItemEditor {
    pub(crate) fn set_icons(&mut self, cache: Arc<Cache>, enabled: bool, engine: Option<crate::engine::Engine>) {
        self.logo.cache = cache;
        self.logo.show_sites = enabled;
        self.logo.engine = engine;
    }

    pub(crate) fn logo_edit(&self) -> Edit {
        self.logo.edit.clone()
    }

    fn custom_logo(&self) -> Option<&Arc<Image>> {
        match &self.logo.edit {
            Edit::Keep => self.id.and_then(|id| self.logo.cache.items.get(&id)),
            Edit::Remove => None,
            Edit::Replace(image) => Some(image),
        }
    }

    pub(super) fn watch_url(&mut self, key: usize, url: &Entity<InputState>, window: &mut Window, cx: &mut Context<Self>) {
        let subscription = cx.subscribe_in(url, window, |this, input, event: &InputEvent, window, cx| {
            cx.notify();
            if !matches!(event, InputEvent::Blur) {
                return;
            }
            let value = input.read(cx).value().to_string();
            let Some(host) = site_icons::normalize_host(&value) else { return };
            let title = this.title.read(cx).value().to_string();
            if title.trim().is_empty() || this.logo.suggestion.as_ref() == Some(&title) {
                let first = this.urls.first().and_then(|(_, url)| {
                    site_icons::normalize_host(&url.read(cx).value())
                });
                let name = site_icons::suggested_title(first.as_deref().unwrap_or(&host));
                this.logo.suggestion = Some(name.clone());
                this.title.update(cx, |state, cx| state.set_value(name, window, cx));
            }
            if !this.logo.show_sites || this.logo.cache.sites.contains_key(&host) {
                return;
            }
            let Some(engine) = this.logo.engine.clone() else { return };
            let task = cx.background_spawn(async move { Cache::load(&engine, Vec::new(), [host].into()) });
            cx.spawn(async move |this, cx| {
                let loaded = task.await;
                this.update(cx, |this, cx| {
                    match loaded {
                        Ok(cache) => Arc::make_mut(&mut this.logo.cache).sites.extend(cache.sites),
                        Err(message) => this.fail(message, cx),
                    }
                    cx.notify();
                }).ok();
            }).detach();
        });
        self.logo.watches.insert(key, subscription);
    }

    fn prepare_logo(&mut self, paste: bool, cx: &mut Context<Self>) {
        if self.logo.loading {
            return;
        }
        self.logo.menu = false;
        self.logo.loading = true;
        cx.notify();
        let clipboard = paste.then(|| cx.read_from_clipboard_async());
        let picker = (!paste).then(|| cx.prompt_for_paths(PathPromptOptions {
            files: true, directories: false, multiple: false, prompt: None,
        }));
        cx.spawn(async move |this, cx| {
            let outcome = if let Some(read) = clipboard {
                match read.await.ok().flatten().and_then(|item| item.entries.into_iter().find_map(|entry| {
                    if let ClipboardEntry::Image(image) = entry { Some(image.bytes) } else { None }
                })) {
                    Some(bytes) => Some(cx.background_spawn(async move { site_icons::raster(&bytes) }).await),
                    None => Some(Err("Aucune image dans le presse-papiers.".to_string())),
                }
            } else if let Some(picked) = picker {
                match picked.await {
                    Ok(Ok(paths)) => match paths.and_then(|paths| paths.into_iter().next()) {
                        Some(path) => Some(cx.background_spawn(async move { site_icons::file_logo(&path) }).await),
                        None => None,
                    },
                    _ => Some(Err("Impossible de lire ce fichier image.".to_string())),
                }
            } else {
                None
            };
            this.update(cx, |this, cx| {
                this.logo.loading = false;
                match outcome {
                    Some(Ok(image)) => {
                        this.logo.edit = Edit::Replace(image);
                        this.error = None;
                    }
                    Some(Err(message)) => this.fail(message, cx),
                    None => {}
                }
                cx.notify();
            }).ok();
        }).detach();
    }

    pub(super) fn logo_button(&self, title: &str, first_url: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let hosts: Vec<_> = self.urls.iter().filter_map(|(_, input)| {
            site_icons::normalize_host(&input.read(cx).value())
        }).collect();
        let badge = Badge {
            custom: self.custom_logo(), sites: &self.logo.cache.sites, enabled: self.logo.show_sites,
            kind: self.kind, title, hosts: &hosts,
        }.draw(BadgeSize::Large).unwrap_or_else(|| item_badge(self.template, title, first_url, BadgeSize::Large));
        div().id("edit-logo").cursor_pointer().child(badge).on_click(cx.listener(|this, _, _, cx| {
            this.logo.menu = !this.logo.menu;
            cx.notify();
        }))
    }

    pub(super) fn logo_actions(&self, cx: &mut Context<Self>) -> Div {
        div().flex().flex_wrap().gap(px(6.))
            .child(small_button("choose-logo", "Choisir un logo personnalisé", ButtonTone::Secondary)
                .on_click(cx.listener(|this, _, _, cx| this.prepare_logo(false, cx))))
            .child(small_button("paste-logo", "Coller", ButtonTone::Secondary)
                .on_click(cx.listener(|this, _, _, cx| this.prepare_logo(true, cx))))
            .when(self.custom_logo().is_some(), |row| row.child(
                small_button("remove-logo", "Retirer le logo personnalisé", ButtonTone::Ghost)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.logo.edit = Edit::Remove;
                        this.logo.menu = false;
                        cx.notify();
                    }))))
    }
}
