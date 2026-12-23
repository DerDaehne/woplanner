use crate::error::AppError;
use crate::models::{Exercise, User};
use askama::Template;
use axum::{
    Form, Router,
    extract::{Path, State},
    response::{Html, IntoResponse},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use tower_sessions::Session;

#[derive(Debug, Deserialize)]
pub struct CreateExerciseForm {
    pub name: String,
    pub instructions: String,
    pub video_url: Option<String>,
    /// Checkbox: angekreuzt heißt, die Übung zählt Sekunden.
    pub timed: Option<String>,
}

#[derive(Template)]
#[template(path = "exercises/list.html")]
pub struct ExerciseListTemplate {
    pub exercises: Vec<Exercise>,
    pub current_user: Option<User>,
    pub is_dashboard: bool,
}

#[derive(Template)]
#[template(path = "exercises/exercise_list_partial.html")]
pub struct ExerciseListPartialTemplate {
    pub exercises: Vec<Exercise>,
}

#[derive(Debug, Serialize)]
pub struct ProgressionDataPoint {
    pub date: String,
    pub weight: Option<f32>,
    pub reps: i32,
    pub volume: Option<f32>,
    pub set_number: i32,
}

/// RFC-3339 aus der Datenbank auf ein lesbares Datum kürzen.
/// Nicht parsebare Werte fallen weg statt roh zu erscheinen.
fn format_date(raw: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(raw)
        .map(|d| d.format("%b %d, %Y").to_string())
        .unwrap_or_default()
}

#[derive(Template)]
#[template(path = "exercises/progression.html")]
pub struct ExerciseProgressionTemplate {
    pub exercise: Exercise,
    pub progression_data: Vec<ProgressionDataPoint>,
    pub progression_data_json: String, // JSON string for JavaScript
    pub current_user: Option<User>,
    pub is_dashboard: bool,
}

async fn get_current_user(session: &Session, pool: &SqlitePool) -> Result<Option<User>, AppError> {
    if let Ok(Some(user_id)) = session.get::<String>("current_user_id").await {
        let user = sqlx::query_as!(User, "SELECT * FROM users WHERE id = ?", user_id)
            .fetch_optional(pool)
            .await?;
        Ok(user)
    } else {
        Ok(None)
    }
}

pub async fn list_exercises(
    State(database_pool): State<SqlitePool>,
    session: Session,
) -> Result<impl IntoResponse, AppError> {
    let exercises = sqlx::query_as!(Exercise, "SELECT id, name, instructions, video_url, created_at, measure FROM exercises ORDER BY name")
        .fetch_all(&database_pool)
        .await?;

    let current_user = get_current_user(&session, &database_pool).await?;

    let template = ExerciseListTemplate {
        exercises,
        current_user,
        is_dashboard: false,
    };

    Ok(Html(template.render()?).into_response())
}

pub async fn create_exercise(
    State(database_pool): State<SqlitePool>,
    Form(form_data): Form<CreateExerciseForm>,
) -> Result<impl IntoResponse, AppError> {
    // Validate input
    let name = form_data.name.trim().to_string();
    if name.is_empty() {
        return Err(AppError::BadRequest("Exercise name cannot be empty".to_string()));
    }
    let instructions = form_data.instructions.trim().to_string();
    if instructions.is_empty() {
        return Err(AppError::BadRequest("Instructions cannot be empty".to_string()));
    }

    // Normalize empty string to None for video_url
    let video_url = form_data.video_url.filter(|url| !url.trim().is_empty());
    let mut new_exercise = Exercise::new(name, instructions, video_url);
    if form_data.timed.is_some() {
        new_exercise.measure = "seconds".to_string();
    }

    sqlx::query!(
        "INSERT INTO exercises (id, name, instructions, video_url, created_at, measure) VALUES (?, ?, ?, ?, ?, ?)",
        new_exercise.id,
        new_exercise.name,
        new_exercise.instructions,
        new_exercise.video_url,
        new_exercise.created_at,
        new_exercise.measure
    )
    .execute(&database_pool)
    .await?;

    let exercises = sqlx::query_as!(Exercise, "SELECT id, name, instructions, video_url, created_at, measure FROM exercises ORDER BY name")
        .fetch_all(&database_pool)
        .await?;

    let template = ExerciseListPartialTemplate { exercises };
    Ok(Html(template.render()?).into_response())
}

pub async fn show_exercise_progression(
    Path(exercise_id): Path<String>,
    State(database_pool): State<SqlitePool>,
    session: Session,
) -> Result<impl IntoResponse, AppError> {
    let current_user = get_current_user(&session, &database_pool).await?;

    // Get the exercise
    let exercise = sqlx::query_as!(
        Exercise,
        "SELECT id, name, instructions, video_url, created_at, measure FROM exercises WHERE id = ?",
        exercise_id
    )
    .fetch_optional(&database_pool)
    .await?;

    let exercise = match exercise {
        Some(ex) => ex,
        None => return Err(AppError::NotFound("Exercise not found".to_string())),
    };

    let user_id = match &current_user {
        Some(user) => &user.id,
        None => return Err(AppError::Unauthorized),
    };

    let progression_data = sqlx::query!(
        r#"SELECT
            cs.completed_at as date,
            cs.weight as "weight: f32",
            cs.reps as "reps: i32",
            cs.set_number as "set_number: i32",
            cs.exercise_id
           FROM completed_sets cs
           LEFT JOIN active_workouts aw ON cs.active_workout_id = aw.id
           LEFT JOIN completed_workouts cw ON cs.active_workout_id = cw.id
           WHERE cs.exercise_id = ? AND (aw.user_id = ? OR cw.user_id = ?)
           ORDER BY cs.completed_at DESC
           LIMIT 50"#,
        exercise_id,
        user_id,
        user_id
    )
    .fetch_all(&database_pool)
    .await?;

    let progression_data_vec: Vec<ProgressionDataPoint> = progression_data
        .into_iter()
        .map(|row| ProgressionDataPoint {
            // In Rust formatieren, nicht roh durchreichen: die Spalte enthält
            // RFC-3339 mit Nanosekunden, das stand so in der Zeile
            // ("2025-11-06T13:27:24.856992504+00:00").
            date: format_date(&row.date),
            weight: row.weight,
            reps: row.reps,
            volume: row.weight.map(|w| w * row.reps as f32),
            set_number: row.set_number,
        })
        .collect();

    // Serialize to JSON for JavaScript consumption
    let progression_data_json = serde_json::to_string(&progression_data_vec)
        .unwrap_or_else(|_| "[]".to_string());

    let template = ExerciseProgressionTemplate {
        exercise,
        progression_data: progression_data_vec,
        progression_data_json,
        current_user,
        is_dashboard: false,
    };

    Ok(Html(template.render()?).into_response())
}

pub fn router() -> Router<SqlitePool> {
    Router::new()
        .route("/exercises", get(list_exercises))
        .route("/exercises", post(create_exercise))
        .route("/exercises/{id}/progression", get(show_exercise_progression))
}
