use crate::error::AppError;
use crate::dates::parse_day;
use crate::models::{Exercise, User, active_workout::youtube_embed_id};
use crate::progression::{Facet, TrainingDay, progression, trend_points};
use crate::training::{PastSession, PastSet};
use askama::Template;
use axum::{
    Form, Router,
    extract::{Path, State},
    response::{Html, IntoResponse},
    routing::{get, post},
};
use serde::Deserialize;
use sqlx::SqlitePool;
use std::collections::HashMap;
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
    pub exercises: Vec<ExerciseRow>,
    pub current_user: Option<User>,
}

#[derive(Template)]
#[template(path = "exercises/exercise_list_partial.html")]
pub struct ExerciseListPartialTemplate {
    pub exercises: Vec<ExerciseRow>,
}

pub struct ExerciseRow {
    pub exercise: Exercise,
    /// Punkte der Trendlinie, ab zwei Trainings.
    pub trend: Option<String>,
}

/// Ein Training in der Liste unter dem Diagramm.
pub struct TrainingRow {
    pub date: String,
    pub sets: String,
}

#[derive(Template)]
#[template(path = "exercises/progression.html")]
pub struct ExerciseProgressionTemplate {
    pub exercise: Exercise,
    pub video_id: Option<String>,
    pub facets: Vec<Facet>,
    pub trainings: Vec<TrainingRow>,
    pub chart_json: String,
    pub current_user: Option<User>,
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

async fn exercise_rows(pool: &SqlitePool, user: Option<&User>) -> Result<Vec<ExerciseRow>, AppError> {
    let exercises = sqlx::query_as!(Exercise, "SELECT id, name, instructions, video_url, created_at, measure FROM exercises ORDER BY name COLLATE NOCASE")
        .fetch_all(pool)
        .await?;
    let mut trainings = match user {
        Some(user) => trainings_by_exercise(pool, &user.id).await?,
        None => HashMap::new(),
    };
    Ok(exercises
        .into_iter()
        .map(|exercise| ExerciseRow {
            trend: trainings.remove(&exercise.id).and_then(|t| trend_points(&t, exercise.measure == "seconds")),
            exercise,
        })
        .collect())
}

/// Alle abgeschlossenen Trainings eines Nutzers je Übung, ältestes zuerst.
async fn trainings_by_exercise(pool: &SqlitePool, user_id: &str) -> Result<HashMap<String, Vec<TrainingDay>>, AppError> {
    let rows = sqlx::query!(
        r#"SELECT cs.exercise_id, cw.id as training_id, cw.completed_at, cs.weight as "weight: f32", cs.reps as "reps: i32"
           FROM completed_sets cs JOIN completed_workouts cw ON cw.id = cs.active_workout_id
           WHERE cw.user_id = ?
           ORDER BY cs.exercise_id, cw.completed_at, cw.id, cs.completed_at"#,
        user_id
    )
    .fetch_all(pool)
    .await?;

    let mut result: HashMap<String, Vec<TrainingDay>> = HashMap::new();
    let mut last = None;
    for row in rows {
        let Some(day) = parse_day(&row.completed_at) else { continue };
        let trainings = result.entry(row.exercise_id.clone()).or_default();
        let key = Some((row.exercise_id, row.training_id));
        if last != key {
            trainings.push(TrainingDay { day, sets: Vec::new() });
            last = key;
        }
        if let Some(training) = trainings.last_mut() {
            training.sets.push(PastSet { weight: row.weight, reps: row.reps });
        }
    }
    Ok(result)
}

pub async fn list_exercises(
    State(database_pool): State<SqlitePool>,
    session: Session,
) -> Result<impl IntoResponse, AppError> {
    let current_user = get_current_user(&session, &database_pool).await?;
    let exercises = exercise_rows(&database_pool, current_user.as_ref()).await?;

    let template = ExerciseListTemplate {
        exercises,
        current_user,
    };

    Ok(Html(template.render()?).into_response())
}

pub async fn create_exercise(
    State(database_pool): State<SqlitePool>,
    session: Session,
    Form(form_data): Form<CreateExerciseForm>,
) -> Result<impl IntoResponse, AppError> {
    // Validate input
    let name = form_data.name.trim().to_string();
    if name.is_empty() {
        return Err(AppError::BadRequest("Die Übung braucht einen Namen.".to_string()));
    }
    let instructions = form_data.instructions.trim().to_string();
    if instructions.is_empty() {
        return Err(AppError::BadRequest("Die Übung braucht eine Anleitung.".to_string()));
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

    let current_user = get_current_user(&session, &database_pool).await?;
    let exercises = exercise_rows(&database_pool, current_user.as_ref()).await?;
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
        None => return Err(AppError::NotFound("Diese Übung gibt es nicht.".into())),
    };

    let user = current_user.as_ref().ok_or(AppError::Unauthorized)?;

    let trainings = trainings_by_exercise(&database_pool, &user.id).await?.remove(&exercise.id).unwrap_or_default();
    let timed = exercise.measure == "seconds";
    let progression = progression(&trainings, timed);
    // "</script>" kann hier nicht vorkommen: nur Zahlen, Daten und eigene Texte.
    let chart_json = serde_json::to_string(&progression).unwrap_or_default();
    let template = ExerciseProgressionTemplate {
        video_id: exercise.video_url.as_deref().and_then(youtube_embed_id),
        exercise,
        facets: progression.facets,
        trainings: trainings
            .into_iter()
            .rev()
            .map(|t| TrainingRow {
                date: t.day.format("%d.%m.%Y").to_string(),
                sets: PastSession { days_ago: 0, sets: t.sets }.summary(timed),
            })
            .collect(),
        chart_json,
        current_user,
    };

    Ok(Html(template.render()?).into_response())
}

pub fn router() -> Router<SqlitePool> {
    Router::new()
        .route("/exercises", get(list_exercises))
        .route("/exercises", post(create_exercise))
        .route("/exercises/{id}/progression", get(show_exercise_progression))
}
