//! Calendar dates stay local. The list stores only the earliest recognized expiry.
use chrono::NaiveDate;
use vault_core::CustomField;

pub(crate) fn is_expiry(name: &str) -> bool {
    let name = crate::main_screen::fold(name).replace('’', "'");
    matches!(
        name.as_str(),
        "expiration"
            | "expiry"
            | "expires"
            | "expires on"
            | "expiry date"
            | "expiration date"
            | "date d'expiration"
            | "date de validite"
            | "valid until"
            | "exp"
            | "exp. date"
            | "fecha de caducidad"
            | "fecha de vencimiento"
            | "data di scadenza"
            | "ablaufdatum"
            | "gultig bis"
            | "data de validade"
            | "validade"
            | "scadenza"
    )
}

pub(crate) fn parse(text: &str) -> Option<NaiveDate> {
    let value: String = text.split_whitespace().collect();
    if value.is_empty()
        || !value
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '/' | '.' | '-'))
    {
        return None;
    }
    let parts: Vec<_> = value.split(['/', '.', '-']).collect();
    let (year, month, day) = match parts.as_slice() {
        [y, m, d] if y.len() == 4 => (*y, *m, Some(*d)),
        [d, m, y] if y.len() == 4 => (*y, *m, Some(*d)),
        [y, m] if y.len() == 4 => (*y, *m, None),
        [m, y] if matches!(y.len(), 2 | 4) => (*y, *m, None),
        [ym] if ym.len() == 6 => (&ym[..4], &ym[4..], None),
        _ => return None,
    };
    let year = year.parse::<i32>().ok()? + if year.len() == 2 { 2000 } else { 0 };
    if year < 1 || month.len() > 2 || day.is_some_and(|s| s.len() > 2) {
        return None;
    }
    let month = month.parse().ok()?;
    if let Some(day) = day {
        NaiveDate::from_ymd_opt(year, month, day.parse().ok()?)
    } else {
        // Cards are valid through the last day of the printed month.
        NaiveDate::from_ymd_opt(year, month, 1)?
            .checked_add_months(chrono::Months::new(1))?
            .pred_opt()
    }
}

pub(crate) fn field_date(field: &CustomField) -> Option<NaiveDate> {
    if matches!(field.kind.as_str(), "date" | "text" | "" | "monthYear") && is_expiry(&field.name) {
        parse(&field.value)
    } else {
        None
    }
}

pub(crate) fn earliest(fields: &[CustomField]) -> Option<NaiveDate> {
    fields.iter().filter_map(field_date).min()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cards_include_the_last_day_of_the_month() {
        for value in [
            "02 / 2028",
            "02/28",
            "202802",
            "2028-02",
            "29.02.2028",
            "29/02/2028",
        ] {
            assert_eq!(parse(value), NaiveDate::from_ymd_opt(2028, 2, 29));
        }
        assert_eq!(parse("12/2027"), NaiveDate::from_ymd_opt(2027, 12, 31));
        for value in ["29/02/2027", "2026-13", "2026-02-31", "00/27", "2026", ""] {
            assert_eq!(parse(value), None);
        }
    }

    #[test]
    fn ignore_birthdays_and_secrets_and_use_the_first_expiration() {
        let field = |name: &str, kind: &str, value: &str| CustomField {
            name: name.into(),
            kind: kind.into(),
            value: value.to_string().into(),
            section: String::new(),
        };
        let fields = [
            field("Date de naissance", "date", "1990-01-01"),
            field("Expires", "password", "03/25"),
            field("Date d’expiration", "date", "2028-04-15"),
            field("Expiration date", "date", "2027-10-31"),
        ];
        assert_eq!(earliest(&fields), parse("2027-10-31"));
        for code in ["en", "fr", "es", "it", "de", "pt"] {
            assert!(is_expiry(crate::language::translated(
                "Expiration date",
                code
            )));
        }
    }
}
