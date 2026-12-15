//! The destination picker deliberately reads beyond the active collection. A code
//! stays in its account. A copy in another account is independent of the original.
use super::*;
use crate::share_data::{Backend, vaults_of};
use crate::share_ui::{backdrop, button, compact_modal, description, in_background, input_box, modal_title, note, problem, tick_row};
use serde_json::Value;
use vault_core::Role;
use vault_desktop_engine::Command;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Copy,
    MoveCode,
}

#[derive(Clone)]
struct Destination {
    id: Uuid,
    name: String,
    detail: String,
    vault: Option<String>,
    search: String,
    has_code: bool,
}

impl Destination {
    fn title_or<'a>(&'a self, empty: &'a str) -> &'a str {
        if self.name.is_empty() { empty } else { &self.name }
    }

    fn vault(id: Uuid, name: String, account: Option<&str>, personal: bool, shared: bool) -> Self {
        let kind = if personal { "Personnel" } else if shared { "Partagé" } else { "Privé" };
        let detail = match account {
            Some(account) => format!("{} · {kind}", if account.is_empty() { "Compte" } else { account }),
            None if personal => "Coffre Personnel".into(),
            None => format!("Coffre {}", kind.to_lowercase()),
        };
        Self { id, name, detail, vault: None, search: String::new(), has_code: false }
    }

    fn item(id: Uuid, title: &str, username: &str, urls: &[String], vault: &str, has_code: bool) -> Self {
        let name = title.to_string();
        let login = if username.is_empty() { "Sans identifiant" } else { username };
        let warning = if has_code { " · a déjà un 2FA" } else { "" };
        let detail = format!("{login}{warning}");
        let search = fold(&format!("{name} {login} {vault} {}", urls.join(" ")));
        Self { id, name, detail, vault: Some(vault.to_owned()), search, has_code }
    }
}

fn uuid(value: &Value) -> Option<Uuid> {
    Uuid::parse_str(value.as_str()?).ok()
}

fn candidates(
    backend: &Backend, kind: Kind, account: &str, source: Uuid, source_vault: Uuid,
) -> Result<Vec<Destination>, String> {
    let vaults = vaults_of(&backend(Command::ListVaults)?);
    let writable = vaults.iter().filter(|v| Role::parse(&v.role).is_some_and(Role::can_write));
    if !writable.clone().any(|v| v.account_id == account && v.id == source_vault.to_string()) {
        return Err("Accès en écriture requis.".into());
    }
    if kind == Kind::Copy {
        let linked = backend(Command::LinkedCopies { item_id: source.to_string() })?;
        let held: HashSet<_> = linked["copies"].as_array().into_iter().flatten()
            .filter_map(|copy| uuid(&copy["vault_id"])).collect();
        let available: Vec<_> = writable.filter_map(|v| {
            let id = Uuid::parse_str(&v.id).ok()?;
            (id != source_vault && !held.contains(&id)).then_some((id, v))
        }).collect();
        let multi = available.iter().any(|(_, v)| v.account_id != account);
        return Ok(available.into_iter().map(|(id, v)| {
            Destination::vault(id, v.name.clone(), multi.then_some(v.account_name.as_str()), v.personal, v.shared)
        }).collect());
    }
    let names: HashMap<_, _> = writable.filter(|v| v.account_id == account)
        .map(|v| (v.id.as_str(), v.name.as_str())).collect();
    let answer = backend(Command::ListAllItems)?;
    let items = answer.as_array().ok_or("Liste des fiches illisible.")?;
    Ok(items.iter().filter_map(|item| {
        let id = uuid(&item["id"])?;
        if id == source || item["account_id"] != account || item["deleted"] == true || item["archived"] == true {
            return None;
        }
        let vault = names.get(item["vault_id"].as_str()?)?;
        let urls: Vec<_> = item["urls"].as_array().into_iter().flatten()
            .filter_map(|v| v.as_str().map(str::to_owned)).collect();
        Some(Destination::item(id, item["title"].as_str()?, item["username"].as_str().unwrap_or_default(),
            &urls, vault, item["has_totp"].as_bool()?))
    }).collect())
}

// Off-screen examples and the local demo have no backend session.
fn demo_candidates(store: &Store, kind: Kind, source: Uuid, source_vault: Uuid) -> vault_core::Result<Vec<Destination>> {
    let vaults = store.list_vaults()?;
    let writable = vaults.iter().filter(|v| v.role.can_write());
    if !writable.clone().any(|v| v.id == source_vault) {
        return Err(vault_core::Error::AccessDenied);
    }
    if kind == Kind::Copy {
        let shared = store.vaults_shared_with_others()?;
        let held: HashSet<_> = store.linked_copies(source)?.iter().map(|copy| copy.vault_id).collect();
        return Ok(writable.filter(|v| v.id != source_vault && !held.contains(&v.id))
            .map(|v| Destination::vault(v.id, v.name.clone(), None, v.kind == VaultKind::Personal, shared.contains(&v.id))).collect());
    }
    let names: HashMap<_, _> = writable.map(|v| (v.id, v.name.as_str())).collect();
    Ok(store.list_all_items()?.iter().filter(|item| item.id != source && !item.deleted && !item.archived)
        .filter_map(|item| Some(Destination::item(item.id, &item.title, &item.username, &item.urls,
            names.get(&item.vault_id)?, item.totp_uri.is_some()))).collect())
}

pub(super) struct Transfer {
    token: Uuid,
    kind: Kind,
    source: Uuid,
    source_vault: Uuid,
    title: String,
    vault_name: String,
    choices: Vec<Destination>,
    selected: Vec<Uuid>,
    recovery: Option<bool>,
    search: Entity<InputState>,
    overwrite: bool,
    loading: bool,
    saving: bool,
    error: Option<String>,
}

impl Transfer {
    fn chosen(&self) -> Option<&Destination> {
        let id = self.selected.first()?;
        self.choices.iter().find(|row| row.id == *id)
    }

    fn choose(&mut self, id: Uuid) {
        if self.saving || self.loading || !self.choices.iter().any(|row| row.id == id) {
            return;
        }
        self.overwrite = false;
        self.error = None;
        if self.kind == Kind::MoveCode {
            self.selected = vec![id];
        } else if self.selected.contains(&id) {
            self.selected.retain(|known| *known != id);
        } else {
            self.selected.push(id);
        }
    }

    fn command(&self) -> Option<Command> {
        let target = self.chosen()?;
        if self.saving || self.loading {
            return None;
        }
        match self.kind {
            Kind::Copy => Some(Command::CopyItemToVaults {
                item_id: self.source.to_string(),
                target_vault_ids: self.selected.iter().map(ToString::to_string).collect(),
            }),
            Kind::MoveCode if target.has_code && !self.overwrite => None,
            Kind::MoveCode => Some(Command::MoveTotp {
                from_item_id: self.source.to_string(),
                to_item_id: target.id.to_string(),
                include_recovery_codes: self.recovery.unwrap_or(false),
                overwrite_target: self.overwrite && target.has_code,
            }),
        }
    }
}

impl MainScreen {
    fn transfer_mut(&mut self) -> Option<&mut Transfer> {
        match self.modal.as_mut()? {
            Modal::Transfer(dialog) => Some(dialog),
            _ => None,
        }
    }

    pub(super) fn open_transfer(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() || self.collections.is_open() {
            return;
        }
        let Some(item) = &self.detail else { return };
        if item.deleted || item.archived || (kind == Kind::MoveCode && item.totp_uri.is_none()) {
            return;
        }
        let (source, source_vault) = (item.id, item.vault_id);
        let token = Uuid::new_v4();
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Rechercher une fiche (site, e-mail)…"));
        let recovery = (kind == Kind::MoveCode && item.custom_fields.iter()
            .any(|field| field.kind == "recovery_codes" && !field.value.trim().is_empty())).then_some(true);
        let mut dialog = Transfer {
            token, kind, source, source_vault, recovery,
            title: match (kind, item.title.is_empty()) {
                (Kind::Copy, true) => "Élément".into(),
                (Kind::MoveCode, true) => "cet élément".into(),
                _ => item.title.clone(),
            },
            vault_name: self.vaults.iter().find(|v| v.id == source_vault).map_or_else(|| "Personnel".into(), |v| v.name.to_string()),
            choices: Vec::new(), selected: Vec::new(), search: search.clone(),
            overwrite: false, saving: false, loading: self.engine.is_some(), error: None,
        };
        if let Some(engine) = self.item_engine(source) {
            let account = self.item_account(source).unwrap_or_else(|| crate::settings::PRIMARY_ACCOUNT_ID.to_owned());
            in_background(Some(backend_of(engine)), window, cx,
                move |backend| candidates(backend, kind, &account, source, source_vault),
                move |this, answer, _, _| {
                    let Some(dialog) = this.transfer_mut().filter(|d| d.token == token) else { return };
                    dialog.loading = false;
                    match answer {
                        Ok(choices) => dialog.choices = choices,
                        Err(err) => dialog.error = Some(err),
                    }
                });
        } else if self.account_id.is_none() {
            match demo_candidates(&self.vault.store(), kind, source, source_vault) {
                Ok(choices) => dialog.choices = choices,
                Err(err) => dialog.error = Some(err.to_string()),
            }
        } else {
            dialog.error = Some(crate::share_data::NO_BACKEND.into());
        }
        self._modal = Some(cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) && let Some(dialog) = this.transfer_mut() && !dialog.saving {
                dialog.selected.clear();
                dialog.overwrite = false;
                cx.notify();
            }
        }));
        self.modal = Some(Modal::Transfer(Box::new(dialog)));
        if kind == Kind::MoveCode {
            search.update(cx, |state, cx| state.focus(window, cx));
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    pub(super) fn cancel_transfer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(dialog) = self.transfer_mut() else { return false };
        if !dialog.saving {
            if dialog.overwrite {
                dialog.overwrite = false;
                cx.notify();
            } else {
                self.close_modal(window, cx);
            }
        }
        true
    }

    fn send_transfer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.detail.as_ref().filter(|item| !item.deleted && !item.archived).map(|item| (item.id, item.vault_id));
        let Some(dialog) = self.transfer_mut() else { return };
        if dialog.saving || dialog.loading || dialog.selected.is_empty() {
            return;
        }
        if open != Some((dialog.source, dialog.source_vault)) {
            self.close_modal(window, cx);
            self.show_toast("Fiche indisponible.".into(), cx);
            return;
        }
        if dialog.kind == Kind::MoveCode && !dialog.overwrite && dialog.chosen().is_some_and(|row| row.has_code) {
            dialog.overwrite = true;
            cx.notify();
            return;
        }
        let Some(command) = dialog.command() else { return };
        let token = dialog.token;
        let source = dialog.source;
        dialog.saving = true;
        dialog.error = None;
        cx.notify();
        if let Some(engine) = self.item_engine(source) {
            in_background(Some(backend_of(engine)), window, cx,
                move |backend| backend(command),
                move |this, answer, window, cx| this.finish_transfer(token, answer, window, cx));
        } else if self.account_id.is_none() {
            let Some(Modal::Transfer(dialog)) = &self.modal else { return };
            let answer = match command {
                Command::CopyItemToVaults { .. } => self.vault.store().link_item_to_vaults(dialog.source, &dialog.selected)
                    .map(|copies| serde_json::json!({ "copied": copies.len() })),
                Command::MoveTotp { include_recovery_codes, overwrite_target, .. } => self.vault.store()
                    .move_totp(dialog.source, dialog.selected[0], include_recovery_codes, overwrite_target)
                    .map(|_| serde_json::json!({ "moved": true })),
                _ => unreachable!("only copy and move are offered"),
            };
            self.finish_transfer(token, answer.map_err(|e| e.to_string()), window, cx);
        } else {
            self.finish_transfer(token, Err(crate::share_data::NO_BACKEND.into()), window, cx);
        }
    }

    fn finish_transfer(&mut self, token: Uuid, answer: Result<Value, String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.transfer_mut().filter(|d| d.token == token) else { return };
        dialog.saving = false;
        dialog.overwrite = false;
        let answer = match answer {
            Ok(answer) => answer,
            Err(err) => {
                dialog.error = Some(err);
                cx.notify();
                return;
            }
        };
        let (target, message) = match dialog.kind {
            Kind::Copy => {
                let Some(count) = answer["copied"].as_u64() else {
                    dialog.error = Some("Copie non confirmée.".into());
                    cx.notify();
                    return;
                };
                let ending = if count > 1 { "s" } else { "" };
                (None, format!("Ajouté dans {count} coffre{ending}. Il reste aussi dans « {} ».", dialog.vault_name))
            }
            Kind::MoveCode => {
                let Some(chosen) = dialog.chosen().filter(|_| answer["moved"] == true) else {
                    dialog.error = Some("Déplacement non confirmé.".into());
                    cx.notify();
                    return;
                };
                (Some(chosen.id), format!("Code 2FA déplacé vers « {} ».", chosen.title_or("la fiche")))
            }
        };
        self.close_modal(window, cx);
        self.reload_items(None, cx);
        // Keep the collection intact even when the destination is outside it.
        if let Some(target) = target && self.visible_items(cx).iter().any(|row| row.id == target) {
            self.select_item(target, cx);
        }
        self.show_toast(message.into(), cx);
    }

    pub(super) fn transfer_layer(&self, dialog: &Transfer, cx: &mut Context<Self>) -> Stateful<Div> {
        let moving = dialog.kind == Kind::MoveCode;
        let query = fold(&dialog.search.read(cx).value());
        let title = if moving {
            "Déplacer le code 2FA".to_string()
        } else {
            format!("Ajouter « {} » à d'autres coffres", dialog.title)
        };
        let mut body = div().id("transfer-body").min_h_0().overflow_y_scroll().flex().flex_col().gap(px(12.));
        if dialog.overwrite {
            let name = dialog.chosen().map_or("Cette fiche", |choice| choice.title_or("Cette fiche"));
            if let Some(chosen) = dialog.chosen() {
                body = body.child(note(chosen.detail.clone())).when_some(chosen.vault.clone(), |body, vault| body.child(note(vault)));
            }
            body = body.child(problem(format!("« {name} » possède déjà un code 2FA. Voulez-vous le remplacer ?")));
        } else {
            if moving {
                body = body.child(description(format!("Choisissez la fiche qui doit recevoir le 2FA de « {} ». La clé sera retirée de cette fiche une fois le transfert enregistré.", dialog.title)))
                    .child(note("Seules les deux fiches choisies seront modifiées. Les copies liées conserveront leur code 2FA et leurs codes de secours."))
                    .child(input_box("transfer-search", &dialog.search, false));
                if let Some(checked) = dialog.recovery {
                    body = body.child(tick_row("transfer-recovery", "Déplacer aussi les codes de secours 2FA", checked, false)
                        .cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                            if let Some(d) = this.transfer_mut() && !d.saving {
                                d.recovery = d.recovery.map(|on| !on);
                                cx.notify();
                            }
                        })));
                }
            } else {
                body = body.child(description(format!("L'élément reste dans « {} ». Choisissez les autres coffres où il doit apparaître. Une copie liée suit les modifications de la fiche tant que les versions sont identiques. Un coffre d'un autre compte reçoit une copie indépendante.", dialog.vault_name)));
            }
            let mut list = div().id("transfer-list").max_h(px(221.)).flex_none().overflow_y_scroll().flex().flex_col().gap(px(3.));
            let mut found = false;
            for (index, row) in dialog.choices.iter().enumerate().filter(|(_, row)| row.search.contains(&query)) {
                found = true;
                let id = row.id;
                let selected = dialog.selected.contains(&id);
                list = list.child(div().id(("transfer-choice", index)).px(px(10.)).py(px(8.)).flex_none()
                    .rounded(px(8.)).cursor_pointer().hover(|row| row.bg(neutral_tint(HOVER_ALPHA)))
                    .when(selected, |row| row.bg(rgba_hex(accent_color(), 0.09)))
                    .child(tick_row(("transfer-mark", index), row.title_or("Sans titre").to_owned(), selected, moving))
                    .child(div().pl(px(25.)).flex().flex_wrap().justify_between().gap(px(4.))
                        .child(note(row.detail.clone())).when_some(row.vault.clone(), |line, vault| line.child(note(vault))))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(d) = this.transfer_mut() {
                            d.choose(id);
                            cx.notify();
                        }
                    })));
            }
            if dialog.loading {
                body = body.child(note("Chargement…"));
            } else if found {
                body = body.child(list);
            } else if dialog.error.is_none() {
                body = body.child(note(if moving { "Aucune fiche correspondante." } else {
                    "Aucun autre coffre disponible. Créez un coffre dans la barre latérale ou déverrouillez un autre compte."
                }));
            }
        }
        if let Some(err) = &dialog.error {
            body = body.child(problem(err.clone()));
        }
        let count = dialog.selected.len();
        let label = if dialog.saving {
            "Enregistrement…".to_string()
        } else if dialog.overwrite {
            "Remplacer".into()
        } else if moving {
            "Déplacer le 2FA".into()
        } else if count == 0 {
            "Ajouter".into()
        } else {
            format!("Ajouter à {count} coffre{}", if count > 1 { "s" } else { "" })
        };
        let ready = count > 0 && !dialog.saving && !dialog.loading;
        let tone = if dialog.overwrite { ButtonTone::Danger } else { ButtonTone::Primary };
        let foot = div().flex().items_center().justify_end().gap(px(8.))
            .child(button("transfer-cancel", "Annuler", ButtonTone::Secondary, false)
                .when(dialog.saving, |b| b.opacity(0.5))
                .on_click(cx.listener(|this, _, window, cx| { this.cancel_transfer(window, cx); })))
            .child(button("transfer-submit", label, tone, false).when(!ready, |b| b.opacity(0.5))
                .when(ready, |b| b.on_click(cx.listener(|this, _, window, cx| this.send_transfer(window, cx)))));
        backdrop("transfer-backdrop")
            .on_action(cx.listener(|this, _: &Escape, window, cx| { this.cancel_transfer(window, cx); }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, window, cx| { this.cancel_transfer(window, cx); }))
            .child(compact_modal(486.).id("transfer-modal")
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(div().flex().justify_between().items_center().gap(px(12.)).child(modal_title(title))
                    .child(icon_button("transfer-close", paths::CLOSE, 16., secondary_color())
                        .on_click(cx.listener(|this, _, window, cx| { this.cancel_transfer(window, cx); }))))
                .child(body).child(foot))
    }
}


#[cfg(test)]
mod tests {
    use super::{Arc, Backend, Command, Destination, Kind, MainScreen, Settings, Snapshot, Uuid, candidates};
    use serde_json::json;

    #[test]
    fn only_a_copy_can_cross_accounts_and_read_only_vaults_are_never_destinations() {
        let [source, home, work, other, locked, linked, valid, foreign] = std::array::from_fn(|_| Uuid::new_v4());
        let backend: Backend = Arc::new(move |command| Ok(match command {
            Command::ListVaults => json!([
                {"id": home, "name": "Bureau", "role": "admin", "account_id": "a"},
                {"id": work, "name": "Personnel", "role": "owner", "account_id": "a"},
                {"id": other, "name": "Famille", "role": "editor", "account_id": "b"},
                {"id": locked, "name": "Archives", "role": "readonly", "account_id": "a"},
                {"id": linked, "name": "Copie", "role": "manager", "account_id": "a"}
            ]),
            Command::LinkedCopies { item_id } => {
                assert_eq!(item_id, source.to_string());
                json!({"copies": [{"vault_id": linked}]})
            }
            Command::ListAllItems => json!([
                {"id": source, "vault_id": home, "account_id": "a", "title": "Source", "has_totp": true},
                {"id": valid, "vault_id": work, "account_id": "a", "title": "École", "has_totp": true, "urls": ["https://exemple.fr"]},
                {"id": foreign, "vault_id": other, "account_id": "b", "title": "Autre", "has_totp": false},
                {"id": foreign, "vault_id": locked, "account_id": "a", "title": "Lecture", "has_totp": false},
                {"id": foreign, "vault_id": work, "account_id": "a", "title": "Corbeille", "deleted": true, "has_totp": false},
                {"id": foreign, "vault_id": work, "account_id": "b", "title": "Hors compte", "has_totp": false}
            ]),
            _ => panic!("a picker must never write"),
        }));
        assert_eq!(Destination::vault(home, "Bureau".into(), None, false, false).detail, "Coffre privé");
        assert_eq!(Destination::vault(home, "Bureau".into(), None, false, true).detail, "Coffre partagé");
        let copies = candidates(&backend, Kind::Copy, "a", source, home).unwrap();
        assert_eq!(copies[0].detail, "Compte · Privé");
        assert_eq!(copies.iter().map(|row| row.id).collect::<Vec<_>>(), [work, other]);
        let codes = candidates(&backend, Kind::MoveCode, "a", source, home).unwrap();
        assert_eq!(codes.len(), 1);
        assert_eq!(codes[0].vault.as_deref(), Some("Personnel"));
        assert!(codes[0].id == valid && codes[0].has_code);
        assert!(codes[0].search.contains("ecole") && codes[0].search.contains("exemple.fr"));
        assert!(candidates(&backend, Kind::MoveCode, "a", source, locked).is_err());
    }

    #[gpui_kit::test]
    fn a_transfer_needs_confirmation_and_can_reach_beyond_the_collection(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::AppContext as _;
        cx.update(gpui_kit::component::init);
        let dir = std::env::temp_dir().join(format!("localvault-transfer-{}", Uuid::new_v4()));
        let store = crate::demo::open_demo_vault(&dir.join("vault.db"), "correct horse").unwrap();
        let snapshot = Snapshot::read(store).unwrap();
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let copy = slot.clone();
        let (_root, cx) = cx.add_window_view(move |window, cx| {
            let screen = cx.new(|cx| MainScreen::new(snapshot, window, cx));
            *copy.borrow_mut() = Some(screen.clone());
            gpui_kit::component::Root::new(screen, window, cx)
        });
        let screen = slot.borrow().clone().unwrap();
        screen.update_in(cx, |screen, window, cx| {
            let item = |name: &str| screen.items.iter().find(|row| row.title == name).unwrap();
            let source = item("Boulangerie en ligne").id;
            let source_vault = item("Boulangerie en ligne").vault_id;
            let replace = item("Banque Démo").id;
            let outside = item("Fournisseur légumes");
            let (outside, destination) = (outside.id, outside.vault_id);
            assert_ne!(source_vault, destination);
            let settings = Settings {
                active_collection_id: "one".into(),
                collections: vec![crate::settings::VaultCollection {
                    id: "one".into(), name: "Travail".into(), vault_ids: vec![source_vault.to_string()], include_new_vaults: false,
                }],
                ..Default::default()
            };
            screen.collections.follow(&settings);
            screen.items.retain(|row| row.vault_id == source_vault);
            screen.select_item(source, cx);
            screen.open_transfer(Kind::MoveCode, window, cx);
            let dialog = screen.transfer_mut().unwrap();
            assert!(dialog.command().is_none());
            dialog.choose(replace);
            assert!(dialog.command().is_none());
            screen.send_transfer(window, cx);
            let dialog = screen.transfer_mut().unwrap();
            assert!(dialog.overwrite);
            assert!(matches!(dialog.command(), Some(Command::MoveTotp { overwrite_target: true, .. })));
            assert!(screen.cancel_transfer(window, cx));
            assert!(screen.transfer_mut().unwrap().command().is_none());
            assert!(screen.vault.store().get_item(source).unwrap().totp_uri.is_some());
            let dialog = screen.transfer_mut().unwrap();
            dialog.choose(outside);
            assert!(matches!(dialog.command(), Some(Command::MoveTotp { overwrite_target: false, .. })));
            screen.send_transfer(window, cx);
            assert!(screen.modal.is_none());
            assert!(screen.vault.store().get_item(source).unwrap().totp_uri.is_none());
            assert!(screen.vault.store().get_item(outside).unwrap().totp_uri.is_some());
            assert!(screen.vault.store().get_item(replace).unwrap().totp_uri.is_some());
            assert_eq!(screen.collections.active_id, "one");
            assert_eq!(screen.selected, Some(source));
            assert!(!screen.items.iter().any(|row| row.id == outside));
            screen.open_transfer(Kind::Copy, window, cx);
            let dialog = screen.transfer_mut().unwrap();
            dialog.choose(destination);
            dialog.choose(destination);
            assert!(dialog.command().is_none());
            dialog.choose(destination);
            assert!(matches!(dialog.command(), Some(Command::CopyItemToVaults { .. })));
            assert!(screen.vault.store().linked_copies(source).unwrap().is_empty());
            screen.send_transfer(window, cx);
            let copies = screen.vault.store().linked_copies(source).unwrap();
            assert_eq!(copies.len(), 1);
            assert_eq!(copies[0].vault_id, destination);
            assert_eq!(screen.collections.active_id, "one");
            assert!(screen.items.iter().all(|row| row.vault_id == source_vault));
            assert_eq!(screen.selected, Some(source));

            // In the other order, a move leaves the linked copy alone, including its code.
            screen.select_item(replace, cx);
            screen.open_transfer(Kind::Copy, window, cx);
            screen.transfer_mut().unwrap().choose(destination);
            screen.send_transfer(window, cx);
            assert_eq!(screen.links.differences(), 0);
            screen.open_transfer(Kind::MoveCode, window, cx);
            screen.transfer_mut().unwrap().choose(source);
            screen.send_transfer(window, cx);
            screen.select_item(replace, cx);
            assert_eq!(screen.links.differences(), 1);
            let linked = screen.vault.store().linked_copies(replace).unwrap();
            assert!(linked[0].totp_uri.is_some());
            assert!(screen.vault.store().get_item(replace).unwrap().totp_uri.is_none());
            screen.change_link(replace, Some(replace), cx);
            assert_eq!(screen.links.differences(), 0);
            assert!(screen.vault.store().get_item(linked[0].id).unwrap().totp_uri.is_none());
            screen.change_link(replace, None, cx);
            assert!(screen.vault.store().linked_copies(replace).unwrap().is_empty());
        });
        // Windows keeps the database file locked until the window releases its store.
        drop((screen, slot, _root));
        cx.update(|window, _| window.remove_window());
        cx.run_until_parked();
        std::fs::remove_dir_all(dir).unwrap();
    }
}
