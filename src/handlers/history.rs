use crate::error::AppError;
use crate::models::{CompletedSetDetail, User};
use crate::training::grouped;
use askama::Template;
use axum::{
    Router,
    extract::{Path, State},
    response::{Html, IntoResponse},
    routing::get,
};
use sqlx::SqlitePool;
use tower_sessions::Session;

#[derive(Template)]
#[template(path = "history/list.html")]
pub struct HistoryListTemplate {
    pub current_user: Option<User>,
    pub months: Vec<Month>,
    /// Ältere Trainings stehen nicht mehr in der Liste.
    pub is_cut: bool,
    /// "18 Trainings · 11.800 kg bewegt"
    pub totals: String,
}

pub struct Month {
    /// "Dezember 2026"
    pub name: String,
    pub workouts: Vec<CompletedWorkoutWithName>,
}

/// Je Monat eine Gruppe, in der Reihenfolge der Trainings.
fn by_month(workouts: Vec<CompletedWorkoutWithName>) -> Vec<Month> {
    let mut months: Vec<Month> = Vec::new();
    for workout in workouts {
        let name = crate::dates::parse_day(&workout.completed_at).map(crate::dates::month_display).unwrap_or_default();
        match months.last_mut().filter(|month| month.name == name) {
            Some(month) => month.workouts.push(workout),
            None => months.push(Month { name, workouts: vec![workout] }),
        }
    }
    months
}

#[derive(Template)]
#[template(path = "history/detail.html")]
pub struct HistoryDetailTemplate {
    pub current_user: Option<User>,
    pub workout: CompletedWorkoutWithName,
    pub exercises: Vec<ExerciseWithSets>,
}

#[derive(Debug, Clone)]
pub struct CompletedWorkoutWithName {
    pub id: String,
    pub workout_name: String,
    pub completed_at: String,
    pub total_duration_minutes: i32,
    pub total_sets: i32,
    pub total_volume_kg: f32,
    pub notes: Option<String>,
}

impl CompletedWorkoutWithName {
    pub fn duration_display(&self) -> Option<String> {
        crate::models::active_workout::duration_display(self.total_duration_minutes)
    }

    pub fn notes_display(&self) -> Option<&str> {
        crate::models::active_workout::notes_display(&self.notes)
    }

    pub fn date_display(&self) -> String {
        crate::dates::day_display(&self.completed_at)
    }

    /// Datum, Dauer, Sätze, Gewicht. Was nichts aussagt, bleibt leer: in der
    /// breiten Liste ist jede Angabe eine Spalte.
    pub fn facts(&self) -> [String; 4] {
        let sets = if self.total_sets == 1 { "1 Satz".into() } else { format!("{} Sätze", self.total_sets) };
        let volume = (self.total_volume_kg > 0.0).then(|| format!("{}\u{a0}kg", grouped(self.total_volume_kg.round())));
        [self.date_display(), self.duration_display().unwrap_or_default(), sets, volume.unwrap_or_default()]
    }

    /// "42 min · 14 Sätze · 1.240 kg"
    pub fn facts_without_date(&self) -> String {
        self.facts().into_iter().skip(1).filter(|fact| !fact.is_empty()).collect::<Vec<_>>().join(" · ")
    }
}

#[derive(Debug, Clone)]
pub struct ExerciseWithSets {
    pub exercise_name: String,
    pub sets: Vec<CompletedSetDetail>,
}

fn totals(trainings: i32, volume_kg: f32) -> String {
    let count = if trainings == 1 { "1 Training".into() } else { format!("{trainings} Trainings") };
    if volume_kg > 0.0 { format!("{count} · {}\u{a0}kg bewegt", grouped(volume_kg.round())) } else { count }
}

async fn get_current_user(session: &Session, database_pool: &SqlitePool) -> Result<Option<User>, AppError> {
    if let Ok(Some(user_id)) = session.get::<String>("current_user_id").await {
        let user = sqlx::query_as!(User, "SELECT * FROM users WHERE id = ?", user_id)
            .fetch_optional(database_pool)
            .await?;
        Ok(user)
    } else {
        Ok(None)
    }
}

pub async fn list_history(
    State(database_pool): State<SqlitePool>,
    session: Session,
) -> Result<impl IntoResponse, AppError> {
    let current_user = get_current_user(&session, &database_pool).await?.ok_or(AppError::Unauthorized)?;

    let workouts = sqlx::query_as!(
        CompletedWorkoutWithName,
        r#"SELECT
            cw.id,
            w.name as workout_name,
            cw.completed_at,
            cw.total_duration_minutes as "total_duration_minutes: i32",
            cw.total_sets as "total_sets: i32",
            cw.total_volume_kg as "total_volume_kg: f32",
            cw.notes
        FROM completed_workouts cw
        JOIN workouts w ON cw.workout_id = w.id
        WHERE cw.user_id = ?
        ORDER BY cw.completed_at DESC
        LIMIT 50"#,
        current_user.id
    )
    .fetch_all(&database_pool)
    .await?;

    let sums = sqlx::query!(
        r#"SELECT COUNT(*) as "trainings!: i32", COALESCE(SUM(total_volume_kg), 0.0) as "volume!: f32"
           FROM completed_workouts WHERE user_id = ?"#,
        current_user.id
    )
    .fetch_one(&database_pool)
    .await?;
    let template = HistoryListTemplate {
        totals: totals(sums.trainings, sums.volume),
        current_user: Some(current_user.clone()),
        is_cut: workouts.len() == 50,
        months: by_month(workouts),
    };

    Ok(Html(template.render()?).into_response())
}

pub async fn show_history_detail(
    Path(workout_id): Path<String>,
    State(database_pool): State<SqlitePool>,
    session: Session,
) -> Result<impl IntoResponse, AppError> {
    let current_user = get_current_user(&session, &database_pool).await?.ok_or(AppError::Unauthorized)?;

    // Get completed workout with name
    let workout = sqlx::query_as!(
        CompletedWorkoutWithName,
        r#"SELECT
            cw.id,
            w.name as workout_name,
            cw.completed_at,
            cw.total_duration_minutes as "total_duration_minutes: i32",
            cw.total_sets as "total_sets: i32",
            cw.total_volume_kg as "total_volume_kg: f32",
            cw.notes
        FROM completed_workouts cw
        JOIN workouts w ON cw.workout_id = w.id
        WHERE cw.id = ? AND cw.user_id = ?"#,
        workout_id,
        current_user.id
    )
    .fetch_optional(&database_pool)
    .await?;

    let workout = workout.ok_or_else(|| AppError::NotFound("Dieses Training gibt es nicht.".into()))?;

    // Get all sets for this workout grouped by exercise
    let sets = sqlx::query!(
        r#"SELECT
            e.name as exercise_name,
            cs.id,
            cs.weight as "weight: f32",
            cs.reps as "reps: i32",
            e.measure,
            cs.notes
        FROM completed_sets cs
        JOIN exercises e ON cs.exercise_id = e.id
        WHERE cs.active_workout_id = ?
        ORDER BY cs.completed_at"#,
        workout.id
    )
    .fetch_all(&database_pool)
    .await?;

    // Group sets by exercise
    let mut exercises: Vec<ExerciseWithSets> = Vec::new();
    for set in sets {
        let set_detail = CompletedSetDetail {
            id: set.id,
            weight: set.weight,
            reps: set.reps,
            measure: set.measure,
            notes: set.notes,
        };

        if let Some(exercise) = exercises
            .iter_mut()
            .find(|e| e.exercise_name == set.exercise_name)
        {
            exercise.sets.push(set_detail);
        } else {
            exercises.push(ExerciseWithSets {
                exercise_name: set.exercise_name,
                sets: vec![set_detail],
            });
        }
    }

    let template = HistoryDetailTemplate {
        current_user: Some(current_user.clone()),
        workout,
        exercises,
    };

    Ok(Html(template.render()?).into_response())
}

pub fn router() -> Router<SqlitePool> {
    Router::new()
        .route("/history", get(list_history))
        .route("/history/{id}", get(show_history_detail))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{TestApp, run_sql, seed_training};

    #[sqlx::test(migrations = "./migrations")]
    async fn trainings_stand_under_their_month_with_grouped_numbers(pool: SqlitePool) {
        seed_training(&pool).await;
        run_sql(&pool, &[
            "INSERT INTO completed_workouts VALUES ('c1', 'u', 'w', '', '2026-01-02T10:00:00Z', 0, 1, 999, NULL, '')",
            "INSERT INTO completed_workouts VALUES ('c2', 'u', 'w', '', '2026-01-20T10:00:00Z', 42, 14, 4008.4, NULL, '')",
            "INSERT INTO completed_workouts VALUES ('c3', 'u', 'w', '', '2025-12-30T10:00:00Z', 42, 2, 0, NULL, '')",
        ]).await;
        let page = TestApp::logged_in_as(router(), &pool, "u").await.get("/history").await.body;
        assert_eq!((page.matches("Januar 2026").count(), page.matches("Dezember 2025").count()), (1, 1));
        assert!(page.contains("3 Trainings · 5.007 kg bewegt"), "{page}");
        assert!(page.contains("<span>20.01.2026</span><span>42 min</span><span>14 Sätze</span><span>4.008 kg</span>"));
        assert!(page.contains("<span>02.01.2026</span><span></span><span>1 Satz</span><span>999 kg</span>"));
    }
}
