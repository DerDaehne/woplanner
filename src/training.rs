//! Trainingslogik ohne Datenbank: was als Nächstes dran ist und was ein Rekord ist.
//!
//! Steigerung nach doppelter Progression: erst mehr Wiederholungen bis zum
//! oberen Ziel, dann das nächste vorhandene Gewicht.

/// Größere Sprünge brauchen vorher Reserve: 5 auf 7,5 kg sind 50 %.
const BIG_JUMP: f32 = 1.25;
/// So viele Wiederholungen über dem Ziel, bevor ein großer Sprung kommt.
const BIG_JUMP_EXTRA_REPS: i32 = 3;
/// Ab dieser Pause beginnt der Wiedereinstieg.
const LONG_BREAK_DAYS: i64 = 56;
/// Anteil des letzten Gewichts beim Wiedereinstieg.
const COMEBACK_SHARE: f32 = 0.7;
/// Epley überschätzt bei hohen Wiederholungen, darüber zählt es nicht.
const MAX_REPS_FOR_ESTIMATE: i32 = 12;
// ponytail: alle fünf Werte sind Startwerte ohne Messung, anpassen wenn Vorschläge nicht passen.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PastSet {
    /// `None` heißt Körpergewicht.
    pub weight: Option<f32>,
    /// Wiederholungen, bei Halteübungen Sekunden.
    pub reps: i32,
}

/// Alle Sätze einer Übung aus einem Training, in der Reihenfolge der Ausführung.
#[derive(Debug, Clone, PartialEq)]
pub struct PastSession {
    pub days_ago: i64,
    pub sets: Vec<PastSet>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub sets: i32,
    pub weight: Option<f32>,
    pub rep_min: i32,
    pub rep_max: i32,
    pub timed: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub weight: Option<f32>,
    pub reps: i32,
    pub sets: i32,
    pub reason: String,
}

impl PastSession {
    /// Das Gewicht, das wirklich gehalten wurde: der Median. Wer 10, 7,5 und
    /// 5 kg nimmt, trainiert nicht mit 10. `None` heißt Körpergewicht.
    fn working_weight(&self) -> Option<f32> {
        let mut weights: Vec<f32> = self.sets.iter().map(|s| s.weight.unwrap_or(0.0)).collect();
        weights.sort_by(f32::total_cmp);
        weights.get(weights.len().saturating_sub(1) / 2).copied().filter(|w| *w > 0.0)
    }

    fn reached(&self, reps: i32, target_sets: i32) -> bool {
        let working = self.working_weight();
        self.sets.len() as i32 >= target_sets
            && self.sets.iter().all(|s| s.reps >= reps && s.weight >= working)
    }

    fn missed(&self, reps: i32) -> bool {
        self.sets.first().is_some_and(|s| s.reps < reps)
    }

    fn lowest_reps(&self) -> i32 {
        self.sets.iter().map(|s| s.reps).min().unwrap_or(0)
    }

    pub fn summary(&self, timed: bool) -> String {
        self.sets
            .iter()
            .map(|s| amount(s.weight, s.reps, timed))
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

/// Gewicht mit Komma, ohne überflüssige Nullen.
pub fn kg(weight: f32) -> String {
    weight.to_string().replace('.', ",")
}

/// "12,5 kg × 8", "10 Wdh." oder "45 s". Zahl und Einheit brechen nicht auseinander.
pub fn amount(weight: Option<f32>, reps: i32, timed: bool) -> String {
    match (weight, timed) {
        (Some(weight), true) => format!("{}\u{a0}kg ×\u{a0}{reps}\u{a0}s", kg(weight)),
        (Some(weight), false) => format!("{}\u{a0}kg ×\u{a0}{reps}", kg(weight)),
        (None, true) => format!("{reps}\u{a0}s"),
        (None, false) => format!("{reps}\u{a0}Wdh."),
    }
}

/// Zum Lesen, nicht für Eingabefelder: "1.240,5".
pub fn grouped(number: f32) -> String {
    let text = kg(number);
    let (whole, rest) = text.split_at(text.find(',').unwrap_or(text.len()));
    let mut out = String::new();
    for (index, digit) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index).is_multiple_of(3) {
            out.push('.');
        }
        out.push(digit);
    }
    out + rest
}

/// Die wählbaren Gewichte. Ohne eigene Angabe übliche Stufen.
pub fn ladder(owned: &[f32]) -> Vec<f32> {
    if !owned.is_empty() {
        return owned.to_vec();
    }
    let light = (1..10).map(|n| n as f32);
    let heavy = (4..=200).map(|n| n as f32 * 2.5);
    light.chain(heavy).collect()
}

fn nearest(steps: &[f32], weight: f32) -> f32 {
    let distance = |w: &f32| (w - weight).abs();
    steps
        .iter()
        .copied()
        .min_by(|a, b| distance(a).total_cmp(&distance(b)))
        .unwrap_or(weight)
}

fn next_up(steps: &[f32], weight: f32) -> Option<f32> {
    steps.iter().copied().find(|w| *w > weight)
}

fn next_down(steps: &[f32], weight: f32) -> Option<f32> {
    steps.iter().copied().rev().find(|w| *w < weight)
}

/// Vorschlag für die nächste Einheit. `sessions` ist absteigend sortiert, das
/// letzte Training zuerst; mehr als die letzten zwei werden nicht gebraucht.
pub fn suggest(sessions: &[PastSession], target: &Target, owned: &[f32]) -> Suggestion {
    let steps = ladder(owned);
    let plan = |weight: Option<f32>, reps: i32, reason: String| Suggestion {
        weight: weight.map(|w| nearest(&steps, w)),
        reps,
        sets: target.sets,
        reason,
    };
    let (min, max) = (target.rep_min, target.rep_max);
    let unit = if target.timed { "Sekunden" } else { "Wiederholungen" };

    let Some(last) = sessions.first().filter(|s| !s.sets.is_empty()) else {
        return plan(target.weight, min, "Erstes Mal: Werte aus dem Plan.".into());
    };
    let working = last.working_weight();
    let comeback_sets = (target.sets - 1).max(2).min(target.sets);

    if last.days_ago > LONG_BREAK_DAYS {
        let weight = working.map(|w| w * COMEBACK_SHARE);
        let reason = format!("{} Tage Pause: leichter einsteigen, {comeback_sets} Sätze reichen.", last.days_ago);
        return Suggestion { sets: comeback_sets, ..plan(weight, min, reason) };
    }
    let previous = sessions.get(1);
    if previous.is_some_and(|p| p.days_ago - last.days_ago > LONG_BREAK_DAYS) {
        let reason = format!("Zweites Training nach der Pause: Gewicht halten, {comeback_sets} Sätze reichen.");
        return Suggestion { sets: comeback_sets, ..plan(working, min, reason) };
    }

    let one_more = |goal: i32| (last.lowest_reps() + if target.timed { 5 } else { 1 }).clamp(min, goal.max(min));

    let Some(weight) = working else {
        return if last.reached(max, target.sets) {
            plan(None, max, format!("Alle Sätze bei {max} {unit}: schwerere Variante oder ein Satz mehr."))
        } else {
            plan(None, one_more(max), format!("Weiter bis {max} {unit} in allen Sätzen."))
        };
    };

    if last.reached(max, target.sets) {
        let Some(heavier) = next_up(&steps, weight) else {
            let reps = last.lowest_reps() + 1;
            return plan(Some(weight), reps, "Schwerstes Gewicht erreicht: mehr Wiederholungen oder langsamer ablassen.".into());
        };
        let goal = max + BIG_JUMP_EXTRA_REPS;
        if heavier / weight > BIG_JUMP && !last.reached(goal, target.sets) {
            let reason = format!("Der Sprung auf {} kg ist groß: erst {goal} {unit} in allen Sätzen.", kg(heavier));
            return plan(Some(weight), one_more(goal), reason);
        }
        return plan(Some(heavier), min, format!("Alle Sätze bei {max} oder mehr: nächstes Gewicht."));
    }

    let missed_twice = last.missed(min)
        && previous.is_some_and(|p| p.missed(min) && p.working_weight() <= working);
    if missed_twice && let Some(lighter) = next_down(&steps, weight) {
        return plan(Some(lighter), max, format!("Zweimal unter {min} im ersten Satz: ein Gewicht leichter."));
    }
    plan(Some(weight), one_more(max), format!("Gewicht halten, bis alle Sätze {max} erreichen."))
}

/// Hinweis während des Trainings, nur wenn der Satz zu schwer war.
pub fn too_heavy_hint(set: PastSet, rep_min: i32, owned: &[f32]) -> Option<String> {
    let lighter = next_down(&ladder(owned), set.weight?)?;
    (set.reps < rep_min).then(|| format!("Unter {rep_min} Wiederholungen: nächster Satz mit {} kg.", kg(lighter)))
}

/// Geschätztes Maximum für eine Wiederholung nach Epley.
pub fn estimated_max(set: PastSet) -> Option<f32> {
    let weight = set.weight?;
    (set.reps <= MAX_REPS_FOR_ESTIMATE).then(|| weight * (1.0 + set.reps as f32 / 30.0))
}

/// Ist der Satz ein Rekord gegenüber allen früheren? Höchstens eine Meldung.
/// Ohne Vergleichswert gibt es keinen Rekord.
pub fn personal_record(earlier: &[PastSet], set: PastSet, timed: bool) -> Option<String> {
    let unit = if timed { "s" } else { "Wdh." };
    let best_reps_at = |weight: Option<f32>| {
        earlier.iter().filter(|s| s.weight == weight).map(|s| s.reps).max()
    };
    let Some(weight) = set.weight else {
        let best = best_reps_at(None)?;
        return (set.reps > best).then(|| format!("{best} → {} {unit}", set.reps));
    };

    let heaviest = earlier.iter().filter_map(|s| s.weight).max_by(f32::total_cmp)?;
    if weight > heaviest {
        return Some(format!("Höchstgewicht: {} → {} kg", kg(heaviest), kg(weight)));
    }

    let best_at_least_as_heavy = earlier.iter().filter(|s| s.weight >= Some(weight)).map(|s| s.reps).max()?;
    if best_reps_at(Some(weight)).is_some() && set.reps > best_at_least_as_heavy {
        return Some(format!("{best_at_least_as_heavy} → {} {unit} mit {} kg", set.reps, kg(weight)));
    }

    let best = earlier.iter().filter_map(|s| estimated_max(*s)).max_by(f32::total_cmp)?;
    let now = estimated_max(set)?;
    let round = |w: f32| kg((w * 2.0).round() / 2.0);
    (now >= best + 0.5).then(|| format!("Geschätztes Maximum: {} → {} kg", round(best), round(now)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWNED: [f32; 8] = [2.0, 3.0, 5.0, 7.5, 10.0, 12.5, 15.0, 17.5];

    fn session(days_ago: i64, sets: &[(f32, i32)]) -> PastSession {
        let sets = sets
            .iter()
            .map(|&(w, reps)| PastSet { weight: Some(w).filter(|w| *w > 0.0), reps })
            .collect();
        PastSession { days_ago, sets }
    }

    fn target() -> Target {
        Target { sets: 3, weight: Some(10.0), rep_min: 8, rep_max: 12, timed: false }
    }

    fn weight_and_reps(sessions: &[PastSession]) -> (Option<f32>, i32) {
        let s = suggest(sessions, &target(), &OWNED);
        (s.weight, s.reps)
    }

    #[test]
    fn first_time_uses_the_plan() {
        assert_eq!(weight_and_reps(&[]), (Some(10.0), 8));
    }

    #[test]
    fn falling_reps_hold_the_weight_even_after_a_strong_first_set() {
        assert_eq!(weight_and_reps(&[session(3, &[(15.0, 15), (15.0, 8), (15.0, 7)])]), (Some(15.0), 8));
        assert_eq!(weight_and_reps(&[session(3, &[(15.0, 12), (15.0, 10), (15.0, 9)])]), (Some(15.0), 10));
    }

    #[test]
    fn all_sets_at_the_top_go_to_the_next_owned_weight() {
        assert_eq!(weight_and_reps(&[session(3, &[(12.5, 12), (12.5, 12), (12.5, 12)])]), (Some(15.0), 8));
    }

    #[test]
    fn unfinished_session_does_not_raise_the_weight() {
        assert_eq!(weight_and_reps(&[session(3, &[(12.5, 12)])]).0, Some(12.5));
    }

    #[test]
    fn big_jump_needs_extra_reps_first() {
        assert_eq!(weight_and_reps(&[session(3, &[(5.0, 12), (5.0, 12), (5.0, 12)])]), (Some(5.0), 13));
        assert_eq!(weight_and_reps(&[session(3, &[(5.0, 15), (5.0, 15), (5.0, 15)])]), (Some(7.5), 8));
    }

    #[test]
    fn heaviest_weight_adds_reps_instead() {
        assert_eq!(weight_and_reps(&[session(3, &[(17.5, 12), (17.5, 12), (17.5, 12)])]), (Some(17.5), 13));
    }

    #[test]
    fn two_missed_sessions_lower_the_weight_but_one_does_not() {
        let missed = |days| session(days, &[(10.0, 6), (10.0, 5), (10.0, 5)]);
        assert_eq!(weight_and_reps(&[missed(3)]).0, Some(10.0));
        assert_eq!(weight_and_reps(&[missed(3), missed(7)]).0, Some(7.5));
    }

    #[test]
    fn long_break_restarts_lighter_and_lasts_two_sessions() {
        let old = session(337, &[(17.5, 12), (17.5, 10), (17.5, 8)]);
        let first = suggest(std::slice::from_ref(&old), &target(), &OWNED);
        assert_eq!((first.weight, first.sets), (Some(12.5), 2));

        let done = session(3, &[(12.5, 12), (12.5, 12)]);
        let second = suggest(&[done.clone(), old], &target(), &OWNED);
        assert_eq!((second.weight, second.sets), (Some(12.5), 2));

        let third = suggest(&[session(1, &[(12.5, 12); 3]), done], &target(), &OWNED);
        assert_eq!((third.weight, third.sets), (Some(15.0), 3));
    }

    #[test]
    fn dropping_weight_inside_a_session_counts_the_middle_one() {
        let old = session(358, &[(10.0, 4), (7.0, 6), (5.0, 8)]);
        assert_eq!(suggest(&[old], &target(), &OWNED).weight, Some(5.0));
    }

    #[test]
    fn suggestions_stay_inside_the_owned_weights() {
        for weight in [1.0, 4.0, 7.0, 16.0, 40.0] {
            for days in [3, 100] {
                for reps in [3, 9, 20] {
                    let s = [session(days, &[(weight, reps); 3]), session(days + 4, &[(weight, reps); 3])];
                    let got = suggest(&s, &target(), &OWNED).weight.unwrap();
                    assert!(OWNED.contains(&got), "{weight} kg × {reps} gave {got}");
                }
            }
        }
    }

    #[test]
    fn bodyweight_and_holds_never_suggest_a_weight() {
        let s = suggest(&[session(3, &[(0.0, 12), (0.0, 10), (0.0, 8)])], &target(), &OWNED);
        assert_eq!((s.weight, s.reps), (None, 9));
        let hold = Target { rep_min: 20, rep_max: 60, timed: true, weight: None, sets: 2 };
        let s = suggest(&[session(3, &[(0.0, 40), (0.0, 30)])], &hold, &OWNED);
        assert_eq!((s.weight, s.reps), (None, 35));
    }

    #[test]
    fn hint_only_when_a_set_was_too_heavy() {
        let set = |w, reps| PastSet { weight: Some(w), reps };
        assert!(too_heavy_hint(set(10.0, 5), 8, &OWNED).unwrap().contains("7,5 kg"));
        assert_eq!(too_heavy_hint(set(10.0, 20), 8, &OWNED), None);
        assert_eq!(too_heavy_hint(PastSet { weight: None, reps: 3 }, 8, &OWNED), None);
    }

    #[test]
    fn records_need_something_to_beat() {
        let set = |w: f32, reps| PastSet { weight: Some(w).filter(|w| *w > 0.0), reps };
        assert_eq!(personal_record(&[], set(10.0, 8), false), None);
        let earlier = [set(10.0, 8), set(7.5, 12)];
        assert_eq!(personal_record(&earlier, set(2.0, 20), false), None);
        assert_eq!(personal_record(&earlier, set(10.0, 8), false), None);
        assert_eq!(personal_record(&earlier, set(12.5, 3), false).unwrap(), "Höchstgewicht: 10 → 12,5 kg");
        assert_eq!(personal_record(&earlier, set(10.0, 9), false).unwrap(), "8 → 9 Wdh. mit 10 kg");
        assert_eq!(personal_record(&[set(10.0, 5)], set(9.0, 12), false).unwrap(), "Geschätztes Maximum: 11,5 → 12,5 kg");
        assert_eq!(personal_record(&earlier, set(7.5, 14), false).unwrap(), "12 → 14 Wdh. mit 7,5 kg");
        assert_eq!(personal_record(&[set(0.0, 40)], set(0.0, 45), true).unwrap(), "40 → 45 s");
    }
}
