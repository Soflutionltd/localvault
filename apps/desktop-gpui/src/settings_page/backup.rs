//! "Sauvegarde" and "Avancé": the backup folder of the open account and its snapshots, the export
//! of the data, and where the vault lives on this computer.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use vault_desktop_engine::Command;
use zeroize::Zeroizing;

use super::logic::{self, ExportFormat};
use super::{Pane, SettingsPage, button, card, code_block, divider, heading, note};
use crate::ui::{accent_color, surface_color, BORDER_ALPHA, ButtonTone, danger_color, FONT_MONO, secondary_color, neutral_tint, icon, paths, rgba_hex, small_button};

const SUCCESS: u32 = 0x1e8e5a;
const WARNING: u32 = 0xd97706;

/// What an export step is asked to write.
enum Export {
    /// The assistant: the person chooses where the file goes.
    Chosen(ExportFormat),
    /// The quick one of the advanced pane: an encrypted backup in the backups folder.
    Quick,
}

impl SettingsPage {
    pub(super) fn backup_pane(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(account) = self.account.clone() else { return Vec::new() };
        let folder = self.account_state().sync_folder;
        let mut blocks = vec![self.backup_banner()];
        if self.backup.as_ref().is_some_and(|result| result.as_ref().is_ok_and(|info| {
            info["has_recovery_code"] != true || info["has_totp_guard"] != true
        })) {
            blocks.push(self.armed(
                small_button("backup-prepare-account", "Préparer la récupération dans Mon compte", ButtonTone::Secondary),
                true, cx, |this, _, cx| this.show(Pane::Account, cx),
            ).into_any_element());
        }

        blocks.push(heading("Stockage personnel chiffré (iCloud, Google Drive, Dropbox, NAS, clé USB)").into_any_element());
        blocks.push(
            note("Choisissez un dossier réservé à ce compte. Gardez le kit d’urgence ailleurs. Mettez tous vos appareils à jour pour lire les nouveaux fichiers de synchronisation chiffrés. Les anciens fichiers restent inchangés.")
                .into_any_element(),
        );
        let mut places = div().flex().flex_wrap().gap(px(8.));
        for (index, cloud) in logic::cloud_folders(&self.cloud, &folder).into_iter().enumerate() {
            let label = cloud.label.clone();
            let initial = if cloud.current { folder.clone() } else { cloud.root.clone() };
            places = places.child(self.armed(
                button(
                    ("backup-cloud", index),
                    if cloud.current { format!("✓ {label}…") } else { format!("{label}…") },
                    if cloud.current { ButtonTone::Primary } else { ButtonTone::Secondary },
                ),
                true,
                cx,
                move |this, window, cx| {
                    this.choose_backup_folder(Some(initial.clone()), Some(format!("Choisir un dossier sur {label}")), window, cx);
                },
            ));
        }
        let current = folder.clone();
        places = places.child(self.armed(
            small_button("backup-pick", "Choisir un dossier / clé USB…", ButtonTone::Secondary),
            true,
            cx,
            move |this, window, cx| {
                let initial = Some(current.clone()).filter(|folder| !folder.is_empty());
                this.choose_backup_folder(initial, None, window, cx);
            },
        ));
        if !folder.is_empty() {
            let writing = self.busy == Some("backup-now");
            let account_id = account.id.clone();
            places = places.child(self.armed(
                button("backup-now", if writing { "Sauvegarde…" } else { "Sauvegarder maintenant" }, ButtonTone::Primary),
                true,
                cx,
                move |this, window, cx| {
                    let account_id = account_id.clone();
                    this.run(
                        "backup-now",
                        move |engine| engine.run(Command::RunAutoBackup { account_id: Some(account_id) }),
                        |this, answer, window, cx| match answer {
                            Ok(answer) => {
                                this.say(format!("Snapshot écrit : {}", answer["entry"]["filename"].as_str().unwrap_or(".lvbk")), cx);
                                this.load(window, cx);
                            }
                            Err(message) => this.problem = Some(message.into()),
                        },
                        window,
                        cx,
                    );
                },
            ));
            let account_id = account.id.clone();
            places = places.child(self.armed(small_button("backup-off", "Désactiver", ButtonTone::Secondary), true, cx, move |this, window, cx| {
                let account_id = account_id.clone();
                this.run(
                    "backup-folder",
                    move |engine| engine.run(Command::SetSyncFolder { path: String::new(), account_id: Some(account_id) }),
                    |this, answer, window, cx| match answer {
                        Ok(_) => {
                            this.say("Dossier de sauvegarde désactivé pour ce compte.", cx);
                            this.load(window, cx);
                        }
                        Err(message) => this.problem = Some(message.into()),
                    },
                    window,
                    cx,
                );
            }));
        }
        let snapshots = match &self.backup {
            Some(Ok(info)) => logic::snapshot_rows(info, &chrono::Local),
            _ => Vec::new(),
        };
        let mut storage = card()
            .child(
                div()
                    .p(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .px(px(10.))
                            .py(px(7.))
                            .rounded(px(8.))
                            .bg(rgb(surface_color()))
                            .border_1()
                            .font_family(FONT_MONO)
                            .text_size(px(11.5))
                            .map(|status| {
                                if folder.is_empty() {
                                    status
                                        .border_color(neutral_tint(BORDER_ALPHA))
                                        .text_color(rgb(secondary_color()))
                                        .child("Aucun dossier configuré pour ce compte (aucune copie hors appareil).")
                                } else {
                                    status.border_color(rgba_hex(SUCCESS, 0.3)).text_color(rgb(SUCCESS)).child(format!("Dossier actif : {folder}"))
                                }
                            }),
                    )
                    .child(places),
            )
            .child(divider())
            .child(self.toggle_row(
                "auto_backup_enabled",
                "Sauvegarder automatiquement après chaque modification",
                "Conserve les cinq dernières sauvegardes chiffrées au format .lvbk.",
                cx,
            ))
            .child(divider());
        if snapshots.is_empty() {
            storage = storage.child(div().px(px(16.)).py(px(12.)).child(note(if folder.is_empty() {
                crate::language::tr("Automatic backups stay on this computer until you choose a folder.")
            } else {
                "Aucun snapshot .lvbk écrit pour l'instant. Cliquez « Sauvegarder maintenant »."
            })));
        } else {
            storage = storage.child(div().px(px(16.)).py(px(10.)).flex().flex_col().gap(px(8.)).children(snapshots.into_iter().map(
                |(name, detail)| {
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .child(div().font_family(FONT_MONO).text_size(px(12.5)).child(name))
                        .child(note(detail))
                },
            )));
        }
        blocks.push(storage.into_any_element());

        blocks.push(heading("Exporter les données").into_any_element());
        blocks.push(self.export_card(cx));
        blocks
    }

    /// Whether a copy of the vault exists outside this computer.
    fn backup_banner(&self) -> AnyElement {
        let banner = div().flex_none().px(px(14.)).py(px(12.)).rounded(px(10.)).border_1().flex().flex_col().gap(px(4.));
        match &self.backup {
            None => banner
                .bg(rgb(crate::ui::subtle_color()))
                .border_color(neutral_tint(BORDER_ALPHA))
                .child(note("Vérification de votre protection anti-vol…")),
            Some(Err(message)) => banner
                .bg(rgb(crate::ui::subtle_color()))
                .border_color(neutral_tint(BORDER_ALPHA))
                .child(div().text_size(px(12.5)).text_color(rgb(danger_color())).child(message.clone())),
            Some(Ok(info)) => {
                let (protected, title, line) = logic::backup_banner(info);
                let configured = info["sync_folder_path"].as_str().is_some_and(|p| !p.is_empty());
                let confirmed = protected && info["remote_confirmed"] == true;
                let (tint, title, line) = if info["has_totp_guard"] != true || info["has_recovery_code"] != true {
                    (WARNING, "Récupération sur un nouvel ordinateur à préparer",
                        "Dans Mon compte, activez la double authentification et générez le kit d’urgence si nécessaire. Ensuite, créez une nouvelle sauvegarde.".to_owned())
                } else if confirmed {
                    (SUCCESS, title, format!("Copie reçue par un proche gardien. {line}"))
                } else if configured {
                    let detail = if info["auto_backup_enabled"] != true {
                        "La sauvegarde automatique est désactivée."
                    } else if info["local_snapshot"] == true {
                        "Fichier enregistré dans le dossier. Vérifiez le transfert dans votre Drive ou sur votre support externe."
                    } else {
                        "Aucune sauvegarde disponible dans ce dossier. Vérifiez le support et sauvegardez maintenant."
                    };
                    (WARNING, "Sauvegarde externe à vérifier", detail.to_owned())
                } else {
                    (danger_color(), "Aucune sauvegarde externe confirmée", "Choisissez un dossier ou un proche gardien pour retrouver vos données en cas de perte.".to_owned())
                };
                banner
                    .bg(rgba_hex(tint, 0.12))
                    .border_color(rgba_hex(tint, 0.38))
                    .child(div().font_weight(FontWeight::SEMIBOLD).text_color(rgb(tint)).child(title))
                    .child(note(line))
            }
        }
        .into_any_element()
    }

    /// Asks for a folder, makes it the backup folder of the open account and writes a first
    /// snapshot there.
    fn choose_backup_folder(
        &mut self,
        initial_dir: Option<String>,
        title: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(account_id) = self.account_id() else { return };
        self.run(
            "backup-folder",
            move |engine| {
                let picked = engine.run(Command::PickSyncFolder { initial_dir, title })?;
                let Some(path) = picked["path"].as_str().filter(|path| !path.is_empty()) else { return Ok(None) };
                engine.run(Command::SetSyncFolder { path: path.to_string(), account_id: Some(account_id.clone()) })?;
                engine.run(Command::RunAutoBackup { account_id: Some(account_id) })
                    .map_err(|error| format!("Dossier choisi, mais la première sauvegarde a échoué. {error}"))?;
                Ok(Some(path.to_owned()))
            },
            move |this, answer, window, cx| match answer {
                Ok(Some(path)) => {
                    this.say(format!("Première sauvegarde chiffrée enregistrée dans « {path} ». Vérifiez la synchronisation."), cx);
                    this.load(window, cx);
                }
                Ok(None) => {}
                Err(message) => this.problem = Some(message.into()),
            },
            window,
            cx,
        );
    }

    /// `openExportModal()`: the choice of a file, then where it was written.
    fn export_card(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.busy == Some("export") {
            return card()
                .p(px(20.))
                .gap(px(6.))
                .items_center()
                .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child("Exportation des données…"))
                .child(note(match self.export_format {
                    ExportFormat::Lvbk => "Chiffrement et écriture de votre sauvegarde locale en cours.",
                    ExportFormat::Cxf => "Préparation du fichier FIDO CXF (mots de passe, 2FA et clés d'accès) en cours.",
                    ExportFormat::Csv => "Préparation du fichier CSV local en cours.",
                }))
                .into_any_element();
        }
        if let Some(done) = &self.exported {
            let path = done.path.clone();
            return card()
                .p(px(20.))
                .gap(px(10.))
                .items_center()
                .child(
                    div()
                        .size(px(40.))
                        .rounded_full()
                        .bg(rgba_hex(0x34c759, 0.16))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(paths::CHECK, 22., 0x1f8a3d)),
                )
                .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child("Exportation finie"))
                .child(note(done.summary.clone()))
                .when(!done.path.is_empty(), |column| {
                    column.child(
                        div()
                            .max_w_full()
                            .px(px(10.))
                            .py(px(6.))
                            .rounded(px(8.))
                            .bg(rgb(crate::ui::subtle_color()))
                            .font_family(FONT_MONO)
                            .text_size(px(11.5))
                            .child(done.path.clone()),
                    )
                })
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .when(!done.path.is_empty(), |row| {
                            row.child(self.armed(small_button("export-reveal", "Afficher le fichier", ButtonTone::Secondary), true, cx, move |this, window, cx| {
                                let path = path.clone();
                                this.run(
                                    "reveal",
                                    move |engine| engine.run(Command::RevealInFinder { path }),
                                    |this, answer, _, _| {
                                        if let Err(message) = answer {
                                            this.problem = Some(message.into());
                                        }
                                    },
                                    window,
                                    cx,
                                );
                            }))
                        })
                        .child(small_button("export-ok", "OK", ButtonTone::Primary).on_click(cx.listener(|this, _, _, cx| {
                            this.exported = None;
                            cx.notify();
                        }))),
                )
                .into_any_element();
        }

        let format = self.export_format;
        let mut body = card().p(px(16.)).gap(px(10.)).children(ExportFormat::ALL.into_iter().enumerate().map(|(index, option)| {
            let chosen = option == format;
            div()
                .id(("export-format", index))
                .p(px(12.))
                .gap(px(10.))
                .rounded(px(10.))
                .border_1()
                .flex()
                .items_start()
                .map(|row| if chosen { row.border_color(rgb(accent_color())).bg(rgba_hex(accent_color(), 0.06)) } else { row.border_color(neutral_tint(BORDER_ALPHA)) })
                .child(
                    div()
                        .mt(px(2.))
                        .size(px(16.))
                        .flex_none()
                        .rounded_full()
                        .border_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .map(|dot| {
                            if chosen {
                                dot.border_color(rgb(accent_color())).child(div().size(px(8.)).rounded_full().bg(rgb(accent_color())))
                            } else {
                                dot.border_color(neutral_tint(0.28))
                            }
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(div().font_weight(FontWeight::MEDIUM).child(option.title()))
                        .child(note(option.description())),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.export_format = option;
                    this.errors.remove("export");
                    cx.notify();
                }))
        }));
        body = match format.warning() {
            None => body.child(self.field("export-passphrase", None, &self.fields.export_passphrase, true, false, cx)),
            Some(warning) => body.child(
                div()
                    .px(px(12.))
                    .py(px(10.))
                    .rounded(px(10.))
                    .bg(rgba_hex(0xff9500, 0.12))
                    .border_1()
                    .border_color(rgba_hex(0xff9500, 0.35))
                    .text_size(px(12.5))
                    .child(warning),
            ),
        };
        body.children(self.error_line("export"))
            .child(div().flex().child(self.armed(small_button("export-start", format.button(), ButtonTone::Primary), true, cx, move |this, window, cx| {
                this.export(Export::Chosen(format), window, cx);
            })))
            .into_any_element()
    }

    fn export(&mut self, export: Export, window: &mut Window, cx: &mut Context<Self>) {
        let Some(account_id) = self.account_id() else { return };
        let (form, field) = match export {
            Export::Chosen(_) => ("export", self.fields.export_passphrase.clone()),
            Export::Quick => ("quick", self.fields.quick_passphrase.clone()),
        };
        let format = match export {
            Export::Chosen(format) => format,
            Export::Quick => ExportFormat::Lvbk,
        };
        let passphrase = Zeroizing::new(self.text(&field, cx));
        if format == ExportFormat::Lvbk && passphrase.chars().count() < 8 {
            self.errors.insert(form, "La phrase secrète de sauvegarde doit faire au moins 8 caractères.".into());
            cx.notify();
            return;
        }
        self.errors.remove(form);
        let quick = matches!(export, Export::Quick);
        self.run(
            form,
            move |engine| {
                let account_id = Some(account_id);
                engine.run(match format {
                    ExportFormat::Lvbk => Command::ExportBackup { account_id, passphrase: passphrase.to_string(), choose_path: !quick },
                    ExportFormat::Cxf => Command::ExportCxf { account_id, vault_id: None },
                    ExportFormat::Csv => Command::ExportCsv { account_id, vault_id: None },
                })
            },
            move |this, answer, window, cx| {
                let written = match answer {
                    Ok(answer) => logic::exported(format, &answer),
                    Err(message) => {
                        this.errors.insert(form, message.into());
                        return;
                    }
                };
                // A panel closed without a file leaves the form as it was.
                let Some(written) = written else { return };
                if format == ExportFormat::Lvbk {
                    this.clear(&[&field], window, cx);
                }
                if quick {
                    this.say(format!("Sauvegarde écrite : {}", written.path), cx);
                } else {
                    this.exported = Some(written);
                }
            },
            window,
            cx,
        );
    }

    /// What the advanced pane holds under its switch: the quick encrypted backup and the place
    /// of the vault on this computer.
    pub(super) fn advanced_blocks(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut blocks = Vec::new();
        if self.account.is_some() {
            blocks.push(heading("Sauvegarde chiffrée").into_any_element());
            blocks.push(note("Exporte un fichier .lvbk chiffré avec Argon2id + XChaCha20-Poly1305 dans ~/.localvault/backups/.").into_any_element());
            blocks.push(
                card()
                    .p(px(16.))
                    .gap(px(10.))
                    .child(self.field("quick-passphrase", None, &self.fields.quick_passphrase, true, false, cx))
                    .children(self.error_line("quick"))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(8.))
                            .child(self.armed(
                                small_button("quick-export", "Exporter une sauvegarde chiffrée", ButtonTone::Primary),
                                true,
                                cx,
                                |this, window, cx| this.export(Export::Quick, window, cx),
                            ))
                            .child(
                                small_button("export-assistant", "Assistant d'exportation (.lvbk / .csv)…", ButtonTone::Secondary)
                                    .on_click(cx.listener(|this, _, _, cx| this.show(Pane::Backup, cx))),
                            ),
                    )
                    .into_any_element(),
            );
        }
        blocks.push(heading("Base locale").into_any_element());
        blocks.push(
            card()
                .p(px(16.))
                .gap(px(10.))
                .child(code_block(self.vault_path()))
                .child(div().flex().child(self.armed(
                    small_button("data-folder", "Ouvrir le dossier des données", ButtonTone::Secondary),
                    true,
                    cx,
                    |this, window, cx| {
                        this.run(
                            "data-folder",
                            |engine| engine.run(Command::OpenDataFolder),
                            |this, answer, _, _| {
                                if let Err(message) = answer {
                                    this.problem = Some(message.into());
                                }
                            },
                            window,
                            cx,
                        );
                    },
                )))
                .into_any_element(),
        );
        blocks
    }

    /// Where the vault of the open account is on this computer, as the backend tells it.
    fn vault_path(&self) -> String {
        let of_account = self.account.as_ref().and_then(|account| {
            self.status["accounts"].as_array()?.iter().find(|listed| listed["id"] == account.id.as_str())?["path"].as_str()
        });
        of_account.or_else(|| self.status["path"].as_str()).filter(|path| !path.is_empty()).unwrap_or("~/.localvault/vault.db").to_string()
    }
}
