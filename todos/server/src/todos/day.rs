//! Calendar days as people write and read them. Pure functions: today comes from the caller.

use time::{Date, Duration, Month, Weekday};

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];
const WEEKDAYS: [(&str, Weekday); 7] = [
    ("mon", Weekday::Monday),
    ("tue", Weekday::Tuesday),
    ("wed", Weekday::Wednesday),
    ("thu", Weekday::Thursday),
    ("fri", Weekday::Friday),
    ("sat", Weekday::Saturday),
    ("sun", Weekday::Sunday),
];

/// `2026-12-24`.
pub fn iso(text: &str) -> Option<Date> {
    let mut parts = text.splitn(3, '-');
    let year = parts.next().filter(|y| y.len() == 4)?.parse().ok()?;
    let month: u8 = parts.next()?.parse().ok()?;
    let day = parts.next()?.parse().ok()?;
    Date::from_calendar_date(year, Month::try_from(month).ok()?, day).ok()
}

/// The next such day after `today`, never today itself.
pub fn next(weekday: Weekday, today: Date) -> Date {
    today.next_occurrence(weekday)
}

/// `today`, `tomorrow`, `fri` or `friday`, `31dec`, `31 december`, `2026-12-31`. A day without a year is the next
/// one there is.
pub fn parse(text: &str, today: Date) -> Option<Date> {
    let text = text.trim().to_lowercase();
    match text.as_str() {
        "today" => return Some(today),
        "tomorrow" => return today.next_day(),
        _ => {}
    }
    let is_word = text.len() >= 3 && text.bytes().all(|b| b.is_ascii_lowercase());
    if is_word {
        return WEEKDAYS
            .iter()
            .find(|(short, day)| text == *short || day.to_string().to_lowercase() == text)
            .map(|(_, day)| next(*day, today));
    }
    if let Some(date) = iso(&text) {
        return Some(date);
    }
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let day: u8 = text.get(..digits)?.parse().ok()?;
    let name = text.get(digits..)?.trim();
    let month = MONTHS.iter().position(|m| name.starts_with(m))?;
    if !"january february march april may june july august september october november december"
        .split(' ')
        .any(|full| full.starts_with(name))
    {
        return None;
    }
    let month = Month::try_from(u8::try_from(month + 1).ok()?).ok()?;
    // 29 February may be a few years away
    (0..=8)
        .filter_map(|years| Date::from_calendar_date(today.year() + years, month, day).ok())
        .find(|date| *date >= today)
}

/// `Today`, `Tomorrow`, `Yesterday`, `Friday` within a week, `31 Dec`, `31 Dec 2027`.
pub fn show(date: Date, today: Date) -> String {
    match (date - today).whole_days() {
        0 => "Today".to_owned(),
        1 => "Tomorrow".to_owned(),
        -1 => "Yesterday".to_owned(),
        2..=6 => date.weekday().to_string(),
        _ => {
            let name = date.month().to_string();
            let month = name.get(..3).unwrap_or(&name);
            if date.year() == today.year() {
                format!("{} {month}", date.day())
            } else {
                format!("{} {month} {}", date.day(), date.year())
            }
        }
    }
}

/// `1 h 5 min`, `25 min`; less than a minute is `1 min`.
pub fn length(seconds: i64) -> String {
    let minutes = (seconds / 60).max(1);
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// The caller's own day (`Baldosa-Day`), if it can be: nowhere is it more than a day away from UTC's.
pub fn plausible(day: Option<Date>, utc: Date) -> Date {
    day.filter(|d| (*d - utc).abs() <= Duration::days(1))
        .unwrap_or(utc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    const TODAY: Date = date!(2026 - 12 - 24); // a Thursday

    #[test]
    fn days_as_people_write_them() {
        for (text, expected) in [
            ("today", Some(TODAY)),
            ("Tomorrow", Some(date!(2026 - 12 - 25))),
            ("fri", Some(date!(2026 - 12 - 25))),
            ("thursday", Some(date!(2026 - 12 - 31))),
            ("31dec", Some(date!(2026 - 12 - 31))),
            ("3 January", Some(date!(2027 - 01 - 03))),
            ("24 dec", Some(TODAY)),
            ("29feb", Some(date!(2028 - 02 - 29))),
            ("2027-02-01", Some(date!(2027 - 02 - 01))),
            ("31feb", None),
            ("12 monkeys", None),
            ("home", None),
            ("", None),
        ] {
            assert_eq!(parse(text, TODAY), expected, "{text}");
        }
    }

    #[test]
    fn days_as_people_read_them() {
        for (day, expected) in [
            (TODAY, "Today"),
            (date!(2026 - 12 - 23), "Yesterday"),
            (date!(2026 - 12 - 28), "Monday"),
            (date!(2026 - 12 - 31), "31 Dec"),
            (date!(2027 - 01 - 02), "2 Jan 2027"),
        ] {
            assert_eq!(show(day, TODAY), expected);
        }
        assert_eq!(length(30), "1 min");
        assert_eq!(length(3900), "1 h 5 min");
        assert_eq!(length(7200), "2 h");
    }

    #[test]
    fn a_day_far_from_ours_is_not_believed() {
        assert_eq!(
            plausible(Some(date!(2026 - 12 - 25)), TODAY),
            date!(2026 - 12 - 25)
        );
        assert_eq!(plausible(Some(date!(2026 - 12 - 27)), TODAY), TODAY);
        assert_eq!(plausible(None, TODAY), TODAY);
    }
}
