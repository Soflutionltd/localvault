//! Media imports are explicit, one encrypted entry per original file. Never move or delete the source.
use super::*;
use crate::share_ui::{backdrop, button, compact_modal, description, modal_title, problem, tick_row};
use std::io::Read;
use std::path::{Path, PathBuf};
use vault_core::{Attachment, ItemDraft, MAX_ATTACHMENT_BYTES};

pub(super) struct MediaImport {
    lifetime: Arc<()>,
    destinations: Vec<(Uuid, SharedString)>,
    destination: Option<Uuid>,
    paths: Vec<PathBuf>,
    running: bool,
    completed: usize,
    errors: Vec<String>,
}

fn media_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\xff\xd8\xff") { return Some("image/jpeg") }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") { return Some("image/png") }
    if bytes.starts_with(b"GIF89a") || bytes.starts_with(b"GIF87a") { return Some("image/gif") }
    if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") { return Some("image/tiff") }
    if bytes.starts_with(b"BM") && bytes.len() >= 54 { return Some("image/bmp") }
    if bytes.starts_with(b"RIFF") {
        return match bytes.get(8..12)? {
            b"WEBP" => Some("image/webp"),
            b"AVI " => Some("video/x-msvideo"),
            _ => None,
        };
    }
    if bytes.starts_with(b"\x1a\x45\xdf\xa3") {
        let header = &bytes[..bytes.len().min(4096)];
        if header.windows(4).any(|w| w == b"webm") { return Some("video/webm") }
        if header.windows(8).any(|w| w == b"matroska") { return Some("video/x-matroska") }
    }
    if bytes.get(4..8)? == b"ftyp" {
        return match bytes.get(8..12)? {
            b"heic" | b"heix" | b"hevc" | b"hevx" => Some("image/heic"),
            b"avif" | b"avis" => Some("image/avif"),
            b"mif1" | b"msf1" => Some("image/heif"),
            b"qt  " => Some("video/quicktime"),
            b"isom" | b"iso2" | b"iso4" | b"iso5" | b"iso6" | b"mp41" | b"mp42" | b"avc1" | b"M4V " => Some("video/mp4"),
            _ => None,
        };
    }
    None
}

fn media_draft(path: &Path) -> Result<ItemDraft, &'static str> {
    let invalid = "Choisissez un fichier ordinaire, sans lien symbolique.";
    let too_large = "Le fichier dépasse la limite de 25 Mo.";
    let unreadable = "Lecture du fichier impossible.";
    let meta = path.symlink_metadata().map_err(|_| unreadable)?;
    if !meta.is_file() { return Err(invalid) }
    if meta.len() > MAX_ATTACHMENT_BYTES as u64 { return Err(too_large) }
    let file = std::fs::File::open(path).map_err(|_| unreadable)?;
    if !file.metadata().is_ok_and(|m| m.is_file()) { return Err(invalid) }
    let mut bytes = Zeroizing::new(Vec::new());
    file.take(MAX_ATTACHMENT_BYTES as u64 + 1).read_to_end(&mut bytes).map_err(|_| unreadable)?;
    if bytes.len() > MAX_ATTACHMENT_BYTES { return Err(too_large) }
    let mime = media_type(&bytes).ok_or("Format non reconnu. Utilisez Documents pour un autre type de fichier.")?;
    let name = path.file_name().and_then(|n| n.to_str()).ok_or("Nom de fichier illisible.")?;
    let attachment = Attachment::from_bytes(name, Some(mime.to_owned()), &bytes).map_err(|_| unreadable)?;
    Ok(ItemDraft {
        id: None, kind: Template::Media.base(), title: name.to_owned(), username: String::new(),
        password: Default::default(), urls: vec![], totp_uri: None, notes: Default::default(),
        custom_fields: Template::Media.marker().into_iter().collect(), tags: vec![], favorite: false,
        attachments: vec![attachment], passkeys: vec![],
    })
}

fn writable_destinations(store: &Store) -> Result<Vec<vault_core::VaultInfo>, &'static str> {
    Ok(store.list_vaults().map_err(|_| "Coffres indisponibles.")?.into_iter()
        .filter(|v| v.access.desktop && v.role.can_write()).collect())
}

fn save_media(store: &mut Store, vault: Uuid, draft: ItemDraft) -> Result<Uuid, &'static str> {
    if !writable_destinations(store)?.iter().any(|v| v.id == vault) {
        return Err("Ce coffre n’est plus accessible en écriture sur cet ordinateur.");
    }
    store.put_item(vault, draft).map(|item| item.id).map_err(|_| "Enregistrement refusé ou impossible.")
}

impl MainScreen {
    pub(super) fn open_media(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let writable = writable_destinations(&self.vault.store()).unwrap_or_default();
        let visible: Vec<_> = writable.into_iter().filter(|v| self.collections.shows(v.id)).collect();
        let destination = visible.iter().find(|v| v.kind == VaultKind::Personal).map(|v| v.id);
        let destinations = visible.into_iter().map(|v| (v.id, v.name.into())).collect();
        if self.creation.is_some() {
            self._modal = None;
            window.focus(&self.focus, cx);
        } else {
            self.close_modal(window, cx);
        }
        self.popover = None;
        self.modal = Some(Modal::Media(Box::new(MediaImport {
            lifetime: Arc::new(()), destinations, destination, paths, running: false, completed: 0, errors: vec![],
        })));
        cx.notify();
    }

    pub(super) fn cancel_media(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(Modal::Media(form)) = &self.modal else { return false };
        if !form.running {
            if let Some(creation) = &self.creation {
                let selected = creation.picker.read(cx).selected;
                self.choose_draft(selected, window, cx);
            } else {
                self.close_modal(window, cx);
            }
        }
        true
    }

    fn set_media_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if let Some(Modal::Media(form)) = &mut self.modal && !form.running && !paths.is_empty() {
            form.errors.clear();
            form.completed = 0;
            form.paths = paths;
            cx.notify();
        }
    }

    fn pick_media(&mut self, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: None });
        cx.spawn(async move |this, cx| {
            let choice = picker.await;
            this.update(cx, |this, cx| match choice {
                Ok(Ok(Some(files))) => this.set_media_paths(files, cx),
                Ok(Ok(None)) => {}
                _ => this.show_toast("Impossible d’ouvrir le sélecteur de fichiers.".into(), cx),
            })
        }).detach();
    }

    pub(super) fn secure_media(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Modal::Media(form)) = &mut self.modal else { return };
        let Some(vault) = form.destination else { return };
        if form.running || form.paths.is_empty() || !self.collections.shows(vault) { return }
        form.running = true;
        form.errors.clear();
        let paths = std::mem::take(&mut form.paths);
        let count = paths.len();
        let mut last = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            for (index, path) in paths.into_iter().enumerate() {
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                // Do not keep a vault handle alive while reading an external file.
                let draft = cx.background_spawn(async move { media_draft(&path) }).await;
                let Ok(session) = this.read_with(cx, |screen, _| {
                    let Some(Modal::Media(form)) = &screen.modal else { return None };
                    (form.running && form.destination == Some(vault) && screen.collections.shows(vault))
                        .then(|| (screen.vault.node(), Arc::downgrade(&form.lifetime)))
                }) else { return };
                let result = match (session, draft) {
                    (None, _) => Err("La destination n’est plus accessible."),
                    (_, Err(reason)) => Err(reason),
                    (Some((Some(node), lifetime)), Ok(draft)) => cx.background_spawn(async move {
                        let mut store = node.store().lock().map_err(|_| "Coffre indisponible.")?;
                        // A queued write must not outlive the unlocked screen.
                        let _active = lifetime.upgrade().ok_or("Session fermée.")?;
                        save_media(&mut store, vault, draft)
                    }).await,
                    (Some((None, _)), Ok(draft)) => {
                        let Ok(saved) = this.update(cx, |screen, _| save_media(&mut screen.vault.store(), vault, draft))
                            else { return };
                        saved
                    }
                };
                if this.update_in(cx, |screen, window, cx| {
                    let Some(Modal::Media(form)) = &mut screen.modal else { return };
                    match result {
                        Ok(id) => { last = Some(id); form.completed += 1; }
                        Err(reason) => form.errors.push(format!("{name} · {reason}")),
                    }
                    if index + 1 == count {
                        form.running = false;
                        let completed = form.completed;
                        if form.errors.is_empty() { screen.close_modal(window, cx) }
                        if let Some(id) = last {
                            screen.select_nav(Nav::Vault(vault), window, cx);
                            screen.close_filter(window, cx);
                            screen.category = Some(Template::Media);
                            screen.selected = Some(id);
                            screen.saved(cx);
                            let message = if completed == 1 { "1 fichier chiffré.".to_string() } else { format!("{completed} fichiers chiffrés.") };
                            screen.show_toast(message.into(), cx);
                        }
                    }
                    cx.notify();
                }).is_err() { return }
            }
        }).detach();
    }

    pub(super) fn media_zone(&self, modal: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        div().id("media-drop").w_full().flex_none().flex().flex_col().items_center().gap(px(8.))
            .rounded(px(16.)).p(px(20.)).border_1().border_color(rgba_hex(accent_color(), 0.32))
            .bg(rgba_hex(accent_color(), 0.04))
            .drag_over::<ExternalPaths>(|s, _, _, _| s.border_color(rgb(accent_color())).bg(rgba_hex(accent_color(), 0.13)))
            .on_drop(cx.listener(move |this, files: &ExternalPaths, window, cx| {
                if modal { this.set_media_paths(files.paths().to_vec(), cx) }
                else if this.modal.is_none() { this.open_media(files.paths().to_vec(), window, cx) }
            }))
            .child(Template::Media.art(42.))
            .child(div().text_center().font_weight(FontWeight::SEMIBOLD).child("Déposez vos photos et vidéos ici"))
            .child(description("25 Mo maximum par fichier. Les originaux restent sur votre ordinateur."))
            .child(button("choose-media", "Choisir des fichiers", ButtonTone::Secondary, false)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if !modal { this.open_media(vec![], window, cx) }
                    this.pick_media(cx);
                })))
    }

    pub(super) fn media_layer(&self, form: &MediaImport, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut body = div().id("media-scroll").min_h_0().overflow_y_scroll().flex().flex_col().gap(px(10.));
        if form.running {
            body = body.child(description(format!("Chiffrement en cours… Fichiers enregistrés · {}", form.completed)));
        } else if form.destinations.is_empty() {
            body = body.child(problem("Aucun coffre accessible en écriture dans cette vue."));
        } else {
            body = body.child(self.media_zone(true, cx));
            for path in &form.paths {
                body = body.child(div().flex_none().truncate().child(path.file_name().unwrap_or_default().to_string_lossy().into_owned()));
            }
            for error in &form.errors { body = body.child(problem(error.clone())) }
            body = body.child(modal_title("Coffre de destination"));
            for (index, (id, name)) in form.destinations.iter().enumerate() {
                let id = *id;
                body = body.child(tick_row(("media-vault", index), name.clone(), form.destination == Some(id), true)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(Modal::Media(form)) = &mut this.modal { form.destination = Some(id); cx.notify() }
                    })));
            }
        }
        let mut panel = compact_modal(490.).child(modal_title("Photos et vidéos")).child(body);
        if !form.running {
            let mut actions = div().flex_none().flex().justify_end().gap(px(10.))
                .child(button("cancel-media", if form.errors.is_empty() { "Annuler" } else { "Fermer" }, ButtonTone::Secondary, false)
                    .on_click(cx.listener(|this, _, w, cx| { this.cancel_media(w, cx); })));
            if !form.paths.is_empty() && form.destination.is_some() {
                actions = actions.child(button("save-media", "Chiffrer et enregistrer", ButtonTone::Primary, false)
                    .on_click(cx.listener(|this, _, w, cx| this.secure_media(w, cx))));
            }
            panel = panel.child(actions);
        }
        backdrop("media-modal").child(panel)
    }
}

#[cfg(test)]
mod tests {
    use super::{ItemKind, MAX_ATTACHMENT_BYTES, Template, media_draft};
    use std::fs;

    #[test]
    fn media_is_copied_byte_for_byte_and_has_a_separate_category() {
        let dir = tempfile::tempdir().unwrap();
        for (name, payload, mime) in [
            ("photo.jpg", b"\xff\xd8\xff\xe0demo".as_slice(), "image/jpeg"),
            ("movie.MOV", b"\0\0\0\x14ftypqt  demo", "video/quicktime"),
            ("clip.mp4", b"\0\0\0\x14ftypmp42demo", "video/mp4"),
            ("portrait.heic", b"\0\0\0\x14ftypheicdemo", "image/heic"),
        ] {
            let path = dir.path().join(name);
            fs::write(&path, payload).unwrap();
            let draft = media_draft(&path).unwrap();
            assert_eq!(draft.title, name);
            assert_eq!(draft.kind, ItemKind::SecureNote);
            assert_eq!(draft.custom_fields[0].value.as_str(), Template::Media.key());
            assert_ne!(Template::Media.key(), Template::Document.key());
            assert_eq!(draft.attachments[0].mime, mime);
            assert_eq!(draft.attachments[0].decode_bytes().unwrap().as_slice(), payload);
            assert_eq!(fs::read(path).unwrap(), payload);
        }
    }

    #[test]
    fn a_renamed_text_file_directory_link_or_oversized_video_is_not_imported() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sample.mp4");
        fs::write(&file, b"not a video").unwrap();
        assert!(media_draft(&file).is_err());
        assert!(media_draft(dir.path()).is_err());
        #[cfg(unix)]
        {
            fs::write(&file, b"\xff\xd8\xff\xe0demo").unwrap();
            let link = dir.path().join("link.jpg");
            std::os::unix::fs::symlink(&file, &link).unwrap();
            assert!(media_draft(&link).is_err());
        }
        fs::File::create(&file).unwrap().set_len(MAX_ATTACHMENT_BYTES as u64 + 1).unwrap();
        assert!(media_draft(&file).err().unwrap().contains("25 Mo"));
    }
}
