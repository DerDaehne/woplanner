//! Verlauf einer Übung: ein Wert je Training.

use crate::training::{PastSet, estimated_max, grouped};
use time::Date;
use serde::Serialize;

/// Ab so vielen Tagen Pause zählt der Weg neu.
const LONG_PAUSE_DAYS: i64 = 28;

pub struct TrainingDay {
    pub day: Date,
    pub sets: Vec<PastSet>,
}

#[derive(Serialize)]
pub struct Facet {
    pub key: &'static str,
    pub title: &'static str,
    pub explanation: &'static str,
    pub unit: &'static str,
    /// Bestwert mit Datum, fertig für die Anzeige.
    pub best: String,
    /// Wert des letzten Trainings und wie er sich verändert hat.
    pub now: String,
    pub change: String,
    /// Ein Wert je Beschriftung, nur Trainings, die einen haben.
    pub labels: Vec<String>,
    pub values: Vec<f32>,
}

fn best_estimate(sets: &[PastSet]) -> Option<f32> {
    sets.iter().filter_map(|s| estimated_max(*s)).max_by(f32::total_cmp).map(|v| (v * 10.0).round() / 10.0)
}

fn heaviest(sets: &[PastSet]) -> Option<f32> {
    sets.iter().filter_map(|s| s.weight).max_by(f32::total_cmp)
}

fn volume(sets: &[PastSet]) -> Option<f32> {
    Some(sets.iter().filter_map(|s| Some(s.weight? * s.reps as f32)).sum()).filter(|v| *v > 0.0)
}

fn most_reps(sets: &[PastSet]) -> Option<f32> {
    sets.iter().map(|s| s.reps as f32).max_by(f32::total_cmp)
}

/// Der Reihe nach alle Trainings, die für diese Auswertung einen Wert haben.
type Points = Vec<(Date, f32)>;

/// "+7,5 kg seit 02.12.2026": der Weg seit dem Wiedereinstieg. Gleich nach
/// einer langen Pause zählt der Abstand zum letzten Training davor.
fn change(points: &[(Date, f32)], trainings: &[TrainingDay], unit: &str) -> Option<String> {
    let (&(_, now), earlier) = points.split_last()?;
    let Some(&(before, _)) = earlier.last() else {
        return Some(format!("erstes Training am {}", crate::dates::display(points[0].0)));
    };
    // Trainings ohne Wert für diese Auswertung sind trotzdem keine Pause.
    let is_pause = |pair: &[(Date, f32)]| {
        (pair[1].0 - pair[0].0).whole_days() >= LONG_PAUSE_DAYS
            && !trainings.iter().any(|t| t.day > pair[0].0 && t.day < pair[1].0)
    };
    let comeback = points.windows(2).rposition(is_pause).map_or(0, |at| at + 1);
    let just_back = comeback == earlier.len();
    let (since, start) = if just_back { points[comeback - 1] } else { points[comeback] };

    let difference = ((now - start) * 100.0).round() / 100.0;
    let sign = if difference > 0.0 { "+" } else { "−" };
    let mut text = match difference {
        0.0 => "unverändert".to_string(),
        _ => format!("{sign}{}{unit}", grouped(difference.abs())),
    };
    text += &format!(" seit {}", crate::dates::display(since));
    if just_back {
        text += &format!(", dazwischen {} Tage Pause", (points[points.len() - 1].0 - before).whole_days());
    }
    Some(text)
}

pub fn progression(trainings: &[TrainingDay], timed: bool) -> Vec<Facet> {
    let facet = |key, title, explanation, unit, value: fn(&[PastSet]) -> Option<f32>| {
        let points: Points = trainings.iter().filter_map(|t| Some((t.day, value(&t.sets)?))).collect();
        let best = points.iter().copied().reduce(|best, next| if next.1 > best.1 { next } else { best })?;
        Some(Facet {
            key,
            title,
            explanation,
            unit,
            now: format!("{}{unit}", grouped(points.last()?.1)),
            change: change(&points, trainings, unit)?,
            best: format!("{}{unit} am {}", grouped(best.1), crate::dates::display(best.0)),
            labels: points.iter().map(|(day, _)| crate::dates::display(*day)).collect(),
            values: points.into_iter().map(|(_, value)| value).collect(),
        })
    };
    let (reps_title, reps_unit) = if timed { ("sekunden", "\u{a0}s") } else { ("wiederholungen", "") };
    let facets = [
        facet("kraft", "kraft", "Geschätztes Maximum für eine Wiederholung, bester Satz je Training.", "\u{a0}kg", best_estimate),
        facet("gewicht", "gewicht", "Schwerstes Gewicht je Training.", "\u{a0}kg", heaviest),
        facet("volumen", "volumen", "Gewicht mal Wiederholungen, alle Sätze eines Trainings zusammen.", "\u{a0}kg", volume),
        facet("wiederholungen", reps_title, "Der längste Satz je Training.", reps_unit, most_reps),
    ];
    facets.into_iter().flatten().collect()
}

/// Kleine Trendlinie für ein Feld von 100 × 28: ein Punkt je Training, vom
/// ersten Verlaufswert (Kraft, sonst Wiederholungen). Pausen zählen nicht.
pub fn trend_points(trainings: &[TrainingDay], timed: bool) -> Option<String> {
    let values = progression(trainings, timed).into_iter().next()?.values;
    if values.len() < 2 {
        return None;
    }
    let low = values.iter().copied().fold(f32::INFINITY, f32::min);
    let range = values.iter().copied().fold(f32::NEG_INFINITY, f32::max) - low;
    let step = 98.0 / (values.len() - 1) as f32;
    let y = |value: f32| if range > 0.0 { 27.0 - 26.0 * (value - low) / range } else { 27.0 };
    let points = values.iter().enumerate().map(|(i, v)| format!("{:.1},{:.1}", 1.0 + step * i as f32, y(*v)));
    Some(points.collect::<Vec<_>>().join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trend_needs_two_trainings_and_stays_inside_its_box() {
        let one = training("2026-01-01", &[(Some(10.0), 1)]);
        assert_eq!(trend_points(&[one], false), None);
        let up = [training("2026-01-01", &[(None, 30)]), training("2026-12-01", &[(None, 45)])];
        assert_eq!(trend_points(&up, true).unwrap(), "1.0,27.0 99.0,1.0");
        let flat = [training("2026-01-01", &[(None, 30)]), training("2026-01-08", &[(None, 30)])];
        assert_eq!(trend_points(&flat, true).unwrap(), "1.0,27.0 99.0,27.0");
    }

    fn training(day: &str, sets: &[(Option<f32>, i32)]) -> TrainingDay {
        let sets = sets.iter().map(|&(weight, reps)| PastSet { weight, reps }).collect();
        TrainingDay { day: crate::dates::parse_day(&format!("{day}T12:00:00Z")).unwrap(), sets }
    }

    #[test]
    fn change_counts_from_the_comeback_and_names_a_fresh_pause() {
        let mut trainings = vec![
            training("2026-01-13", &[(Some(10.0), 10), (Some(12.5), 8)]),
            training("2026-01-20", &[(Some(15.0), 8)]),
        ];
        let weight = |trainings: &[TrainingDay]| {
            let facet = progression(trainings, false).into_iter().find(|f| f.key == "gewicht").unwrap();
            format!("{} | {} | {}", facet.now, facet.change, facet.best).replace('\u{a0}', " ")
        };
        assert_eq!(weight(&trainings[..1]), "12,5 kg | erstes Training am 13.01.2026 | 12,5 kg am 13.01.2026");
        assert_eq!(weight(&trainings), "15 kg | +2,5 kg seit 13.01.2026 | 15 kg am 20.01.2026");
        trainings.push(training("2026-12-23", &[(Some(10.0), 10)]));
        assert_eq!(weight(&trainings), "10 kg | −5 kg seit 20.01.2026, dazwischen 337 Tage Pause | 15 kg am 20.01.2026");
        trainings.push(training("2026-12-26", &[(Some(10.0), 11)]));
        assert_eq!(weight(&trainings), "10 kg | unverändert seit 23.12.2026 | 15 kg am 20.01.2026");
    }

    #[test]
    fn trainings_without_a_value_are_left_out() {
        let facets = progression(&[
            training("2026-01-13", &[(Some(10.0), 10), (Some(12.5), 8)]),
            training("2026-01-20", &[(None, 8)]),
            training("2026-12-23", &[(Some(1000.0), 2)]),
        ], false);
        let volume = facets.iter().find(|f| f.key == "volumen").unwrap();
        assert_eq!((&volume.labels[..], &volume.values[..]), (&["13.01.2026".to_string(), "23.12.2026".into()][..], &[200.0, 2000.0][..]));
        assert!(!volume.change.contains("Pause"), "{}", volume.change);
        assert_eq!(volume.now.replace('\u{a0}', " "), "2.000 kg");
    }

    #[test]
    fn bodyweight_and_holds_only_show_repetitions() {
        let facets = progression(&[training("2026-12-23", &[(None, 30), (None, 45)])], true);
        assert_eq!(facets.len(), 1);
        assert_eq!(facets[0].title, "sekunden");
        assert_eq!(facets[0].now.replace('\u{a0}', " "), "45 s");
        assert!(progression(&[], false).is_empty());
    }
}
