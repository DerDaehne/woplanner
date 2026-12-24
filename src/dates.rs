//! Datumsanzeige und Wochenzählung. Gespeichert ist UTC, gerechnet auch.

use std::collections::HashSet;
use time::{
    Date, Duration, OffsetDateTime, UtcOffset, format_description::well_known::Rfc3339, macros::format_description,
};

/// Zeitstempel für die Datenbank. Immer neun Nachkommastellen: sortiert wird als Text.
pub fn stamp(at: OffsetDateTime) -> String {
    at.to_offset(UtcOffset::UTC)
        .format(format_description!("[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:9]+00:00"))
        .expect("fixed format")
}

pub fn now() -> String {
    stamp(OffsetDateTime::now_utc())
}

pub fn parse(raw: &str) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(raw, &Rfc3339).ok()
}

pub fn display(day: Date) -> String {
    day.format(format_description!("[day].[month].[year]")).expect("fixed format")
}

/// "Dezember 2026"
pub fn month_display(day: Date) -> String {
    const NAMES: [&str; 12] = [
        "Januar", "Februar", "März", "April", "Mai", "Juni", "Juli", "August", "September", "Oktober", "November", "Dezember",
    ];
    format!("{} {}", NAMES[day.month() as usize - 1], day.year())
}

pub fn today() -> Date {
    OffsetDateTime::now_utc().date()
}

pub fn parse_day(raw: &str) -> Option<Date> {
    parse(raw).map(|at| at.to_offset(UtcOffset::UTC).date())
}

/// "heute", "gestern", "vor 5 Tagen".
pub fn days_ago(day: Date, today: Date) -> String {
    match (today - day).whole_days() {
        n if n <= 0 => "heute".into(),
        1 => "gestern".into(),
        n => format!("vor {n} Tagen"),
    }
}

/// Unter einer Woche als Abstand, sonst als Datum.
pub fn day_display(raw: &str) -> String {
    let Some(day) = parse_day(raw) else { return String::new() };
    if (today() - day).whole_days() < 7 { days_ago(day, today()) } else { display(day) }
}

fn monday(day: Date) -> Date {
    day - Duration::days(day.weekday().number_days_from_monday().into())
}

pub fn trainings_this_week(days: &[Date], today: Date) -> usize {
    days.iter().filter(|day| monday(**day) == monday(today)).count()
}

/// Wochen in Folge mit mindestens einem Training. Die laufende Woche zählt
/// mit, reißt die Serie aber noch nicht, solange sie leer ist.
pub fn week_streak(days: &[Date], today: Date) -> usize {
    let trained: HashSet<Date> = days.iter().map(|day| monday(*day)).collect();
    let mut week = monday(today);
    if !trained.contains(&week) {
        week -= Duration::WEEK;
    }
    let mut streak = 0;
    while trained.contains(&week) {
        streak += 1;
        week -= Duration::WEEK;
    }
    streak
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(raw: &str) -> Date {
        parse_day(&format!("{raw}T12:00:00Z")).unwrap()
    }

    #[test]
    fn stamps_keep_the_stored_format_and_order() {
        let stored = "2026-12-23T10:32:26.467104435+00:00";
        assert_eq!(stamp(parse(stored).unwrap()), stored);
        assert_eq!(stamp(parse("2026-12-23T11:32:26.5+01:00").unwrap()), "2026-12-23T10:32:26.500000000+00:00");
        assert_eq!(parse_day("2026-12-24T00:30:00+01:00"), Some(day("2026-12-23")));
        assert_eq!((display(day("2026-01-05")), month_display(day("2026-03-05"))), ("05.01.2026".into(), "März 2026".into()));
    }

    #[test]
    fn streak_counts_weeks_across_new_year() {
        let days = [day("2026-12-22"), day("2026-12-28"), day("2027-01-03"), day("2027-01-04")];
        assert_eq!(week_streak(&days, day("2027-01-05")), 3);
    }

    #[test]
    fn empty_current_week_does_not_break_the_streak() {
        let days = [day("2026-12-08"), day("2026-12-17")];
        assert_eq!(week_streak(&days, day("2026-12-23")), 2);
        assert_eq!(week_streak(&days, day("2026-12-28")), 0);
        assert_eq!(week_streak(&[], day("2026-12-23")), 0);
    }

    #[test]
    fn week_starts_on_monday() {
        let days = [day("2026-12-20"), day("2026-12-21"), day("2026-12-27")];
        assert_eq!(trainings_this_week(&days, day("2026-12-23")), 2);
    }
}
