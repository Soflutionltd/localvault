//! Show the other copies of the open entry. A divergent version is never chosen automatically.
use super::*;
use crate::share_ui::{button, note, problem};
use vault_desktop_engine::Command;

#[derive(Default)]
pub(super) struct Links {
    rows: Vec<CopyInfo>,
    generation: u64,
    busy: bool,
    error: Option<String>,
}

struct CopyInfo {
    id: Uuid,
    vault: String,
    same: bool,
}

impl Links {
    pub(super) fn reset(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.busy = false;
        self.rows.clear();
        self.error = None;
    }

    fn set(&mut self, answer: Result<Vec<CopyInfo>, String>) {
        self.busy = false;
        match answer {
            Ok(rows) => self.rows = rows,
            Err(error) => self.error = Some(error),
        }
    }

    #[cfg(test)]
    pub(super) fn differences(&self) -> usize {
        self.rows.iter().filter(|row| !row.same).count()
    }
}

fn read(engine: &Engine, source: Uuid) -> Result<Vec<CopyInfo>, String> {
    let answer = engine.run(Command::LinkedCopies { item_id: source.to_string() })?;
    let error = "Copies liées illisibles.";
    answer["copies"].as_array().ok_or(error)?.iter().map(|row| {
        Ok(CopyInfo {
            id: Uuid::parse_str(row["id"].as_str().ok_or(error)?).map_err(|_| error)?,
            vault: row["vault_name"].as_str().ok_or(error)?.to_owned(),
            same: row["same"].as_bool().ok_or(error)?,
        })
    }).collect()
}

impl MainScreen {
    pub(super) fn refresh_links(&mut self, cx: &mut Context<Self>) {
        self.links.reset();
        let Some(item) = self.detail.as_ref().filter(|item| !item.deleted && item.link_id.is_some()) else { return };
        let source = item.id;
        let generation = self.links.generation;
        if let Some(engine) = self.item_engine(source) {
            self.links.busy = true;
            let load = cx.background_spawn(async move { read(&engine, source) });
            cx.spawn(async move |this, cx| {
                let answer = load.await;
                this.update(cx, |this, cx| {
                    if this.links.generation == generation {
                        this.links.set(answer);
                        cx.notify();
                    }
                }).ok();
            }).detach();
        } else if self.account_id.is_none() {
            let copies = self.vault.store().linked_copies(source);
            self.links.set(copies.map(|copies| copies.iter().map(|copy| CopyInfo {
                id: copy.id,
                vault: self.vaults.iter().find(|v| v.id == copy.vault_id).map_or_else(String::new, |v| v.name.to_string()),
                same: copy.same_linked_content(item),
            }).collect()).map_err(|err| err.to_string()));
        } else {
            self.links.error = Some(crate::share_data::NO_BACKEND.into());
        }
    }

    // None detaches the current entry. Some(id) explicitly selects a version for the whole group.
    pub(super) fn change_link(&mut self, source: Uuid, chosen: Option<Uuid>, cx: &mut Context<Self>) {
        if self.links.busy || self.selected != Some(source) || self.links.rows.is_empty() {
            return;
        }
        let message = match chosen {
            None => "Élément détaché : il ne suit plus ses copies.".to_owned(),
            Some(id) if id == source => "Toutes les copies reprennent cette version.".into(),
            Some(id) => {
                let Some(row) = self.links.rows.iter().find(|row| row.id == id && !row.same) else { return };
                format!("Toutes les copies reprennent la version de « {} ».", row.vault)
            }
        };
        let generation = self.links.generation;
        self.links.busy = true;
        cx.notify();
        if let Some(engine) = self.item_engine(source) {
            let task = cx.background_spawn(async move {
                match chosen {
                    None => engine.run(Command::UnlinkItem { item_id: source.to_string() }).map(|_| ()),
                    Some(id) => {
                        engine.run(Command::UseLinkedVersion { item_id: id.to_string() })?;
                        if read(&engine, id)?.iter().any(|row| !row.same) {
                            return Err("Certaines copies restent différentes.".to_string());
                        }
                        Ok(())
                    }
                }
            });
            cx.spawn(async move |this, cx| {
                let answer = task.await;
                this.update(cx, |this, cx| {
                    if this.links.generation == generation {
                        this.finish_link(answer, message, cx);
                    } else if this.selected == Some(source) {
                        this.reload_items(None, cx);
                        if let Err(err) = answer {
                            this.show_toast(err.into(), cx);
                        }
                    }
                }).ok();
            }).detach();
        } else if self.account_id.is_none() {
            let result = {
                let mut store = self.vault.store();
                match chosen {
                    None => store.unlink_item(source).map(|_| ()),
                    Some(id) => store.use_linked_version(id).map(|_| ()),
                }
            };
            self.finish_link(result.map_err(|err| err.to_string()), message, cx);
        } else {
            self.finish_link(Err(crate::share_data::NO_BACKEND.into()), message, cx);
        }
    }

    fn finish_link(&mut self, result: Result<(), String>, message: String, cx: &mut Context<Self>) {
        self.reload_items(None, cx);
        self.show_toast(result.err().unwrap_or(message).into(), cx);
    }

    pub(super) fn linked_banner(&self, cx: &mut Context<Self>) -> Option<Div> {
        let source = self.selected?;
        if let Some(err) = &self.links.error {
            return Some(problem(err.clone()));
        }
        if self.links.rows.is_empty() {
            return None;
        }
        let names = self.links.rows.iter().map(|row| format!("« {} »", row.vault)).collect::<Vec<_>>().join(", ");
        let mut banner = div().flex().flex_col().gap(px(10.)).p(px(14.)).rounded(px(12.)).bg(rgba_hex(accent_color(), 0.08))
            .child(div().flex().items_center().justify_between().gap(px(12.))
                .child(div().flex_1().min_w_0().child(note(format!("Aussi dans {names}."))))
                .child(button("unlink-item", "Détacher", ButtonTone::Secondary, true)
                    .on_click(cx.listener(move |this, _, _, cx| this.change_link(source, None, cx)))));
        for (index, row) in self.links.rows.iter().enumerate().filter(|(_, row)| !row.same) {
            let id = row.id;
            banner = banner.child(problem(format!("La version de « {} » est différente.", row.vault)))
                .child(div().flex().flex_wrap().gap(px(6.))
                    .child(button(("keep-version", index), "Garder celle-ci partout", ButtonTone::Secondary, true)
                        .on_click(cx.listener(move |this, _, _, cx| this.change_link(source, Some(source), cx))))
                    .child(button(("take-version", index), format!("Prendre celle de « {} »", row.vault), ButtonTone::Primary, true)
                        .on_click(cx.listener(move |this, _, _, cx| this.change_link(source, Some(id), cx)))));
        }
        Some(banner.when(self.links.busy, |div| div.opacity(0.6)))
    }
}
