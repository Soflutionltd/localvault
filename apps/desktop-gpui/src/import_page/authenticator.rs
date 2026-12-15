//! Decode a user-selected image locally. The UI only displays account labels.
use super::*;
use std::io::{Cursor, Read};
use std::path::Path;
use zeroize::Zeroizing;

fn decode(bytes: &[u8]) -> Result<Zeroizing<String>, String> {
    let bad = "Choisissez une image PNG ou JPEG contenant un seul code QR lisible.";
    if bytes.len() > 16 * 1024 * 1024 { return Err("Image trop volumineuse.".into()) }
    let mut reader = ::image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(|_| bad)?;
    if !matches!(reader.format(), Some(::image::ImageFormat::Png | ::image::ImageFormat::Jpeg)) { return Err(bad.into()) }
    let mut limits = ::image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let gray = reader.decode().map_err(|_| bad)?.into_luma8();
    let (w, h) = (gray.width() as usize, gray.height() as usize);
    if w < 32 || h < 32 { return Err(bad.into()) }
    let mut qr = rqrr::PreparedImage::prepare_from_greyscale(w, h, |x, y| gray.as_raw()[y * w + x]);
    let grids = qr.detect_grids();
    let [grid] = grids.as_slice() else { return Err(bad.into()) };
    let (_, raw) = grid.decode().map_err(|_| bad)?;
    Ok(Zeroizing::new(raw))
}

fn read_image(path: &Path) -> Result<Zeroizing<String>, String> {
    let mut bytes = Zeroizing::new(Vec::new());
    let file = std::fs::File::open(path).map_err(|_| "Impossible d’ouvrir cette image.")?;
    if !file.metadata().is_ok_and(|m| m.is_file()) { return Err("Choisissez une image.".into()) }
    file.take(16 * 1024 * 1024 + 1).read_to_end(&mut bytes).map_err(|_| "Lecture impossible.")?;
    decode(&bytes)
}

impl ImportPage {
    pub(super) fn pick_qr(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading || self.importing { return }
        let picker = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: None });
        cx.spawn_in(window, async move |this, cx| {
            let path = picker.await;
            this.update_in(cx, |page, window, cx| match path {
                Ok(Ok(Some(files))) if page.source == Source::Authenticator => {
                    if let Some(path) = files.first() { page.read_qr(path.to_owned(), window, cx) }
                }
                Ok(Ok(_)) => {}
                _ => { page.error = Some("Impossible d’ouvrir le sélecteur d’images.".into()); cx.notify(); }
            })
        }).detach();
    }

    pub(super) fn read_qr(&mut self, path: std::path::PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading || self.importing { return }
        self.error = None;
        self.preview = None;
        self.report = None;
        self.qr = None;
        self.loading = true;
        cx.notify();
        in_background(self.backend.clone(), window, cx, move |backend| {
            let payload = read_image(&path)?;
            let found = backend(Command::AuthenticatorImport { payload: payload.to_string(), apply: false })?;
            Ok((payload, found))
        }, |page, result, _, _| {
            page.loading = false;
            match result {
                Ok((payload, found)) => {
                    page.qr = Some(payload);
                    page.preview = Some(found);
                }
                Err(message) => page.error = Some(message.into()),
            }
        });
    }

    fn import_qr(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.importing { return }
        let Some(payload) = self.qr.as_ref().map(|s| s.to_string()) else { return };
        self.importing = true;
        self.error = None;
        cx.notify();
        in_background(self.backend.clone(), window, cx,
            move |backend| backend(Command::AuthenticatorImport { payload, apply: true }),
            |page, result, _, cx| {
                page.importing = false;
                match result {
                    Ok(report) => {
                        page.qr = None;
                        page.preview = None;
                        page.report = Some(report);
                        cx.emit(ImportEvent::Imported);
                    }
                    Err(message) => page.error = Some(message.into()),
                }
            });
    }

    pub(super) fn authenticator(&self, cx: &mut Context<Self>) -> Div {
        let mut card = div().flex().flex_col().gap(px(14.))
            .child(Self::guide_box()
                .child(Self::guide("Transférer mes codes Google Authenticator",
                    "Sur votre téléphone, ouvrez Google Authenticator puis le menu ☰. Choisissez « Transférer des comptes », puis « Exporter des comptes ». Sélectionnez les comptes à transférer."))
                .child(note("Gardez le code LocalVault dans votre autre application. Si votre téléphone autorise les captures, transférez l’image du code QR directement sur cet ordinateur, par exemple avec AirDrop entre appareils Apple. Cette image contient des clés secrètes. Supprimez-la après vérification.")));
        if self.loading { return card.child(note("Lecture du code QR…")) }
        if let Some(report) = &self.report {
            card = card.child(modal_text(format!("Codes ajoutés à Personnel · {}", count(report, "created"))))
                .child(note("Vérifiez les codes avant de quitter Google Authenticator. Si l’export contient plusieurs QR, ouvrez l’image suivante."))
                .child(button("qr-done", "Voir mes éléments", ButtonTone::Primary, false)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ImportEvent::ViewItems))));
        }
        if let Some(found) = &self.preview {
            let entries = found["entries"].as_array().map(Vec::as_slice).unwrap_or_default();
            if count(found, "parts") > 1 {
                card = card.child(note(format!("Code QR {} sur {}", count(found, "part"), count(found, "parts"))));
            }
            card = card.child(modal_text("Nouvelles fiches dans Personnel"))
                .child(note("Aucun code existant ne sera remplacé. Les doublons, les codes LocalVault et les codes à compteur sont ignorés."));
            for entry in entries {
                let title = entry["title"].as_str().unwrap_or_default();
                let user = entry["account"].as_str().unwrap_or_default();
                card = card.child(div().truncate().child(if title == user || user.is_empty() { title.to_owned() } else { format!("{title} · {user}") }));
            }
            if entries.is_empty() { card = card.child(note("Aucun nouveau code compatible dans cette image.")) }
            else {
                card = card.child(button("qr-import", format!("Importer dans Personnel ({})", entries.len()), ButtonTone::Primary, false)
                    .on_click(cx.listener(|page, _, w, cx| page.import_qr(w, cx))));
            }
        }
        card.child(self.dropzone("Choisir ou déposer une image du code QR", "PNG ou JPEG · Lecture sur cet ordinateur", cx))
    }
}

fn modal_text(text: impl Into<SharedString>) -> Div {
    div().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).child(text.into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_a_single_synthetic_qr_and_rejects_junk() {
        let qr = qrcode::QrCode::new(b"localvault-qr-test").unwrap();
        let size = (qr.width() as u32 + 8) * 8;
        let img = ::image::GrayImage::from_fn(size, size, |x, y| {
            let (x, y) = ((x / 8).wrapping_sub(4) as usize, (y / 8).wrapping_sub(4) as usize);
            let black = x < qr.width() && y < qr.width() && qr[(x, y)] == qrcode::Color::Dark;
            ::image::Luma([if black { 0 } else { 255 }])
        });
        let mut buffer = std::io::Cursor::new(Vec::new());
        img.write_to(&mut buffer, ::image::ImageFormat::Png).unwrap();
        assert_eq!(super::decode(buffer.get_ref()).unwrap().as_str(), "localvault-qr-test");
        assert!(super::decode(b"not an image").is_err());
    }
}
