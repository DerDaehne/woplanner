//! Datumsanzeige und Wochenzählung. Gespeichert ist UTC, gerechnet auch.

use chrono::{DateTime, Datelike, Days, NaiveDate, Utc};
use std::collections::HashSet;

pub fn today() -> NaiveDate {
    Utc::now().date_naive()
}

pub fn parse_day(raw: &str) -> Option<NaiveDate> {
    DateTime::parse_from_rfc3339(raw).ok().map(|d| d.with_timezone(&Utc).date_naive())
}

/// "heute", "gestern", "vor 5 Tagen".
pub fn days_ago(day: NaiveDate, today: NaiveDate) -> String {
    match (today - day).num_days() {
        n if n <= 0 => "heute".into(),
        1 => "gestern".into(),
        n => format!("vor {n} Tagen"),
    }
}

/// Unter einer Woche als Abstand, sonst als Datum.
pub fn day_display(raw: &str) -> String {
    let Some(day) = parse_day(raw) else { return String::new() };
    if (today() - day).num_days() < 7 { days_ago(day, today()) } else { day.format("%d.%m.%Y").to_string() }
}

fn monday(day: NaiveDate) -> NaiveDate {
    day - Days::new(day.weekday().num_days_from_monday() as u64)
}

pub fn trainings_this_week(days: &[NaiveDate], today: NaiveDate) -> usize {
    days.iter().filter(|day| monday(**day) == monday(today)).count()
}

/// Wochen in Folge mit mindestens einem Training. Die laufende Woche zählt
/// mit, reißt die Serie aber noch nicht, solange sie leer ist.
pub fn week_streak(days: &[NaiveDate], today: NaiveDate) -> usize {
    let trained: HashSet<NaiveDate> = days.iter().map(|day| monday(*day)).collect();
    let mut week = monday(today);
    if !trained.contains(&week) {
        week = week - Days::new(7);
    }
    let mut streak = 0;
    while trained.contains(&week) {
        streak += 1;
        week = week - Days::new(7);
    }
    streak
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(raw: &str) -> NaiveDate {
        raw.parse().unwrap()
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
