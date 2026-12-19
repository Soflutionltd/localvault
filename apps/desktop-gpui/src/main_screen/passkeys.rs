//! The passkeys of an entry, as the shipped app's detail shows them: one violet row per key,
//! with the day it was made, and a way to remove it that asks first.

use vault_core::Passkey;
use vault_desktop_engine::Command;

use super::*;
use crate::language::tr;

pub(super) const VIOLET: u32 = 0x6852d6;

const MONTH_NAMES: [&str; 12] = [
    "janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre", "novembre",
    "décembre",
];

/// `formatPasskeyCreatedLabel()`: "créée le 3 mars 2026", in this computer's time zone. Old
/// keys carry no date, and some carry milliseconds.
pub(super) fn created_label(created_at_unix: Option<u64>) -> String {
    const UNDATED: &str = "Clé d'accès enregistrée";
    match passkey_timestamp(created_at_unix) {
        Some(date) => format!("créée le {} {} {}", date.day(), MONTH_NAMES[date.month0() as usize], date.year()),
        None => UNDATED.to_string(),
    }
}

fn passkey_timestamp(created_at_unix: Option<u64>) -> Option<chrono::DateTime<Local>> {
    let stamp = created_at_unix.filter(|&stamp| stamp > 0)?;
    let milliseconds = if stamp > 100_000_000_000 { stamp } else { stamp.saturating_mul(1000) };
    i64::try_from(milliseconds).ok().and_then(|ms| Local.timestamp_millis_opt(ms).single())
}

// Older imports copied the login timestamp to undated passkeys. Do not present an
// exact match with an import marker as a verified creation date.
fn matches_import_tag(date: chrono::DateTime<Local>, tags: &[String]) -> bool {
    tags.iter().filter_map(|tag| tag.trim().strip_prefix("Imported ")).any(|marker| {
        let local = date.naive_local();
        let utc = date.naive_utc();
        [local, utc].into_iter().any(|time| {
            let suffix = time.format("%-d %Y %H:%M:%S").to_string();
            marker == format!("{} {suffix}", MONTH_NAMES[time.month0() as usize])
                || marker == format!("{} {suffix}", time.format("%B"))
        })
    })
}

pub(crate) fn passkey_date(stamp: Option<u64>, tags: &[String]) -> String {
    let Some(date) = passkey_timestamp(stamp).filter(|date| !matches_import_tag(*date, tags)) else {
        return tr("Saved in LocalVault").into();
    };
    if crate::language::code() == "fr" {
        format!("{} · {}", created_label(stamp), date.format("%H:%M"))
    } else {
        format!("{} · {}", tr("Created"), date.format("%Y-%m-%d %H:%M"))
    }
}

pub(super) fn passkey_identity(passkey: &Passkey) -> String {
    let account = if passkey.user_name.trim().is_empty() { &passkey.user_display_name } else { &passkey.user_name };
    [passkey.rp_id.trim(), account.trim()].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ")
}

impl MainScreen {
    fn remove_passkey(&mut self, item_id: Uuid, credential_id: String, cx: &mut Context<Self>) {
        self.passkey_to_remove = None;
        let Some(engine) = self.item_engine(item_id) else {
            return self.show_toast(tr("Passkeys cannot be removed from this vault.").into(), cx);
        };
        let removing = cx.background_spawn(async move {
            engine.run(Command::RemovePasskey { item_id: item_id.to_string(), credential_id })
        });
        cx.spawn(async move |this, cx| {
            let removed = removing.await;
            this.update(cx, |this, cx| match removed {
                Ok(_) => {
                    this.notify_item(item_id);
                    this.reload(cx);
                    this.show_toast(tr("Passkey removed").into(), cx);
                }
                Err(_) => this.show_toast(tr("Could not remove the passkey.").into(), cx),
            })
        })
        .detach();
    }

    /// `.passkey-row`: the key and its date, and at the right the bin then the glyph. The bin
    /// turns the row into a question before anything is removed.
    pub(super) fn passkey_row(&self, item: &Item, index: usize, passkey: &Passkey, cx: &mut Context<Self>) -> Div {
        let item_id = item.id;
        let credential_id = passkey.credential_id.clone();
        let can_remove = !item.deleted && !item.archived && !credential_id.is_empty()
            && self.vaults.iter().any(|vault| vault.id == item.vault_id && vault.writable);
        let asking = can_remove && self.passkey_to_remove.as_deref() == Some(credential_id.as_str());
        let mut right = div().flex_none().flex().items_center().gap(px(6.));
        if asking {
            let confirmed = credential_id.clone();
            right = right
                .child(
                    small_button(("passkey-remove", index), tr("Remove"), ButtonTone::Danger)
                        .on_click(cx.listener(move |this, _, _, cx| this.remove_passkey(item_id, confirmed.clone(), cx))),
                )
                .child(small_button(("passkey-keep", index), tr("Cancel"), ButtonTone::Secondary).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.passkey_to_remove = None;
                        cx.notify();
                    },
                )));
        } else if can_remove {
            let asked = credential_id.clone();
            right = right.child(icon_button(("passkey-bin", index), paths::TRASH, 14., secondary_color()).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.passkey_to_remove = Some(asked.clone());
                    cx.notify();
                },
            )));
        }
        let identity = passkey_identity(passkey);
        div()
            .py(px(13.))
            .px(px(16.))
            .gap(px(14.))
            .flex()
            .items_center()
            .justify_between()
            .bg(linear_gradient(90., linear_color_stop(rgba_hex(VIOLET, 0.03), 0.), linear_color_stop(rgba_hex(VIOLET, 0.12), 1.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(VIOLET))
                            .child(if asking { tr("Remove this passkey?") } else { tr("Passkey") }),
                    )
                    .when(!identity.is_empty(), |column| column.child(div().truncate().text_size(px(13.5)).child(identity)))
                    .child(div().truncate().text_size(px(12.)).text_color(rgb(secondary_color())).child(passkey_date(passkey.created_at_unix, &item.tags))),
            )
            .child(right.child(crate::ui::passkey_glyph(21., 0x5b46c4)))
    }
}

#[cfg(test)]
mod tests {
    use super::{created_label, passkey_identity};
    use vault_core::Passkey;
    use chrono::{Local, TimeZone};

    #[test]
    fn only_display_metadata_identifies_a_passkey() {
        let mut key = Passkey {
            credential_id: "credential".into(), rp_id: "monapp.example".into(), rp_name: "MonApp".into(),
            user_name: "member@example.org".into(), user_display_name: "Member".into(), user_handle_b64: "handle".into(),
            private_key_pkcs8_b64: "excluded".to_owned().into(), created_at_unix: None, sign_count: 0,
        };
        assert_eq!(passkey_identity(&key), "monapp.example · member@example.org");
        key.user_name.clear();
        assert_eq!(passkey_identity(&key), "monapp.example · Member");
        key.rp_id.clear();
        assert_eq!(passkey_identity(&key), "Member");
        key.user_display_name.clear();
        assert!(passkey_identity(&key).is_empty());
    }

    #[test]
    fn legacy_import_markers_are_not_passkey_creation_dates() {
        let stamp = Local.with_ymd_and_hms(2026, 2, 22, 19, 25, 19).single().unwrap().timestamp() as u64;
        let tags = ["Imported février 22 2026 19:25:19".to_string()];
        let undated = super::passkey_date(None, &[]);
        assert_eq!(super::passkey_date(Some(stamp), &tags), undated);
        assert_eq!(super::passkey_date(Some(stamp * 1000), &tags), undated);
        assert_ne!(super::passkey_date(Some(stamp + 1), &tags), undated);
        assert_ne!(super::passkey_date(Some(stamp), &[]), undated);
    }

    #[test]
    fn a_passkey_says_the_day_it_was_made_or_only_that_it_exists() {
        assert_eq!(created_label(None), "Clé d'accès enregistrée");
        assert_eq!(created_label(Some(0)), "Clé d'accès enregistrée");
        let noon = Local.with_ymd_and_hms(2026, 3, 3, 12, 0, 0).single().unwrap().timestamp();
        let seconds = u64::try_from(noon).unwrap();
        assert_eq!(created_label(Some(seconds)), "créée le 3 mars 2026");
        assert_eq!(created_label(Some(seconds * 1000)), "créée le 3 mars 2026", "milliseconds read the same");
    }
}
