use crate::error::AppError;
use crate::models::{CompletedSetDetail, User};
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
    pub workouts: Vec<CompletedWorkoutWithName>,
    /// "18 Trainings · 11,8 t bewegt"
    pub totals: String,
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

    /// "42 min · 14 Sätze · 1240 kg", ohne Teile, die nichts aussagen.
    pub fn facts_without_date(&self) -> String {
        let sets = if self.total_sets == 1 { "1 Satz".into() } else { format!("{} Sätze", self.total_sets) };
        let volume = (self.total_volume_kg > 0.0).then(|| format!("{:.0} kg", self.total_volume_kg));
        [self.duration_display(), Some(sets), volume].into_iter().flatten().collect::<Vec<_>>().join(" · ")
    }

    pub fn facts(&self) -> String {
        format!("{} · {}", self.date_display(), self.facts_without_date())
    }
}

#[derive(Debug, Clone)]
pub struct ExerciseWithSets {
    pub exercise_name: String,
    pub sets: Vec<CompletedSetDetail>,
}

fn totals(trainings: i32, volume_kg: f32) -> String {
    let count = if trainings == 1 { "1 Training".into() } else { format!("{trainings} Trainings") };
    match volume_kg {
        v if v >= 1000.0 => format!("{count} · {} t bewegt", format!("{:.1}", v / 1000.0).replace('.', ",")),
        v if v > 0.0 => format!("{count} · {v:.0} kg bewegt"),
        _ => count,
    }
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
        workouts,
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
