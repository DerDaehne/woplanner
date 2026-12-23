use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct ActiveWorkout {
    pub id: String,
    pub user_id: String,
    pub workout_id: String,
    pub started_at: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct CompletedSet {
    pub id: String,
    pub active_workout_id: String,
    pub exercise_id: String,
    pub set_number: i32,
    pub weight: Option<f32>,
    pub reps: i32,
    pub notes: Option<String>,
    pub completed_at: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, FromRow)]
pub struct CompletedWorkout {
    pub id: String,
    pub user_id: String,
    pub workout_id: String,
    pub started_at: String,
    pub completed_at: String,
    pub total_duration_minutes: i32,
    pub total_sets: i32,
    pub total_volume_kg: f32,
    pub notes: Option<String>,
    pub created_at: String,
}

// view modeL: exercise info
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct WorkoutExerciseDetail {
    /// Zeile in workout_exercises, nicht die Übung.
    pub id: String,
    pub position: i32,
    pub target_sets: i32,
    pub target_weight: Option<f32>,
    pub rep_min: Option<i32>,
    pub rep_max: Option<i32>,
    pub measure: String,
    pub notes: Option<String>,
    pub exercise_id: String,
    pub exercise_name: String,
    pub exercise_instructions: String,
    pub exercise_video_url: Option<String>,
}

/// Extracts YouTube video ID from URL for embedding.
/// Supports formats: youtube.com/watch?v=ID, youtu.be/ID
pub fn youtube_embed_id(url: &str) -> Option<String> {
    // Handle youtube.com/watch?v=VIDEO_ID
    if let Some(pos) = url.find("v=") {
        let id_start = pos + 2;
        let id = url[id_start..]
            .split('&')
            .next()
            .unwrap_or("")
            .to_string();
        if !id.is_empty() {
            return Some(id);
        }
    }

    // Handle youtu.be/VIDEO_ID
    if url.contains("youtu.be/") {
        if let Some(pos) = url.rfind('/') {
            let id = url[pos + 1..]
                .split('?')
                .next()
                .unwrap_or("")
                .to_string();
            if !id.is_empty() {
                return Some(id);
            }
        }
    }

    None
}

impl WorkoutExerciseDetail {
    pub fn is_timed(&self) -> bool {
        self.measure == "seconds"
    }

    /// Ziel für den Steigerungsvorschlag. Ohne eigenes Ziel gilt 8–12
    /// Wiederholungen oder 20–60 Sekunden.
    pub fn training_target(&self) -> crate::training::Target {
        let (min, max) = if self.is_timed() { (20, 60) } else { (8, 12) };
        crate::training::Target {
            sets: self.target_sets,
            weight: self.target_weight,
            rep_min: self.rep_min.unwrap_or(min),
            rep_max: self.rep_max.unwrap_or(max),
            timed: self.is_timed(),
        }
    }

    /// Gewicht als Wert für ein Eingabefeld, leer bei Körpergewicht.
    pub fn weight_input(&self) -> String {
        self.target_weight.map(crate::training::kg).unwrap_or_default()
    }

    pub fn rep_min_input(&self) -> String {
        self.rep_min.map(|n| n.to_string()).unwrap_or_default()
    }

    pub fn rep_max_input(&self) -> String {
        self.rep_max.map(|n| n.to_string()).unwrap_or_default()
    }

    /// "8–12", "10" oder `None` ohne Ziel.
    pub fn target_display(&self) -> Option<String> {
        let (min, max) = (self.rep_min?, self.rep_max?);
        let unit = if self.is_timed() { " s" } else { "" };
        Some(if min == max { format!("{min}{unit}") } else { format!("{min}–{max}{unit}") })
    }

    /// "3 Sätze · 12,5 kg · 8–12"
    pub fn plan_display(&self) -> String {
        let sets = if self.target_sets == 1 { "1 Satz".to_string() } else { format!("{} Sätze", self.target_sets) };
        let weight = self.target_weight.map_or("Körpergewicht".to_string(), |w| format!("{} kg", crate::training::kg(w)));
        [Some(sets), Some(weight), self.target_display()].into_iter().flatten().collect::<Vec<_>>().join(" · ")
    }

    pub fn youtube_embed_id(&self) -> Option<String> {
        youtube_embed_id(self.exercise_video_url.as_ref()?)
    }
}

#[derive(Debug, Clone)]
pub struct CompletedSetDetail {
    pub id: String,
    pub weight: Option<f32>,
    pub reps: i32,
    pub measure: String,
    pub notes: Option<String>,
}

impl CompletedSetDetail {
    pub fn is_timed(&self) -> bool {
        self.measure == "seconds"
    }

    pub fn weight_input(&self) -> String {
        self.weight.map(crate::training::kg).unwrap_or_default()
    }

    /// "12,5 kg × 8", "10 Wdh." oder "45 s".
    pub fn display(&self) -> String {
        match (self.weight, self.is_timed()) {
            (Some(weight), true) => format!("{} kg × {} s", crate::training::kg(weight), self.reps),
            (Some(weight), false) => format!("{} kg × {}", crate::training::kg(weight), self.reps),
            (None, true) => format!("{} s", self.reps),
            (None, false) => format!("{} Wdh.", self.reps),
        }
    }
}

/// Trainingsdauer für die Anzeige, oder `None` wenn sie nichts aussagt.
///
/// `0` heißt „nicht gemessen" und erschien bisher als „0m" — auf sieben von
/// acht Einträgen der Seed-Datenbank. Werte über einem Tag entstehen, wenn ein
/// Training offen blieb und Tage später abgeschlossen wurde; „526h 36m" hilft
/// niemandem weiter.
///
/// Frei stehende Funktion, weil zwei Typen dieselbe Anzeige brauchen:
/// `CompletedWorkout` und `handlers::history::CompletedWorkoutWithName`.
pub fn duration_display(total_minutes: i32) -> Option<String> {
    const MAX_PLAUSIBLE_MINUTES: i32 = 24 * 60;
    match total_minutes {
        m if m <= 0 || m > MAX_PLAUSIBLE_MINUTES => None,
        m if m < 60 => Some(format!("{m} min")),
        m => Some(format!("{} h {} min", m / 60, m % 60)),
    }
}

/// Notiz ohne leere Zeichenketten. Die Datenbank enthält `''` statt NULL,
/// wodurch `Some("")` im Template als einsames Paar Anführungszeichen erschien.
pub fn notes_display(notes: &Option<String>) -> Option<&str> {
    notes.as_deref().map(str::trim).filter(|n| !n.is_empty())
}

impl CompletedWorkout {
    pub fn new(
        active_workout: ActiveWorkout,
        total_sets: i32,
        total_volume_kg: f32,
        notes: Option<String>,
    ) -> Self {
        let now = chrono::Utc::now().to_rfc3339();
        let started = chrono::DateTime::parse_from_rfc3339(&active_workout.started_at)
            .unwrap_or_else(|_| chrono::Utc::now().into());
        let duration_minutes = chrono::Utc::now()
            .signed_duration_since(started)
            .num_minutes() as i32;

        Self {
            id: active_workout.id,
            user_id: active_workout.user_id,
            workout_id: active_workout.workout_id,
            started_at: active_workout.started_at,
            completed_at: now.clone(),
            total_duration_minutes: duration_minutes,
            total_sets,
            total_volume_kg,
            notes,
            created_at: now,
        }
    }

    #[allow(dead_code)]
    pub fn duration_display(&self) -> Option<String> {
        duration_display(self.total_duration_minutes)
    }

    #[allow(dead_code)]
    pub fn average_volume_per_set(&self) -> f32 {
        if self.total_sets > 0 {
            self.total_volume_kg / self.total_sets as f32
        } else {
            0.0
        }
    }
}

impl ActiveWorkout {
    pub fn new(user_id: String, workout_id: String) -> Self {
        let now = chrono::Utc::now().to_rfc3339();
        Self {
            id: Uuid::new_v4().to_string(),
            user_id,
            workout_id,
            started_at: now.clone(),
            created_at: now,
        }
    }

    pub fn duration_minutes(&self) -> Option<i64> {
        let started = chrono::DateTime::parse_from_rfc3339(&self.started_at).ok()?;
        let now = chrono::Utc::now();
        let duration = now.signed_duration_since(started);
        Some(duration.num_minutes())
    }

    pub fn duration_display(&self) -> String {
        match self.duration_minutes() {
            Some(mins) if mins < 60 => format!("{mins} min"),
            Some(mins) => format!("{} h {} min", mins / 60, mins % 60),
            None => "0 min".to_string(),
        }
    }
}

impl CompletedSet {
    pub fn new(
        active_workout_id: String,
        exercise_id: String,
        set_number: i32,
        weight: Option<f32>,
        reps: i32,
    ) -> Self {
        let now = chrono::Utc::now().to_rfc3339();
        Self {
            id: Uuid::new_v4().to_string(),
            active_workout_id,
            exercise_id,
            set_number,
            weight,
            reps,
            notes: None,
            completed_at: now.clone(),
            created_at: now,
        }
    }

    #[allow(dead_code)]
    pub fn weight_display(&self) -> String {
        match self.weight {
            Some(w) => format!("{:.1}kg", w),
            None => "Bodyweight".to_string(),
        }
    }

    #[allow(dead_code)]
    pub fn set_display(&self) -> String {
        format!("{} x {}", self.weight_display(), self.reps)
    }

    #[allow(dead_code)]
    pub fn volume(&self) -> f32 {
        self.weight.unwrap_or(0.0) * self.reps as f32
    }
}

#[derive(Debug, Deserialize)]
pub struct StartWorkoutForm {
    pub workout_id: String,
}

#[derive(Debug, Deserialize)]
pub struct CompleteSetForm {
    /// Zeile in workout_exercises.
    pub entry_id: String,
    #[serde(flatten)]
    pub set: SetForm,
}

/// Was ein Satz enthält, beim Eintragen und beim Korrigieren.
#[derive(Debug, Deserialize)]
pub struct SetForm {
    #[serde(default, deserialize_with = "weight_field")]
    pub weight: Option<f32>,
    #[serde(deserialize_with = "crate::models::workout::required_number")]
    pub reps: i32,
    pub notes: Option<String>,
}

impl SetForm {
    pub fn checked(mut self, timed: bool) -> Result<Self, String> {
        let (unit, max) = if timed { ("Sekunden", 3600) } else { ("Wiederholungen", 100) };
        if !(1..=max).contains(&self.reps) {
            return Err(format!("{unit} müssen zwischen 1 und {max} liegen."));
        }
        if self.weight.is_some_and(|w| !(0.0..=1000.0).contains(&w)) {
            return Err("Das Gewicht muss zwischen 0 und 1000 kg liegen.".into());
        }
        self.notes = self.notes.filter(|n| !n.trim().is_empty());
        Ok(self)
    }
}

/// Gewicht aus einem Formularfeld: Komma oder Punkt, leer und 0 heißen
/// Körpergewicht und werden zu `None`.
pub fn parse_weight(raw: &str) -> Result<Option<f32>, String> {
    let raw = raw.trim().replace(',', ".");
    if raw.is_empty() {
        return Ok(None);
    }
    match raw.parse::<f32>() {
        Ok(weight) if weight.is_finite() => Ok(Some(weight).filter(|w| *w != 0.0)),
        _ => Err(format!("„{raw}“ ist kein Gewicht.")),
    }
}

pub fn weight_field<'de, D>(deserializer: D) -> Result<Option<f32>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = Option::<String>::deserialize(deserializer)?;
    parse_weight(raw.as_deref().unwrap_or_default()).map_err(serde::de::Error::custom)
}

#[derive(Debug, Deserialize)]
pub struct FinishTrainingForm {
    pub notes: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weight_accepts_comma_and_point() {
        assert_eq!(parse_weight("7,5"), Ok(Some(7.5)));
        assert_eq!(parse_weight(" 7.5 "), Ok(Some(7.5)));
    }

    #[test]
    fn empty_and_zero_weight_mean_bodyweight() {
        assert_eq!(parse_weight(""), Ok(None));
        assert_eq!(parse_weight("0"), Ok(None));
        assert_eq!(parse_weight("0,0"), Ok(None));
    }

    #[test]
    fn weight_rejects_text_and_infinity() {
        assert!(parse_weight("schwer").is_err());
        assert!(parse_weight("inf").is_err());
        assert!(parse_weight("NaN").is_err());
    }

    // CompletedSet Tests
    #[test]
    fn test_completed_set_weight_display_with_weight() {
        let set = CompletedSet {
            id: "test-id".to_string(),
            active_workout_id: "workout-id".to_string(),
            exercise_id: "exercise-id".to_string(),
            set_number: 1,
            weight: Some(100.5),
            reps: 10,
            notes: None,
            completed_at: "2025-01-01T12:00:00Z".to_string(),
            created_at: "2025-01-01T12:00:00Z".to_string(),
        };
        assert_eq!(set.weight_display(), "100.5kg");
    }

    #[test]
    fn test_completed_set_weight_display_bodyweight() {
        let set = CompletedSet {
            id: "test-id".to_string(),
            active_workout_id: "workout-id".to_string(),
            exercise_id: "exercise-id".to_string(),
            set_number: 1,
            weight: None,
            reps: 15,
            notes: None,
            completed_at: "2025-01-01T12:00:00Z".to_string(),
            created_at: "2025-01-01T12:00:00Z".to_string(),
        };
        assert_eq!(set.weight_display(), "Bodyweight");
    }

    #[test]
    fn test_completed_set_weight_display_zero() {
        let set = CompletedSet {
            id: "test-id".to_string(),
            active_workout_id: "workout-id".to_string(),
            exercise_id: "exercise-id".to_string(),
            set_number: 1,
            weight: Some(0.0),
            reps: 10,
            notes: None,
            completed_at: "2025-01-01T12:00:00Z".to_string(),
            created_at: "2025-01-01T12:00:00Z".to_string(),
        };
        assert_eq!(set.weight_display(), "0.0kg");
    }

    #[test]
    fn test_completed_set_display() {
        let set = CompletedSet {
            id: "test-id".to_string(),
            active_workout_id: "workout-id".to_string(),
            exercise_id: "exercise-id".to_string(),
            set_number: 1,
            weight: Some(80.0),
            reps: 12,
            notes: None,
            completed_at: "2025-01-01T12:00:00Z".to_string(),
            created_at: "2025-01-01T12:00:00Z".to_string(),
        };
        assert_eq!(set.set_display(), "80.0kg x 12");
    }

    #[test]
    fn test_completed_set_display_bodyweight() {
        let set = CompletedSet {
            id: "test-id".to_string(),
            active_workout_id: "workout-id".to_string(),
            exercise_id: "exercise-id".to_string(),
            set_number: 1,
            weight: None,
            reps: 20,
            notes: None,
            completed_at: "2025-01-01T12:00:00Z".to_string(),
            created_at: "2025-01-01T12:00:00Z".to_string(),
        };
        assert_eq!(set.set_display(), "Bodyweight x 20");
    }

    #[test]
    fn test_completed_set_volume_with_weight() {
        let set = CompletedSet {
            id: "test-id".to_string(),
            active_workout_id: "workout-id".to_string(),
            exercise_id: "exercise-id".to_string(),
            set_number: 1,
            weight: Some(50.0),
            reps: 10,
            notes: None,
            completed_at: "2025-01-01T12:00:00Z".to_string(),
            created_at: "2025-01-01T12:00:00Z".to_string(),
        };
        assert_eq!(set.volume(), 500.0);
    }

    #[test]
    fn test_completed_set_volume_bodyweight() {
        let set = CompletedSet {
            id: "test-id".to_string(),
            active_workout_id: "workout-id".to_string(),
            exercise_id: "exercise-id".to_string(),
            set_number: 1,
            weight: None,
            reps: 10,
            notes: None,
            completed_at: "2025-01-01T12:00:00Z".to_string(),
            created_at: "2025-01-01T12:00:00Z".to_string(),
        };
        assert_eq!(set.volume(), 0.0);
    }

    #[test]
    fn test_completed_set_volume_zero_reps() {
        let set = CompletedSet {
            id: "test-id".to_string(),
            active_workout_id: "workout-id".to_string(),
            exercise_id: "exercise-id".to_string(),
            set_number: 1,
            weight: Some(100.0),
            reps: 0,
            notes: None,
            completed_at: "2025-01-01T12:00:00Z".to_string(),
            created_at: "2025-01-01T12:00:00Z".to_string(),
        };
        assert_eq!(set.volume(), 0.0);
    }

    // CompletedWorkout Tests
    #[test]
    fn test_completed_workout_duration_display_minutes() {
        let workout = CompletedWorkout {
            id: "test-id".to_string(),
            user_id: "user-id".to_string(),
            workout_id: "workout-id".to_string(),
            started_at: "2025-01-01T12:00:00Z".to_string(),
            completed_at: "2025-01-01T12:45:00Z".to_string(),
            total_duration_minutes: 45,
            total_sets: 10,
            total_volume_kg: 1000.0,
            notes: None,
            created_at: "2025-01-01T12:45:00Z".to_string(),
        };
        assert_eq!(workout.duration_display().as_deref(), Some("45 min"));
    }

    #[test]
    fn test_completed_workout_duration_display_hours() {
        let workout = CompletedWorkout {
            id: "test-id".to_string(),
            user_id: "user-id".to_string(),
            workout_id: "workout-id".to_string(),
            started_at: "2025-01-01T12:00:00Z".to_string(),
            completed_at: "2025-01-01T14:30:00Z".to_string(),
            total_duration_minutes: 150,
            total_sets: 10,
            total_volume_kg: 1000.0,
            notes: None,
            created_at: "2025-01-01T14:30:00Z".to_string(),
        };
        assert_eq!(workout.duration_display().as_deref(), Some("2 h 30 min"));
    }

    #[test]
    fn test_completed_workout_duration_display_exact_hour() {
        let workout = CompletedWorkout {
            id: "test-id".to_string(),
            user_id: "user-id".to_string(),
            workout_id: "workout-id".to_string(),
            started_at: "2025-01-01T12:00:00Z".to_string(),
            completed_at: "2025-01-01T13:00:00Z".to_string(),
            total_duration_minutes: 60,
            total_sets: 10,
            total_volume_kg: 1000.0,
            notes: None,
            created_at: "2025-01-01T13:00:00Z".to_string(),
        };
        assert_eq!(workout.duration_display().as_deref(), Some("1 h 0 min"));
    }

    #[test]
    fn test_completed_workout_average_volume_per_set() {
        let workout = CompletedWorkout {
            id: "test-id".to_string(),
            user_id: "user-id".to_string(),
            workout_id: "workout-id".to_string(),
            started_at: "2025-01-01T12:00:00Z".to_string(),
            completed_at: "2025-01-01T13:00:00Z".to_string(),
            total_duration_minutes: 60,
            total_sets: 10,
            total_volume_kg: 1000.0,
            notes: None,
            created_at: "2025-01-01T13:00:00Z".to_string(),
        };
        assert_eq!(workout.average_volume_per_set(), 100.0);
    }

    #[test]
    fn test_completed_workout_average_volume_per_set_zero_sets() {
        let workout = CompletedWorkout {
            id: "test-id".to_string(),
            user_id: "user-id".to_string(),
            workout_id: "workout-id".to_string(),
            started_at: "2025-01-01T12:00:00Z".to_string(),
            completed_at: "2025-01-01T13:00:00Z".to_string(),
            total_duration_minutes: 60,
            total_sets: 0,
            total_volume_kg: 0.0,
            notes: None,
            created_at: "2025-01-01T13:00:00Z".to_string(),
        };
        assert_eq!(workout.average_volume_per_set(), 0.0);
    }

    #[test]
    fn test_completed_workout_average_volume_per_set_fractional() {
        let workout = CompletedWorkout {
            id: "test-id".to_string(),
            user_id: "user-id".to_string(),
            workout_id: "workout-id".to_string(),
            started_at: "2025-01-01T12:00:00Z".to_string(),
            completed_at: "2025-01-01T13:00:00Z".to_string(),
            total_duration_minutes: 60,
            total_sets: 3,
            total_volume_kg: 100.0,
            notes: None,
            created_at: "2025-01-01T13:00:00Z".to_string(),
        };
        assert!((workout.average_volume_per_set() - 33.333_332).abs() < 0.01);
    }

    // ActiveWorkout Tests
    #[test]
    fn test_active_workout_duration_display_minutes() {
        // Note: This test uses a fixed timestamp, so we need to create
        // a recent timestamp for realistic testing
        let now = chrono::Utc::now();
        let started_45_min_ago = now - chrono::Duration::minutes(45);

        let active_workout = ActiveWorkout {
            id: "test-id".to_string(),
            user_id: "user-id".to_string(),
            workout_id: "workout-id".to_string(),
            started_at: started_45_min_ago.to_rfc3339(),
            created_at: started_45_min_ago.to_rfc3339(),
        };

        let display = active_workout.duration_display();
        // Should be around 45 minutes (allowing for test execution time)
        assert!(display.contains("45 min") || display.contains("44 min") || display.contains("46 min"));
    }

    #[test]
    fn test_active_workout_duration_display_hours() {
        let now = chrono::Utc::now();
        let started_2h_30m_ago = now - chrono::Duration::minutes(150);

        let active_workout = ActiveWorkout {
            id: "test-id".to_string(),
            user_id: "user-id".to_string(),
            workout_id: "workout-id".to_string(),
            started_at: started_2h_30m_ago.to_rfc3339(),
            created_at: started_2h_30m_ago.to_rfc3339(),
        };

        let display = active_workout.duration_display();
        assert!(display == "2 h 30 min" || display == "2 h 29 min");
    }

    #[test]
    fn test_active_workout_duration_display_invalid_timestamp() {
        let active_workout = ActiveWorkout {
            id: "test-id".to_string(),
            user_id: "user-id".to_string(),
            workout_id: "workout-id".to_string(),
            started_at: "invalid-timestamp".to_string(),
            created_at: "invalid-timestamp".to_string(),
        };

        assert_eq!(active_workout.duration_display(), "0 min");
    }

    #[test]
    fn test_active_workout_duration_minutes_valid() {
        let now = chrono::Utc::now();
        let started_30_min_ago = now - chrono::Duration::minutes(30);

        let active_workout = ActiveWorkout {
            id: "test-id".to_string(),
            user_id: "user-id".to_string(),
            workout_id: "workout-id".to_string(),
            started_at: started_30_min_ago.to_rfc3339(),
            created_at: started_30_min_ago.to_rfc3339(),
        };

        let duration = active_workout.duration_minutes();
        assert!(duration.is_some());
        let mins = duration.unwrap();
        assert!(mins >= 29 && mins <= 31); // Allow for test execution time
    }

    #[test]
    fn test_active_workout_duration_minutes_invalid() {
        let active_workout = ActiveWorkout {
            id: "test-id".to_string(),
            user_id: "user-id".to_string(),
            workout_id: "workout-id".to_string(),
            started_at: "invalid-timestamp".to_string(),
            created_at: "invalid-timestamp".to_string(),
        };

        assert!(active_workout.duration_minutes().is_none());
    }

    // youtube_embed_id Tests
    #[test]
    fn test_youtube_embed_id_standard_url() {
        assert_eq!(
            youtube_embed_id("https://www.youtube.com/watch?v=dQw4w9WgXcQ"),
            Some("dQw4w9WgXcQ".to_string())
        );
    }

    #[test]
    fn test_youtube_embed_id_short_url() {
        assert_eq!(
            youtube_embed_id("https://youtu.be/dQw4w9WgXcQ"),
            Some("dQw4w9WgXcQ".to_string())
        );
    }

    #[test]
    fn test_youtube_embed_id_with_params() {
        assert_eq!(
            youtube_embed_id("https://www.youtube.com/watch?v=abc123&list=PLtest&t=42"),
            Some("abc123".to_string())
        );
    }

    #[test]
    fn test_youtube_embed_id_invalid_url() {
        assert_eq!(youtube_embed_id("https://example.com/video"), None);
    }

    #[test]
    fn test_youtube_embed_id_empty() {
        assert_eq!(youtube_embed_id(""), None);
    }

    #[test]
    fn test_youtube_embed_id_short_with_params() {
        assert_eq!(
            youtube_embed_id("https://youtu.be/xyz789?t=30"),
            Some("xyz789".to_string())
        );
    }
}
