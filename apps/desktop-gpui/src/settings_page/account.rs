//! "Mon compte": the two-factor code of the account, its password and its emergency kit, as the
//! shipped app's account pane does them.

use std::sync::Arc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use vault_desktop_engine::Command;
use zeroize::Zeroizing;

use super::{KitAction, SettingsEvent, SettingsPage, TotpSetup, button, card, logic, note};
use crate::avatar::Avatar;
use crate::settings::AccountType;
use crate::share_ui::{segment, segmented};
use crate::ui::{accent_color, subtle_color, BORDER_ALPHA, ButtonTone, FONT_MONO, secondary_color, neutral_tint, rgba_hex, small_button};

/// The SVG of a QR code as the backend draws it, written at twice its size so it stays sharp on
/// a Retina screen, and the side it is shown at. `None` when the picture names no size.
pub(super) fn sharp_qr(svg: &str) -> Option<(String, f32)> {
    let attribute = |name: &str| {
        let start = svg.find(&format!("{name}=\""))? + name.len() + 2;
        let end = start + svg[start..].find('"')?;
        svg[start..end].parse::<f32>().ok().map(|value| (start, end, value))
    };
    let (width_start, width_end, width) = attribute("width")?;
    let (height_start, height_end, height) = attribute("height")?;
    if width_start > height_start || width <= 0. || height <= 0. {
        return None;
    }
    let mut sharp = String::with_capacity(svg.len() + 8);
    sharp.push_str(&svg[..width_start]);
    sharp.push_str(&(width * 2.).to_string());
    sharp.push_str(&svg[width_end..height_start]);
    sharp.push_str(&(height * 2.).to_string());
    sharp.push_str(&svg[height_end..]);
    Some((sharp, width.min(200.)))
}

/// A card of the account pane: its title, then what it holds, 12 px apart.
fn account_card(title: impl Into<SharedString>) -> Div {
    card()
        .p(px(16.))
        .gap(px(12.))
        .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(title.into()))
}

impl SettingsPage {
    pub(super) fn account_pane(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(account) = self.account.clone() else { return Vec::new() };
        let state = self.account_state();
        let mut blocks = vec![self.account_banner(&account.name, &state.email, cx)];
        if self.profile_type.is_none() {
            blocks.push(self.classify_profile(cx));
        }
        blocks.extend([
            self.totp_card(&account, state.has_totp_guard, cx),
            self.password_card(&account, state.has_totp_guard, cx),
            self.kit_card(&account, state.has_totp_guard, state.has_recovery_code, cx),
        ]);
        blocks
    }

    fn classify_profile(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut options = segmented();
        for (id, kind, label) in [
            ("type-personal", AccountType::Personal, "Personnel"),
            ("type-organization", AccountType::Organization, "Organisation"),
        ] {
            options = options.child(segment(id, label, self.pending_type == Some(kind))
                .cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                    this.pending_type = Some(kind);
                    cx.notify();
                })));
        }
        account_card("Type de compte")
            .child(note("Ce compte a été créé avant le choix du type. Choisissez Organisation pour gérer une équipe. Le partage par coffre reste disponible dans les deux cas. Ce choix est définitif."))
            .child(div().flex().gap(px(12.)).items_center().child(options)
                .when_some(self.pending_type, |row, kind| row.child(
                    button("type-confirm", "Confirmer", ButtonTone::Primary)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let Some(id) = this.account_id() else { return };
                            if this.profile_type.is_some() || this.pending_type != Some(kind) { return }
                            if let Err(message) = kind.classify_legacy(&id) { return this.say(message, cx) }
                            this.pending_type = None;
                            this.profile_type = Some(kind);
                            this.avatar = Avatar::load(&id);
                            cx.emit(SettingsEvent::Saved);
                            cx.notify();
                        })))))
            .into_any_element()
    }

    fn set_avatar(&mut self, style: Avatar, cx: &mut Context<Self>) {
        let Some(account) = &self.account else { return };
        if self.avatar == style { return }
        if style.save(&account.id).is_err() {
            return self.say("Impossible d’enregistrer l’icône du profil.", cx);
        }
        self.avatar = style;
        cx.emit(SettingsEvent::Saved);
        cx.notify();
    }

    fn account_banner(&self, name: &SharedString, email: &str, cx: &mut Context<Self>) -> AnyElement {
        let kind = note(match self.profile_type {
            Some(AccountType::Organization) => "Organisation",
            Some(AccountType::Personal) => "Compte personnel",
            None => "Icône du profil",
        });
        let options = self.avatar.choices().iter().copied().enumerate().map(|(index, style)| {
            div().id(("profile-style", index)).p(px(2.)).rounded(px(11.)).border_2()
                .border_color(if self.avatar == style { rgb(accent_color()) } else { rgba(0) })
                .cursor_pointer().child(style.draw(30.))
                .on_click(cx.listener(move |this, _, _, cx| this.set_avatar(style, cx)))
        });
        card()
            .p(px(14.))
            .gap(px(12.))
            .flex_row()
            .items_center()
            .child(self.avatar.draw(44.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(name.clone()))
                    .child(note(if email.is_empty() { "Aucune adresse e-mail renseignée".to_string() } else { email.to_string() })),
            )
            .child(div().flex_none().flex().flex_col().items_center().gap(px(6.))
                .child(kind)
                .child(div().flex().gap(px(5.)).children(options)))
            .into_any_element()
    }

    fn totp_card(&self, account: &super::OpenAccount, active: bool, cx: &mut Context<Self>) -> AnyElement {
        let badge = div()
            .px(px(9.))
            .py(px(3.))
            .flex_none()
            .rounded_full()
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .map(|badge| {
                if active {
                    badge.bg(rgba_hex(0x34c759, 0.14)).text_color(rgb(0x1f8a3d)).child("Active ✓")
                } else {
                    badge.bg(neutral_tint(0.06)).text_color(rgb(secondary_color())).child("Non activée")
                }
            });
        let mut body = card()
            .p(px(16.))
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().flex_1().min_w_0().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child("Double authentification du compte (2FA)"))
                    .child(badge),
            )
            .child(note("Obligatoire. Un code à 6 chiffres (Google Authenticator, Apple Mots de passe, Authy…) en plus du mot de passe, à la première ouverture du compte sur un nouvel appareil, pour ajouter un appareil, gérer les coffres partagés, changer le mot de passe ou le Kit d'urgence. La double authentification peut changer d'application, elle ne se désactive pas."));
        let Some(setup) = &self.totp_setup else {
            let account_id = account.id.clone();
            let start = if active {
                small_button("totp-start", "Changer d'application 2FA", ButtonTone::Secondary)
            } else {
                small_button("totp-start", "Activer la 2FA du compte LocalVault", ButtonTone::Primary)
            };
            body = body.children(self.error_line("totp")).child(div().flex().child(self.armed(start, true, cx, move |this, window, cx| {
                this.errors.remove("totp");
                let account_id = account_id.clone();
                this.run(
                    "totp-setup",
                    move |engine| engine.run(Command::SetupAccountTotp { account_id: Some(account_id) }),
                    move |this, answer, window, cx| {
                        let made = answer.and_then(|answer| {
                            let secret = answer["secret"].as_str().unwrap_or_default().to_string();
                            let (svg, size) = sharp_qr(answer["qr_svg"].as_str().unwrap_or_default()).ok_or("code QR illisible")?;
                            let qr = Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()));
                            Ok(TotpSetup { secret, qr, size, replacing: active })
                        });
                        match made {
                            Ok(setup) => {
                                this.totp_setup = Some(setup);
                                this.fields.totp_password.update(cx, |field, cx| field.focus(window, cx));
                            }
                            Err(message) => {
                                this.errors.insert("totp", message.into());
                            }
                        }
                    },
                    window,
                    cx,
                );
            })));
            return body.into_any_element();
        };

        let replacing = setup.replacing;
        let secret = setup.secret.clone();
        body = body
            .child(
                div()
                    .flex()
                    .gap(px(16.))
                    .items_start()
                    .child(
                        div()
                            .p(px(8.))
                            .flex_none()
                            .rounded(px(10.))
                            .bg(rgb(0xffffff))
                            .border_1()
                            .border_color(neutral_tint(BORDER_ALPHA))
                            .child(img(setup.qr.clone()).size(px(setup.size)).flex_none()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(note(format!(
                                "1. Scannez ce QR code dans {}, jamais dans LocalVault : ce code protège LocalVault lui-même.",
                                if replacing {
                                    "votre nouvelle application d'authentification"
                                } else {
                                    "Google Authenticator ou une autre application d'authentification"
                                }
                            )))
                            .child(note("2. Vérifiez que vous pourrez retrouver l’entrée LocalVault de cette application si vous perdez votre téléphone. Gardez le kit séparément."))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .px(px(10.))
                                            .py(px(6.))
                                            .rounded(px(7.))
                                            .bg(rgb(subtle_color()))
                                            .font_family(FONT_MONO)
                                            .text_size(px(12.))
                                            .child(setup.secret.clone()),
                                    )
                                    .child(self.armed(small_button("totp-copy", "Copier la clé", ButtonTone::Ghost), true, cx, move |this, window, cx| {
                                        let said = logic::copied_toast("Clé 2FA", &this.values);
                                        this.copy(secret.clone(), said.into(), window, cx);
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .child(self.field("totp-password", Some("Mot de passe actuel"), &self.fields.totp_password, true, false, cx))
                    .when(replacing, |row| {
                        row.child(self.field("totp-current", Some("Code de l'ancienne application"), &self.fields.totp_current, false, true, cx))
                    })
                    .child(self.field(
                        "totp-new",
                        Some(if replacing { "Code de la nouvelle application" } else { "Code de vérification (6 chiffres)" }),
                        &self.fields.totp_new,
                        false,
                        true,
                        cx,
                    )),
            )
            .children(self.error_line("totp"));
        let account = account.clone();
        body.child(
            div()
                .flex()
                .gap(px(8.))
                .child(self.armed(
                    small_button(
                        "totp-confirm",
                        if replacing { "Changer d'application 2FA" } else { "Confirmer et activer la 2FA" },
                        ButtonTone::Primary,
                    ),
                    true,
                    cx,
                    move |this, window, cx| this.confirm_totp(&account, window, cx),
                ))
                .child(small_button("totp-cancel", "Annuler", ButtonTone::Ghost).on_click(cx.listener(|this, _, window, cx| {
                    this.close_totp_setup(window, cx);
                    cx.notify();
                }))),
        )
        .into_any_element()
    }

    fn close_totp_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.totp_setup = None;
        self.errors.remove("totp");
        let fields = [self.fields.totp_password.clone(), self.fields.totp_current.clone(), self.fields.totp_new.clone()];
        self.clear(&[&fields[0], &fields[1], &fields[2]], window, cx);
    }

    /// Links the authenticator app whose code was typed: for the first time, or in place of the
    /// one the account had.
    fn confirm_totp(&mut self, account: &super::OpenAccount, window: &mut Window, cx: &mut Context<Self>) {
        let Some(setup) = &self.totp_setup else { return };
        let (replacing, secret) = (setup.replacing, setup.secret.clone());
        let password = Zeroizing::new(self.text(&self.fields.totp_password, cx));
        let current_code = self.text(&self.fields.totp_current, cx);
        let new_code = self.text(&self.fields.totp_new, cx);
        if let Some(problem) = logic::totp_setup_problem(&password, replacing, &current_code, &new_code) {
            self.errors.insert("totp", problem.into());
            cx.notify();
            return;
        }
        self.errors.remove("totp");
        let (account_id, name) = (account.id.clone(), account.name.clone());
        self.run(
            "totp",
            move |engine| {
                let code = logic::digits(&new_code);
                if replacing {
                    return engine.run(Command::ReplaceAccountTotp {
                        account_id: Some(account_id),
                        current_password: password.to_string(),
                        totp_code: logic::digits(&current_code),
                        secret,
                        code,
                    });
                }
                // Another device may already hold the account's code: fetch it first, never
                // replace it. Offline, enabling goes on; a code this device holds is still kept.
                let _ = engine.run(Command::SyncNow { account_id: Some(account_id.clone()) });
                engine.run(Command::EnableAccountTotp {
                    account_id: Some(account_id),
                    current_password: password.to_string(),
                    secret,
                    code,
                })
            },
            move |this, answer, window, cx| {
                let said = match answer {
                    Ok(_) if replacing => format!("La 2FA de « {name} » utilise maintenant la nouvelle application."),
                    Ok(_) => format!("Double authentification activée pour « {name} »."),
                    // The code arrived from another device while syncing: the account is protected already.
                    Err(message) if !replacing && message.contains("changez d'application 2FA") => {
                        "La double authentification est déjà active sur un autre de vos appareils : elle est maintenant active ici aussi.".to_string()
                    }
                    Err(message) => {
                        this.errors.insert("totp", message.into());
                        return;
                    }
                };
                this.close_totp_setup(window, cx);
                this.say(said, cx);
                this.load(window, cx);
                cx.emit(SettingsEvent::Saved);
            },
            window,
            cx,
        );
    }

    fn password_card(&self, account: &super::OpenAccount, needs_code: bool, cx: &mut Context<Self>) -> AnyElement {
        let (_, _, short) = logic::biometric(&self.status);
        let new = Zeroizing::new(self.text(&self.fields.password_new, cx));
        let confirm = Zeroizing::new(self.text(&self.fields.password_confirm, cx));
        let ready = !self.text(&self.fields.password_current, cx).is_empty()
            && logic::password_change_problem(&new, &confirm, needs_code, &self.text(&self.fields.password_code, cx)).is_none();
        let updating = self.busy == Some("password");
        let account = account.clone();
        account_card(format!("Mot de passe · {}", account.name))
            .child(note(format!(
                "Modifie immédiatement la clé de déverrouillage de ce compte (et met à jour {short} si activé). Son Kit d'urgence reste valide.{}",
                if needs_code { " Un code 2FA du compte LocalVault est requis." } else { "" }
            )))
            .child(self.field("password-current", Some("Mot de passe actuel"), &self.fields.password_current, true, false, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(self.field("password-new", Some("Nouveau mot de passe"), &self.fields.password_new, true, false, cx))
                    .child(strength_meter(&new, &confirm)),
            )
            .child(self.field(
                "password-confirm",
                Some("Confirmer le nouveau mot de passe"),
                &self.fields.password_confirm,
                true,
                false,
                cx,
            ))
            .when(needs_code, |column| {
                column.child(self.field("password-code", Some("Code 2FA du compte LocalVault"), &self.fields.password_code, false, true, cx))
            })
            .children(self.error_line("password"))
            .child(div().flex().child(self.armed(
                button("password-save", if updating { "Mise à jour…" } else { "Mettre à jour le mot de passe" }, ButtonTone::Primary),
                ready,
                cx,
                move |this, window, cx| this.change_password(&account, needs_code, window, cx),
            )))
            .into_any_element()
    }

    fn change_password(&mut self, account: &super::OpenAccount, needs_code: bool, window: &mut Window, cx: &mut Context<Self>) {
        let current = Zeroizing::new(self.text(&self.fields.password_current, cx));
        let new = Zeroizing::new(self.text(&self.fields.password_new, cx));
        let confirm = Zeroizing::new(self.text(&self.fields.password_confirm, cx));
        let code = self.text(&self.fields.password_code, cx);
        if let Some(problem) = logic::password_change_problem(&new, &confirm, needs_code, &code) {
            self.errors.insert("password", problem.into());
            cx.notify();
            return;
        }
        self.errors.remove("password");
        let (account_id, name) = (account.id.clone(), account.name.clone());
        self.run(
            "password",
            move |engine| {
                engine.run(Command::ChangeMasterPassword {
                    account_id: Some(account_id),
                    current_password: current.to_string(),
                    new_password: new.to_string(),
                    totp_code: needs_code.then(|| logic::digits(&code)),
                })
            },
            move |this, answer, window, cx| match answer {
                Ok(_) => {
                    let fields = [
                        this.fields.password_current.clone(),
                        this.fields.password_new.clone(),
                        this.fields.password_confirm.clone(),
                        this.fields.password_code.clone(),
                    ];
                    this.clear(&[&fields[0], &fields[1], &fields[2], &fields[3]], window, cx);
                    this.say(format!("Mot de passe mis à jour pour « {name} »."), cx);
                }
                Err(message) => {
                    this.errors.insert("password", message.into());
                }
            },
            window,
            cx,
        );
    }

    fn kit_card(&self, account: &super::OpenAccount, needs_code: bool, has_key: bool, cx: &mut Context<Self>) -> AnyElement {
        let mut body = account_card(format!("Kit d'urgence PDF · {}", account.name))
            .child(note(if has_key {
                "Clé de récupération 160 bits active pour ce compte. Le document PDF contient son code secret, un QR code et la procédure en cas de vol ou d'oubli."
            } else {
                "Générez le kit avant la sauvegarde. Conservez-le à part et vérifiez que vous pourrez retrouver l’entrée LocalVault de votre authentificateur si vous perdez votre téléphone."
            }))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(
                        small_button(
                            "kit-generate",
                            if has_key {
                                "Régénérer et télécharger le Kit d'urgence (.pdf)"
                            } else {
                                "Générer et télécharger le Kit d'urgence (.pdf)"
                            },
                            ButtonTone::Primary,
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.ask_kit(KitAction::Generate, window, cx))),
                    )
                    .when(has_key, |row| {
                        row.child(
                            small_button("kit-revoke", "Révoquer la clé actuelle", ButtonTone::Danger)
                                .on_click(cx.listener(|this, _, window, cx| this.ask_kit(KitAction::Revoke, window, cx))),
                        )
                    }),
            );
        if let Some(action) = self.kit_action {
            let account = account.clone();
            body = body
                .child(note(match action {
                    KitAction::Generate => "Confirmez votre identité pour générer le Kit d'urgence PDF de ce compte :",
                    KitAction::Revoke => "Confirmez votre identité pour révoquer la clé de récupération de ce compte :",
                }))
                .child(
                    div()
                        .flex()
                        .gap(px(10.))
                        .child(self.field("kit-password", Some("Mot de passe actuel"), &self.fields.kit_password, true, false, cx))
                        .when(needs_code, |row| {
                            row.child(self.field("kit-code", Some("Code 2FA du compte LocalVault"), &self.fields.kit_code, false, true, cx))
                        }),
                )
                .children(self.error_line("kit"))
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(self.armed(
                            match action {
                                KitAction::Generate => small_button("kit-confirm", "Générer et télécharger (.pdf)", ButtonTone::Primary),
                                KitAction::Revoke => small_button("kit-confirm", "Révoquer la clé", ButtonTone::Danger),
                            },
                            true,
                            cx,
                            move |this, window, cx| this.confirm_kit(&account, action, needs_code, window, cx),
                        ))
                        .child(small_button("kit-cancel", "Annuler", ButtonTone::Ghost).on_click(cx.listener(|this, _, window, cx| {
                            this.close_kit(window, cx);
                            cx.notify();
                        }))),
                );
        }
        body.into_any_element()
    }

    fn ask_kit(&mut self, action: KitAction, window: &mut Window, cx: &mut Context<Self>) {
        self.kit_action = Some(action);
        self.errors.remove("kit");
        self.fields.kit_password.update(cx, |field, cx| field.focus(window, cx));
        cx.notify();
    }

    fn close_kit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.kit_action = None;
        self.errors.remove("kit");
        let fields = [self.fields.kit_password.clone(), self.fields.kit_code.clone()];
        self.clear(&[&fields[0], &fields[1]], window, cx);
    }

    /// Makes a new recovery key and saves its emergency kit, or revokes the key, once the
    /// password (and the code, when the account has one) is given.
    fn confirm_kit(&mut self, account: &super::OpenAccount, action: KitAction, needs_code: bool, window: &mut Window, cx: &mut Context<Self>) {
        let password = Zeroizing::new(self.text(&self.fields.kit_password, cx));
        let code = self.text(&self.fields.kit_code, cx);
        if let Some(problem) = logic::kit_problem(&password, needs_code, &code) {
            self.errors.insert("kit", problem.into());
            cx.notify();
            return;
        }
        self.errors.remove("kit");
        let account_id = account.id.clone();
        self.run(
            "kit",
            move |engine| {
                let totp_code = needs_code.then(|| logic::digits(&code));
                match action {
                    KitAction::Generate => {
                        let saved = engine.run(Command::SaveEmergencyKit {
                            account_id, current_password: password.to_string(), totp_code,
                        })?;
                        Ok(saved["path"].as_str().filter(|_| !saved["cancelled"].as_bool().unwrap_or(false)).map(str::to_string))
                    }
                    KitAction::Revoke => engine
                        .run(Command::RevokeRecoveryCode {
                            account_id: Some(account_id),
                            current_password: password.to_string(),
                            totp_code,
                        })
                        .map(|_| None),
                }
            },
            move |this, answer, window, cx| match (action, answer) {
                (KitAction::Generate, Ok(Some(path))) => {
                    this.close_kit(window, cx);
                    this.say(format!("Kit enregistré dans {path}. Gardez-le séparé du coffre. Seules les sauvegardes créées avec cette clé pourront l’utiliser."), cx);
                    this.load(window, cx);
                }
                (KitAction::Generate, Ok(None)) => {
                    this.errors.insert(
                        "kit",
                        "Enregistrement annulé. La clé de récupération reste inchangée.".into(),
                    );
                    this.load(window, cx);
                }
                (KitAction::Revoke, Ok(_)) => {
                    this.close_kit(window, cx);
                    this.say("Clé révoquée. Les anciennes sauvegardes restent accessibles avec leur ancienne clé et le code 2FA correspondant.", cx);
                    this.load(window, cx);
                }
                (_, Err(message)) => {
                    this.errors.insert("kit", message.into());
                }
            },
            window,
            cx,
        );
    }
}

/// `createMasterPasswordStrengthBlock()`: the bar, its level, and the criteria met so far.
fn strength_meter(password: &str, confirm: &str) -> Div {
    let strength = logic::password_strength(password);
    let label = match strength {
        None => "12 caractères min. recommandés".to_string(),
        Some(strength) if logic::is_solid_master_password(password) => format!("{} ✓", strength.label),
        Some(strength) => format!("{} (renforcez-le)", strength.label),
    };
    let matches = !password.is_empty() && password == confirm;
    let chip = |text: &'static str, met: bool| {
        div()
            .px(px(8.))
            .py(px(2.))
            .rounded_full()
            .text_size(px(11.5))
            .map(|chip| {
                if met {
                    chip.bg(rgba_hex(0x34c759, 0.14)).text_color(rgb(0x1f8a3d))
                } else {
                    chip.bg(neutral_tint(0.05)).text_color(rgb(secondary_color()))
                }
            })
            .child(text)
    };
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    div().flex_1().h(px(5.)).rounded_full().bg(neutral_tint(0.08)).flex().when_some(strength, |track, strength| {
                        track.child(div().h_full().rounded_full().w(relative(strength.ratio)).bg(rgb(strength.color)))
                    }),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(rgb(strength.map_or(secondary_color(), |strength| strength.color)))
                        .child(label),
                ),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .children(logic::password_criteria(password).map(|(text, met)| chip(text, met)))
                .child(chip(if matches { "Identique ✓" } else { "Identique" }, matches)),
        )
}

#[cfg(test)]
mod tests {
    use super::sharp_qr;

    #[test]
    fn a_qr_code_is_written_at_twice_its_size_and_shown_at_its_own() {
        let svg = r##"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg" width="232" height="232" viewBox="0 0 232 232"><rect width="232" height="232" fill="#fff"/></svg>"##;
        let (sharp, size) = sharp_qr(svg).unwrap();
        assert!(sharp.contains(r#"width="464" height="464" viewBox="0 0 232 232""#));
        // Only the size of the picture moves: what is drawn inside keeps its own numbers.
        assert!(sharp.contains(r#"<rect width="232" height="232""#));
        assert_eq!(size, 200.);
        assert_eq!(sharp_qr(r#"<svg width="120" height="120"></svg>"#).unwrap().1, 120.);
        assert_eq!(sharp_qr("<svg></svg>"), None);
    }
}
