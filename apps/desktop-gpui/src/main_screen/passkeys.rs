//! The passkeys of an entry, as the shipped app's detail shows them: one violet row per key,
//! with the day it was made, and a way to remove it that asks first.

use vault_core::Passkey;
use vault_desktop_engine::Command;

use super::*;

const VIOLET: u32 = 0x6852d6;

const MONTH_NAMES: [&str; 12] = [
    "janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre", "novembre",
    "décembre",
];

/// `formatPasskeyCreatedLabel()`: "créé le 3 mars 2026", in this computer's time zone. Old
/// keys carry no date, and some carry milliseconds.
pub(super) fn created_label(created_at_unix: Option<u64>) -> String {
    const UNDATED: &str = "Clé d'accès enregistrée";
    let Some(stamp) = created_at_unix.filter(|&stamp| stamp > 0) else {
        return UNDATED.to_string();
    };
    let milliseconds = if stamp > 100_000_000_000 { stamp } else { stamp.saturating_mul(1000) };
    let date = i64::try_from(milliseconds).ok().and_then(|ms| Local.timestamp_millis_opt(ms).single());
    match date {
        Some(date) => format!("créé le {} {} {}", date.day(), MONTH_NAMES[date.month0() as usize], date.year()),
        None => UNDATED.to_string(),
    }
}

impl MainScreen {
    fn remove_passkey(&mut self, item_id: Uuid, credential_id: String, cx: &mut Context<Self>) {
        self.passkey_to_remove = None;
        let Some(engine) = self.item_engine(item_id) else {
            return self.show_toast("Les clés d'accès ne se retirent pas dans ce coffre.".into(), cx);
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
                    this.show_toast("Passkey supprimée.".into(), cx);
                }
                Err(message) => this.show_toast(message.into(), cx),
            })
        })
        .detach();
    }

    /// `.passkey-row`: the key and its date, and at the right the bin then the glyph. The bin
    /// turns the row into a question before anything is removed.
    pub(super) fn passkey_row(&self, item: &Item, index: usize, passkey: &Passkey, cx: &mut Context<Self>) -> Div {
        let item_id = item.id;
        let credential_id = passkey.credential_id.clone();
        let asking = self.passkey_to_remove.as_deref() == Some(credential_id.as_str());
        let can_remove = !item.deleted && !item.archived && !credential_id.is_empty();
        let mut right = div().flex_none().flex().items_center().gap(px(6.));
        if asking {
            let confirmed = credential_id.clone();
            right = right
                .child(
                    small_button(("passkey-remove", index), "Supprimer", ButtonTone::Danger)
                        .on_click(cx.listener(move |this, _, _, cx| this.remove_passkey(item_id, confirmed.clone(), cx))),
                )
                .child(small_button(("passkey-keep", index), "Annuler", ButtonTone::Secondary).on_click(cx.listener(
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
        let detail = if asking {
            if passkey.rp_id.is_empty() {
                "La clé d'accès sera retirée de cette fiche.".to_string()
            } else {
                format!("La clé d'accès pour {} sera retirée de cette fiche.", passkey.rp_id)
            }
        } else {
            created_label(passkey.created_at_unix)
        };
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
                            .child(if asking { "supprimer cette passkey ?" } else { "passkey" }),
                    )
                    .child(div().truncate().text_size(px(13.5)).text_color(rgb(secondary_color())).child(detail)),
            )
            .child(right.child(crate::ui::passkey_glyph(21., 0x5b46c4)))
    }
}

#[cfg(test)]
mod tests {
    use super::created_label;
    use chrono::{Local, TimeZone};

    #[test]
    fn a_passkey_says_the_day_it_was_made_or_only_that_it_exists() {
        assert_eq!(created_label(None), "Clé d'accès enregistrée");
        assert_eq!(created_label(Some(0)), "Clé d'accès enregistrée");
        let noon = Local.with_ymd_and_hms(2026, 3, 3, 12, 0, 0).single().unwrap().timestamp();
        let seconds = u64::try_from(noon).unwrap();
        assert_eq!(created_label(Some(seconds)), "créé le 3 mars 2026");
        assert_eq!(created_label(Some(seconds * 1000)), "créé le 3 mars 2026", "milliseconds read the same");
    }
}
