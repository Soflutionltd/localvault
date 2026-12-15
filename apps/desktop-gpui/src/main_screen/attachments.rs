//! The encrypted files of an entry, as the shipped app's detail shows them: add one, read a
//! small text one, save one to disk, remove one. Each goes through the backend.

use serde_json::Value;
use vault_core::Attachment;
use vault_desktop_engine::Command;

use super::*;

/// A text file read from an entry, shown over the screen.
pub(super) struct AttachmentPreview {
    name: SharedString,
    size: u64,
    text: SharedString,
}

/// `formatAttachmentSize()`: octets, then Ko and Mo with a comma.
pub(super) fn format_size(bytes: u64) -> String {
    const KILO: f64 = 1024.;
    let size = bytes as f64;
    if size < KILO {
        format!("{bytes} o")
    } else if size < KILO * KILO {
        format!("{:.1} Ko", size / KILO).replace('.', ",")
    } else {
        format!("{:.2} Mo", size / (KILO * KILO)).replace('.', ",")
    }
}

/// `isPreviewableAttachment()`: a text file of half a megabyte at most.
pub(super) fn previewable(attachment: &Attachment) -> bool {
    const TEXT_ENDINGS: [&str; 21] = [
        "txt", "md", "json", "env", "pem", "key", "pub", "crt", "cer", "csv", "xml", "yml", "yaml", "toml", "ini",
        "cfg", "conf", "sh", "log", "lic", "license",
    ];
    if attachment.size > 512 * 1024 {
        return false;
    }
    let mime = attachment.mime.to_lowercase();
    if mime.starts_with("text/") || mime == "application/json" || mime == "application/x-pem-file" {
        return true;
    }
    let name = attachment.name.to_lowercase();
    name.rsplit_once('.').is_some_and(|(_, ending)| TEXT_ENDINGS.contains(&ending))
}

impl MainScreen {
    /// Runs one command on a file of an entry, then says what it did and reads the entry again.
    /// `done` turns the backend's answer into the message shown, or `None` when the person
    /// closed the panel.
    fn run_on_attachment(
        &mut self,
        item_id: Uuid,
        command: Command,
        done: impl FnOnce(&Value) -> Option<String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(engine) = self.item_engine(item_id) else {
            return self.show_toast("Les pièces jointes ne sont pas disponibles dans ce coffre.".into(), cx);
        };
        let running = cx.background_spawn(async move { engine.run(command).map(|answer| done(&answer)) });
        cx.spawn(async move |this, cx| {
            let outcome = running.await;
            this.update(cx, |this, cx| match outcome {
                Ok(Some(message)) => {
                    this.notify_item(item_id);
                    this.reload(cx);
                    this.show_toast(message.into(), cx);
                }
                Ok(None) => {}
                Err(message) => this.show_toast(message.into(), cx),
            })
        })
        .detach();
    }

    fn preview_attachment(&mut self, item_id: Uuid, attachment_id: Uuid, cx: &mut Context<Self>) {
        let Some(engine) = self.item_engine(item_id) else {
            return self.show_toast("Les pièces jointes ne sont pas disponibles dans ce coffre.".into(), cx);
        };
        let reading = cx.background_spawn(async move {
            engine.run(Command::PreviewAttachment {
                item_id: item_id.to_string(),
                attachment_id: attachment_id.to_string(),
            })
        });
        cx.spawn(async move |this, cx| {
            let read = reading.await;
            this.update(cx, |this, cx| match read {
                Ok(answer) => {
                    let text = |key: &str| answer[key].as_str().unwrap_or_default().to_string();
                    this.attachment_preview = Some(AttachmentPreview {
                        name: text("name").into(),
                        size: answer["size"].as_u64().unwrap_or_default(),
                        text: text("text").into(),
                    });
                    cx.notify();
                }
                Err(message) => this.show_toast(message.into(), cx),
            })
        })
        .detach();
    }

    /// The card of the entry's files, with what can be done to each.
    pub(super) fn pick_document(&mut self, item_id: Uuid, cx: &mut Context<Self>) {
        self.run_on_attachment(item_id,
            Command::PickAttachment { item_id: item_id.to_string() },
            |answer| (answer["cancelled"] != true).then(|| "Fichier chiffré ajouté à la fiche.".to_string()),
            cx,
        );
    }

    pub(super) fn attachments_card(&self, item: &Item, cx: &mut Context<Self>) -> Div {
        let item_id = item.id;
        let title = if item.attachments.is_empty() {
            "Pièces jointes chiffrées".to_string()
        } else {
            format!("Pièces jointes chiffrées ({})", item.attachments.len())
        };
        let mut head = div().flex().items_center().justify_between().child(row_label(title));
        if !item.deleted {
            head = head.child(small_button("attach", "+ Joindre un fichier", ButtonTone::Ghost).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.pick_document(item_id, cx);
                },
            )));
        }
        let mut card = card_shell().py(px(14.)).px(px(16.)).gap(px(10.)).child(head);
        if item.attachments.is_empty() {
            card = card.child(
                div()
                    .text_size(px(12.5))
                    .line_height(relative(1.5))
                    .text_color(rgb(secondary_color()))
                    .child(
                        "Aucune pièce jointe. Certificats (.p12, .pem), clés privées, licences, fichiers .env ou PDF jusqu'à 25 Mo.",
                    ),
            );
        }
        for (index, attachment) in item.attachments.iter().enumerate() {
            let attachment_id = attachment.id;
            let name = attachment.name.clone();
            let detail = if attachment.mime.is_empty() {
                format_size(attachment.size)
            } else {
                format!("{} · {}", format_size(attachment.size), attachment.mime)
            };
            let mut actions = div().flex().flex_none().items_center().gap(px(6.));
            if previewable(attachment) {
                actions = actions.child(small_button(("attachment-preview", index), "Aperçu", ButtonTone::Ghost).on_click(
                    cx.listener(move |this, _, _, cx| this.preview_attachment(item_id, attachment_id, cx)),
                ));
            }
            let saved_as = name.clone();
            actions = actions.child(small_button(("attachment-save", index), "Enregistrer", ButtonTone::Secondary).on_click(
                cx.listener(move |this, _, _, cx| {
                    let fallback = saved_as.clone();
                    this.run_on_attachment(item_id,
                        Command::SaveAttachment { item_id: item_id.to_string(), attachment_id: attachment_id.to_string() },
                        move |answer| {
                            (answer["cancelled"] != true)
                                .then(|| format!("Fichier enregistré : {}", answer["name"].as_str().unwrap_or(&fallback)))
                        },
                        cx,
                    );
                }),
            ));
            if !item.deleted {
                let removed = name.clone();
                actions = actions.child(
                    small_button(("attachment-remove", index), "Supprimer", ButtonTone::Ghost).text_color(rgb(danger_color())).on_click(
                        cx.listener(move |this, _, _, cx| {
                            let removed = removed.clone();
                            this.run_on_attachment(item_id,
                                Command::RemoveAttachment {
                                    item_id: item_id.to_string(),
                                    attachment_id: attachment_id.to_string(),
                                },
                                move |_| Some(format!("Pièce jointe « {removed} » supprimée.")),
                                cx,
                            );
                        }),
                    ),
                );
            }
            if matches!(Template::of(item), Template::Document | Template::Media) {
                card = card.child(
                    div().flex().flex_col().items_center().gap(px(8.)).py(px(12.))
                        .child(Template::of(item).art(42.))
                        .child(div().max_w_full().truncate().font_weight(FontWeight::SEMIBOLD).child(name))
                        .child(div().text_size(px(12.)).text_color(rgb(secondary_color())).child(detail))
                        .child(actions.flex_wrap().justify_center()),
                );
                continue;
            }
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(div().truncate().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(rgb(ink_color())).child(name))
                            .child(div().truncate().text_size(px(12.)).text_color(rgb(secondary_color())).child(detail)),
                    )
                    .child(actions),
            );
        }
        card
    }

    /// `openAttachmentPreviewModal()`: the text of the file, a button to copy it, one to close.
    pub(super) fn attachment_preview_layer(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let preview = self.attachment_preview.as_ref()?;
        let text = preview.text.clone();
        Some(
            div()
                .id("attachment-preview")
                .absolute()
                .inset_0()
                .occlude()
                .bg(crate::ui::rgba_hex(0, 0.36))
                .flex()
                .items_center()
                .justify_center()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.attachment_preview = None;
                    cx.notify();
                }))
                .child(
                    div()
                        .id("attachment-preview-card")
                        .w_full()
                        .max_w(px(640.))
                        .max_h(px(560.))
                        .mx(px(24.))
                        .p(px(20.))
                        .flex()
                        .flex_col()
                        .gap(px(14.))
                        .rounded(px(14.))
                        .bg(rgb(surface_color()))
                        .shadow(popover_shadow())
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(12.))
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(16.))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(ink_color()))
                                        .child(if preview.name.is_empty() {
                                            SharedString::from("Aperçu de la pièce jointe")
                                        } else {
                                            preview.name.clone()
                                        }),
                                )
                                .child(div().flex_none().text_size(px(12.5)).text_color(rgb(secondary_color())).child(format_size(preview.size))),
                        )
                        .child(
                            div()
                                .id("attachment-preview-text")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .p(px(12.))
                                .rounded(px(10.))
                                .bg(rgb(subtle_color()))
                                .font_family(FONT_MONO)
                                .text_size(px(12.))
                                .line_height(relative(1.5))
                                .text_color(rgb(ink_color()))
                                .child(preview.text.clone()),
                        )
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap(px(8.))
                                .child(small_button("attachment-preview-copy", "Copier le contenu", ButtonTone::Primary).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                                        this.show_toast("Contenu de la pièce jointe copié.".into(), cx);
                                    }),
                                ))
                                .child(small_button("attachment-preview-close", "Fermer", ButtonTone::Secondary).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.attachment_preview = None;
                                        cx.notify();
                                    }),
                                )),
                        ),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{format_size, previewable};
    use vault_core::Attachment;

    #[test]
    fn a_size_reads_in_octets_then_with_a_comma() {
        assert_eq!(format_size(0), "0 o");
        assert_eq!(format_size(1023), "1023 o");
        assert_eq!(format_size(1536), "1,5 Ko");
        assert_eq!(format_size(3 * 1024 * 1024 + 512 * 1024), "3,50 Mo");
    }

    #[test]
    fn only_a_small_text_file_can_be_read_in_the_window() {
        let file = |name: &str, mime: &str, bytes: usize| {
            Attachment::from_bytes(name, (!mime.is_empty()).then(|| mime.to_string()), &vec![b'a'; bytes]).unwrap()
        };
        assert!(previewable(&file("notes.txt", "", 10)));
        assert!(previewable(&file("sans-extension", "text/plain", 10)));
        assert!(previewable(&file("cle.PEM", "application/octet-stream", 10)));
        assert!(!previewable(&file("contrat.pdf", "application/pdf", 10)));
        assert!(!previewable(&file("journal.log", "text/plain", 512 * 1024 + 1)));
    }
}
