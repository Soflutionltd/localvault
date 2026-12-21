//! Reorganize the open draft only. The regular Save action commits the preview.
use super::{
    App, ButtonTone, Context, Div, FieldDraft, FieldSeed, FieldValue, ItemEditor, Window, div,
    small_button, tr,
};
use chrono::{NaiveDate, Utc};
use gpui_kit::{ParentElement, StatefulInteractiveElement, Styled};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(super) struct Plan {
    promote: HashSet<usize>,
    birthday: Option<([usize; 3], NaiveDate)>,
}

fn normalized(label: &str) -> String {
    label.trim().to_lowercase().replace(['‑', '–'], "-")
}

fn category(label: &str) -> Option<&'static str> {
    let name = normalized(label);
    match name.as_str() {
        "given name" | "firstname" => Some("First name"),
        "family name" | "lastname" | "surname" | "nom de famille" => Some("Last name"),
        "n° de téléphone" | "téléphone mobile" | "numéro de téléphone" | "phone" | "mobile" => {
            Some("Phone number")
        }
        "birthday" | "birthdate" | "dob" => Some("Date of birth"),
        "day" | "jour" | "birth day" | "jour de naissance" => Some("day"),
        "month" | "mois" | "birth month" | "mois de naissance" => Some("month"),
        "year" | "année" | "annee" | "birth year" | "année de naissance" => Some("year"),
        "duns" | "numéro d-u-n-s" | "d-u-n-s number" => Some("D-U-N-S"),
        "organization" | "organisation" | "company" => Some("Company name"),
        "address" => Some("Street address"),
        _ => {
            static ALIASES: std::sync::LazyLock<HashMap<String, &'static str>> =
                std::sync::LazyLock::new(|| {
                    let mut aliases = HashMap::new();
                    for key in [
                        "First name",
                        "Last name",
                        "Date of birth",
                        "Phone number",
                        "Street address",
                        "Company name",
                        "SIRET",
                        "SIREN",
                        "D-U-N-S",
                        "VAT number",
                        "Apple Team ID",
                        "Customer number",
                    ] {
                        for locale in ["en", "fr", "es", "it", "de", "pt"] {
                            aliases
                                .insert(normalized(crate::language::translated(key, locale)), key);
                        }
                    }
                    aliases
                });
            ALIASES.get(&name).copied()
        }
    }
}

// Free-form sections created by the user must retain their meaning.
fn imported_section(label: &str) -> Option<&str> {
    if matches!(label, "formulaire web" | "web form") {
        return Some("");
    }
    ["enregistré sur ", "saved on ", "saved from ", "saved at "]
        .iter()
        .find_map(|prefix| label.strip_prefix(prefix))
        .map(str::trim)
        .filter(|host| !host.is_empty() && !host.contains([' ', '/', '@']))
}

fn valid_birthday(parts: [&str; 3]) -> Option<NaiveDate> {
    let [day, month, year] = parts;
    if day.len() > 2
        || month.len() > 2
        || year.len() != 4
        || parts
            .iter()
            .any(|part| part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let date = NaiveDate::from_ymd_opt(year.parse().ok()?, month.parse().ok()?, day.parse().ok()?)?;
    (year >= "1800" && date <= Utc::now().date_naive()).then_some(date)
}

impl ItemEditor {
    pub(super) fn organization_plan(&self, cx: &App) -> Option<Plan> {
        let sections: HashMap<_, _> = self
            .sections
            .iter()
            .filter_map(|section| {
                let name = normalized(&section.name.value(cx));
                imported_section(&name).map(|host| {
                    (
                        section.key,
                        matches!(host, "account.apple.com" | "appleid.apple.com"),
                    )
                })
            })
            .collect();
        if sections.is_empty() {
            return None;
        }
        // Count all competing labels, even in unrelated groups. Never choose between duplicates.
        let mut candidates = HashMap::new();
        for field in &self.fields {
            if let Some(key) = category(&field.name.value(cx)) {
                candidates.entry(key).or_insert_with(Vec::new).push(field);
            }
        }
        let unique = |key: &str| {
            let [field] = candidates.get(key)?.as_slice() else {
                return None;
            };
            if !field.existing
                || !sections.contains_key(&field.section?)
                || !matches!(field.kind.as_str(), "" | "text" | "phone" | "date")
            {
                return None;
            }
            let FieldValue::Line(state) = &field.value else {
                return None;
            };
            (!state.read(cx).value().trim().is_empty()).then_some(*field)
        };
        let mut plan = Plan::default();
        for &key in candidates.keys() {
            if !matches!(key, "day" | "month" | "year")
                && let Some(field) = unique(key)
            {
                plan.promote.insert(field.key);
            }
        }
        plan.birthday = (|| {
            if candidates.contains_key("Date of birth") {
                return None;
            }
            let fields = [unique("day")?, unique("month")?, unique("year")?];
            let section = fields[0].section?;
            if !fields
                .iter()
                .all(|f| f.section == Some(section) && matches!(f.kind.as_str(), "" | "text"))
            {
                return None;
            }
            // An unqualified day/month/year could be an expiry date. Only infer the
            // Apple signup tuple alongside an unambiguous owner on that same form.
            if !fields.iter().all(|f| {
                let name = normalized(&f.name.value(cx));
                name.contains("naissance") || name.starts_with("birth ")
            }) && !(sections[&section]
                && unique("First name")?.section == Some(section)
                && unique("Last name")?.section == Some(section))
            {
                return None;
            }
            let values = fields.map(|f| match &f.value {
                FieldValue::Line(state) => self.kept.text(state, cx),
                FieldValue::Codes { .. } => unreachable!(),
            });
            let date = valid_birthday(values.each_ref().map(String::as_str))?;
            Some((fields.map(|field| field.key), date))
        })();
        (!plan.promote.is_empty() || plan.birthday.is_some()).then_some(plan)
    }

    pub(super) fn organize_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(plan) = self.organization_plan(cx) else {
            return;
        };
        let mut touched = HashSet::new();
        for field in &mut self.fields {
            if plan.promote.contains(&field.key)
                && let Some(group) = field.section.take()
            {
                touched.insert(group);
            }
        }
        if let Some((keys, date)) = plan.birthday {
            self.fields.retain(|field| {
                if keys.contains(&field.key) {
                    touched.extend(field.section);
                    return false;
                }
                true
            });
            self.push_field(
                FieldSeed {
                    name: tr("Date of birth"),
                    fixed_name: false,
                    value: &date.to_string(),
                    kind: "date",
                    placeholder: "",
                },
                None,
                window,
                cx,
            );
        }
        self.sections.retain(|section| {
            !touched.contains(&section.key)
                || self.fields.iter().any(|f| f.section == Some(section.key))
        });
        self.organized = true;
        self.menu = None;
        cx.notify();
    }

    pub(super) fn move_buttons(&self, field: &FieldDraft, cx: &mut Context<Self>) -> Div {
        let mut buttons = div().flex();
        let same_group = |other: &&FieldDraft| {
            other.section == field.section && other.slot(cx) == field.slot(cx)
        };
        let Some(index) = self.fields.iter().position(|row| row.key == field.key) else {
            return buttons;
        };
        let previous = self.fields[..index].iter().rev().find(same_group);
        let next = self.fields[index + 1..].iter().find(same_group);
        let key = field.key;
        for (target, id, arrow) in [(previous, "up", "↑"), (next, "down", "↓")] {
            let Some(other) = target.map(|row| row.key) else {
                continue;
            };
            buttons = buttons.child(small_button((id, key), arrow, ButtonTone::Ghost).on_click(
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    let index = |id| this.fields.iter().position(|f| f.key == id);
                    if let (Some(a), Some(b)) = (index(key), index(other)) {
                        this.fields.swap(a, b);
                        cx.notify();
                    }
                }),
            ));
        }
        buttons
    }
}

#[cfg(test)]
mod tests {
    use super::super::{FIELD_TYPES, MenuOwner};
    use super::*;
    use gpui_kit::{AppContext as _, component::Root};
    use vault_core::{CustomField, ItemKind};

    #[test]
    fn only_real_unambiguous_dates() {
        assert!(valid_birthday(["29", "02", "2000"]).is_some());
        for parts in [
            ["29", "02", "2001"],
            ["2", "13", "2000"],
            ["1", "2", "04"],
            ["01", "1", "2999"],
            ["", "01", "2000"],
        ] {
            assert!(valid_birthday(parts).is_none());
        }
    }

    #[gpui_kit::test]
    fn all_templates_accept_optional_identifiers(cx: &mut gpui_kit::TestAppContext) {
        cx.update(gpui_kit::init);
        let (_root, cx) = cx.add_window_view(|window, cx| {
            let home = uuid::Uuid::new_v4();
            let editor = cx.new(|cx| {
                ItemEditor::new(ItemKind::Login.into(), None, Vec::new(), home, window, cx)
            });
            for template in crate::templates::ALL {
                let form =
                    cx.new(|cx| ItemEditor::new(template, None, Vec::new(), home, window, cx));
                form.update(cx, |form, cx| {
                    let before = form.request(cx).draft.custom_fields;
                    for label in ["SIRET", "D-U-N-S"] {
                        let choice = FIELD_TYPES.iter().position(|f| f.1 == label).unwrap();
                        form.add_from_menu(choice, MenuOwner::Root, window, cx);
                        assert!(form.request(cx).draft.custom_fields == before);
                    }
                    form.type_in("D-U-N-S", "001234567", window, cx);
                    let after = form.request(cx).draft.custom_fields;
                    assert!(after[..before.len()] == before);
                    assert_eq!(after.len(), before.len() + 1);
                    assert!(after.last().is_some_and(|field| field.name == "D-U-N-S"
                        && field.section.is_empty()
                        && field.value.as_str() == "001234567"));
                });
            }
            Root::new(editor, window, cx)
        });
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn preview_preserves_unrelated_fields_and_never_chooses_between_dates(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let mut store =
            crate::demo::open_demo_vault(&dir.path().join("vault.db"), "snapshot").unwrap();
        let mut item = store
            .list_all_items()
            .unwrap()
            .into_iter()
            .find(|item| item.kind == ItemKind::Login)
            .unwrap();
        let section = "Enregistré sur account.apple.com";
        let field = |name: &str, value: &str, kind: &str| CustomField {
            name: name.into(),
            value: value.to_owned().into(),
            kind: kind.into(),
            section: section.into(),
        };
        let original = item.custom_fields.clone();
        item.custom_fields = vec![
            field("Prénom", "Camille", "text"),
            field("Nom", "Martin", "text"),
            field("Jour", "29", "text"),
            field("Mois", "02", "text"),
            field("Année", "2000", "text"),
            field("N° de téléphone", "00000", "phone"),
            field("Unrelated", "  multiline\ntext  ", "text"),
            field("Nom", "  private  ", "password"),
            field("CAPTCHA", "example", "text"),
            field("Unknown", "", "other"),
        ];
        cx.update(gpui_kit::init);
        let mut editor = None;
        let (_root, cx) = cx.add_window_view(|window, cx| {
            let form = cx.new(|cx| {
                ItemEditor::new(
                    ItemKind::Login.into(),
                    Some(&item),
                    Vec::new(),
                    item.vault_id,
                    window,
                    cx,
                )
            });
            editor = Some(form.clone());
            Root::new(form, window, cx)
        });
        let editor = editor.unwrap();
        let before = editor.update_in(cx, |form, window, cx| {
            assert!(form.request(cx).draft.custom_fields == item.custom_fields);
            assert!(form.organization_plan(cx).unwrap().birthday.is_none());
            form.type_in("Jour", "31", window, cx);
            form.fields[7].name = super::super::DraftName::Label("Secret".into());
            assert!(form.organization_plan(cx).unwrap().birthday.is_none());
            form.type_in("Jour", "29", window, cx);
            cx.notify();
            form.request(cx).draft.custom_fields
        });
        cx.run_until_parked();
        let button = cx.debug_bounds("organize-import").expect("preview action");
        cx.simulate_click(button.center(), gpui_kit::Modifiers::none());
        cx.run_until_parked();
        editor.update_in(cx, |form, window, cx| {
            assert!(form.organized);
            assert!(store.get_item(item.id).unwrap().custom_fields == original);
            let after = form.request(cx).draft.custom_fields;
            assert_eq!(after.len(), before.len() - 2);
            assert!(after[..3].iter().all(|f| f.section.is_empty()));
            assert!(after[3..7] == before[6..]);
            assert!(after.last().is_some_and(|f| f.kind == "date"
                && f.section.is_empty()
                && f.value.as_str() == "2000-02-29"));
            assert!(form.organization_plan(cx).is_none());
            assert_eq!(item.custom_fields.len(), 10);
            let choice = FIELD_TYPES.iter().position(|f| f.1 == "D-U-N-S").unwrap();
            form.add_from_menu(choice, MenuOwner::Root, window, cx);
            form.type_in("D-U-N-S", "001234567", window, cx);
            assert!(form.request(cx).draft.custom_fields.last().is_some_and(
                |f| f.section.is_empty() && f.kind == "text" && f.value.as_str() == "001234567"
            ));
            let to_save = form.request(cx);
            let expected = to_save.draft.custom_fields.clone();
            store.put_item(to_save.vault_id, to_save.draft).unwrap();
            let saved = store.get_item(item.id).unwrap();
            assert!(saved.custom_fields == expected);
            assert!(saved.password == item.password && saved.username == item.username);
            assert!(saved.notes == item.notes && saved.urls == item.urls);
        });
    }
}
