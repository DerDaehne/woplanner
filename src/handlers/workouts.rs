use crate::error::AppError;
use crate::models::{AddExerciseToWorkoutForm, CreateWorkoutForm, MoveExerciseForm, PlanTargetForm, UpdateWorkoutScheduleForm};
use crate::models::{Exercise, User, Workout, WorkoutExercise, WorkoutExerciseDetail};
use crate::workout_yaml::{PlanExercise, WorkoutPlan, filename_for, from_yaml, to_yaml};
use askama::Template;
use axum::{
    Form, Router,
    extract::{Path, State},
    http::{HeaderMap, HeaderValue},
    response::{Html, IntoResponse},
    routing::{get, post},
};
use sqlx::SqlitePool;
use tower_sessions::Session;

#[derive(Template)]
#[template(path = "workouts/list.html")]
pub struct WorkoutListTemplate {
    pub workouts: Vec<Workout>,
    pub current_user: Option<User>,
    pub is_dashboard: bool,
}

#[derive(Template)]
#[template(path = "workouts/detail.html")]
pub struct WorkoutDetailTemplate {
    pub workout: Workout,
    pub exercises: Vec<WorkoutExerciseDetail>,
    pub available_exercises: Vec<Exercise>,
    pub current_user: Option<User>,
    pub is_dashboard: bool,
}

#[derive(Template)]
#[template(path = "workouts/workout_list_partial.html")]
pub struct WorkoutListPartialTemplate {
    pub workouts: Vec<Workout>,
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

/// Die Übungen eines Plans in ihrer Reihenfolge.
pub async fn plan_exercises(
    database_pool: &SqlitePool,
    workout_id: &str,
) -> Result<Vec<WorkoutExerciseDetail>, AppError> {
    Ok(sqlx::query_as!(
        WorkoutExerciseDetail,
        r#"SELECT
            we.id,
            we.position as "position: i32",
            we.target_sets as "target_sets: i32",
            we.target_weight as "target_weight: f32",
            we.rep_min as "rep_min: i32",
            we.rep_max as "rep_max: i32",
            e.measure,
            we.notes,
            e.id as exercise_id,
            e.name as exercise_name,
            e.instructions as exercise_instructions,
            e.video_url as exercise_video_url
        FROM workout_exercises we
        INNER JOIN exercises e ON we.exercise_id = e.id
        WHERE we.workout_id = ?
        ORDER BY we.position ASC"#,
        workout_id
    )
    .fetch_all(database_pool)
    .await?)
}

/// Nur weiter, wenn der Plan dem angemeldeten Nutzer gehört. Fremde Pläne
/// verhalten sich wie nicht vorhandene.
async fn require_own_workout(
    database_pool: &SqlitePool,
    session: &Session,
    workout_id: &str,
) -> Result<(), AppError> {
    let user = get_current_user(session, database_pool).await?.ok_or(AppError::Unauthorized)?;
    sqlx::query_scalar!(
        "SELECT id FROM workouts WHERE id = ? AND user_id = ?",
        workout_id,
        user.id
    )
    .fetch_optional(database_pool)
    .await?
    .map(|_| ())
    .ok_or_else(|| AppError::NotFound(format!("Workout '{workout_id}' not found")))
}

fn redirect_to_workout(workout_id: &str) -> Result<axum::response::Response, AppError> {
    let mut headers = HeaderMap::new();
    headers.insert("HX-Redirect", HeaderValue::from_str(&format!("/workouts/{workout_id}"))?);
    Ok((headers, Html("Saved")).into_response())
}

pub async fn list_workouts(
    State(database_pool): State<SqlitePool>,
    session: Session,
) -> Result<impl IntoResponse, AppError> {
    let current_user = get_current_user(&session, &database_pool).await?;

    let current_user = match current_user {
        Some(user) => user,
        None => {
            let mut headers = HeaderMap::new();
            headers.insert("HX-Redirect", HeaderValue::from_static("/users"));
            return Ok((headers, Html("Not logged in".to_string())).into_response());
        }
    };

    let workouts = sqlx::query_as!(
        Workout,
        r#"SELECT 
            id,
            user_id,
            name,
            description,
            is_active,
            schedule_type as "schedule_type!: String",
            schedule_day as "schedule_day: i32",
            created_at,
            updated_at
            FROM workouts WHERE user_id = ? ORDER BY
            CASE WHEN schedule_type = 'rotation' THEN 0
                WHEN schedule_type = 'weekly' THEN 1
                WHEN schedule_type = 'manual' THEN 3
                ELSE 3 END,
            name ASC"#,
        current_user.id
    )
    .fetch_all(&database_pool)
    .await?;

    let template = WorkoutListTemplate {
        workouts,
        current_user: Some(current_user),
        is_dashboard: false,
    };

    Ok(Html(template.render()?).into_response())
}

pub async fn show_workout(
    Path(workout_id): Path<String>,
    State(database_pool): State<SqlitePool>,
    session: Session,
) -> Result<impl IntoResponse, AppError> {
    let current_user = get_current_user(&session, &database_pool).await?;

    let workout = sqlx::query_as!(
        Workout,
        r#"
        SELECT  
        id,
        user_id,
        name,
        description,
        is_active,
        schedule_type as "schedule_type!: String", 
        schedule_day as "schedule_day: i32",
        created_at,
        updated_at
        FROM workouts WHERE id = ?"#,
        workout_id
    )
    .fetch_optional(&database_pool)
    .await?;

    let workout = match workout {
        Some(w) => w,
        None => return Err(AppError::NotFound(format!("Workout '{}' not found", workout_id))),
    };

    let exercises = plan_exercises(&database_pool, &workout_id).await?;

    let available_exercises = sqlx::query_as!(Exercise, "SELECT id, name, instructions, video_url, created_at, measure FROM exercises ORDER BY name")
        .fetch_all(&database_pool)
        .await?;

    let template = WorkoutDetailTemplate {
        workout,
        exercises,
        available_exercises,
        current_user,
        is_dashboard: false,
    };

    Ok(Html(template.render()?).into_response())
}

/// Plan als YAML zum Herunterladen. Format: Notiz `concept-workout-yaml`.
pub async fn export_workout(
    Path(workout_id): Path<String>,
    State(database_pool): State<SqlitePool>,
    session: Session,
) -> Result<impl IntoResponse, AppError> {
    let current_user = match get_current_user(&session, &database_pool).await? {
        Some(user) => user,
        None => return Err(AppError::Unauthorized),
    };

    let workout = sqlx::query_as!(
        Workout,
        r#"
        SELECT
        id,
        user_id,
        name,
        description,
        is_active,
        schedule_type as "schedule_type!: String",
        schedule_day as "schedule_day: i32",
        created_at,
        updated_at
        FROM workouts WHERE id = ?"#,
        workout_id
    )
    .fetch_optional(&database_pool)
    .await?;

    // Fremde Pläne verhalten sich wie nicht vorhandene — die Existenz eines
    // fremden Plans ist selbst schon eine Auskunft.
    let workout = match workout {
        Some(w) if w.user_id == current_user.id => w,
        _ => return Err(AppError::NotFound(format!("Workout '{}' not found", workout_id))),
    };

    let exercises = plan_exercises(&database_pool, &workout_id).await?;

    let plan = WorkoutPlan {
        name: workout.name.clone(),
        description: workout.description.clone(),
        schedule_type: workout.schedule_type.clone(),
        schedule_day: workout.schedule_day.map(|d| d as i64),
        exercises: exercises
            .into_iter()
            .map(|e| PlanExercise {
                name: e.exercise_name,
                instructions: Some(e.exercise_instructions),
                video_url: e.exercise_video_url,
                sets: e.target_sets as i64,
                reps: e.rep_min.zip(e.rep_max).map(|(min, max)| (min as i64, max as i64)),
                measure: e.measure,
                weight: e.target_weight.map(|w| w as f64),
                notes: e.notes,
            })
            .collect(),
    };

    let mut headers = HeaderMap::new();
    headers.insert(
        "Content-Type",
        HeaderValue::from_static("application/yaml; charset=utf-8"),
    );
    headers.insert(
        "Content-Disposition",
        HeaderValue::from_str(&format!(
            "attachment; filename=\"{}\"",
            filename_for(&workout.name)
        ))
        .unwrap_or(HeaderValue::from_static("attachment; filename=\"workout.yaml\"")),
    );

    Ok((headers, to_yaml(&plan)).into_response())
}

pub async fn create_workout(
    State(database_pool): State<SqlitePool>,
    session: Session,
    Form(form): Form<CreateWorkoutForm>,
) -> Result<impl IntoResponse, AppError> {
    let current_user = match get_current_user(&session, &database_pool).await? {
        Some(user) => user,
        None => return Err(AppError::Unauthorized),
    };

    // Validate input
    let name = form.name.trim().to_string();
    if name.is_empty() {
        return Err(AppError::BadRequest("Workout name cannot be empty".to_string()));
    }
    if name.len() > 100 {
        return Err(AppError::BadRequest("Workout name must be 100 characters or less".to_string()));
    }

    let new_workout = Workout::new(current_user.id.clone(), name, form.description);

    sqlx::query!(
        "INSERT INTO workouts (id, user_id, name, description, is_active, schedule_type, schedule_day, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        new_workout.id,
        new_workout.user_id,
        new_workout.name,
        new_workout.description,
        new_workout.is_active,
        new_workout.schedule_type,
        new_workout.schedule_day,
        new_workout.created_at,
        new_workout.updated_at
    ).execute(&database_pool).await?;

    let workouts = sqlx::query_as!(
        Workout,
        r#"
        SELECT 
        id,
        user_id,
        name,
        description,
        is_active,
        schedule_type as "schedule_type!: String",
        schedule_day as "schedule_day: i32",
        created_at,
        updated_at
        FROM workouts WHERE user_id = ? ORDER BY created_at DESC"#,
        current_user.id
    )
    .fetch_all(&database_pool)
    .await?;

    let template = WorkoutListPartialTemplate { workouts };
    Ok(Html(template.render()?).into_response())
}

#[derive(serde::Deserialize)]
pub struct ImportWorkoutForm {
    pub yaml: String,
}

/// Plan aus YAML anlegen. Format: Notiz `concept-workout-yaml`.
///
/// Erst vollständig prüfen, dann in einer Transaktion schreiben — ein
/// abgebrochener Import darf keinen halben Plan hinterlassen.
pub async fn import_workout(
    State(database_pool): State<SqlitePool>,
    session: Session,
    Form(form): Form<ImportWorkoutForm>,
) -> Result<impl IntoResponse, AppError> {
    let current_user = match get_current_user(&session, &database_pool).await? {
        Some(user) => user,
        None => return Err(AppError::Unauthorized),
    };

    let plan = from_yaml(&form.yaml).map_err(|e| AppError::BadRequest(e.to_string()))?;

    let mut tx = database_pool.begin().await?;
    let workout = write_plan(&mut tx, &current_user.id, &plan).await?;
    tx.commit().await?;

    let mut headers = HeaderMap::new();
    headers.insert(
        "HX-Redirect",
        HeaderValue::from_str(&format!("/workouts/{}", workout.id))
            .unwrap_or(HeaderValue::from_static("/workouts")),
    );
    Ok((headers, Html(format!("Imported '{}'", workout.name))).into_response())
}

/// Den geprüften Plan schreiben. Nimmt eine Verbindung statt des Pools, damit
/// der Aufrufer die Transaktion besitzt — nur so lässt sich prüfen, dass ein
/// Fehler nichts hinterlässt.
pub async fn write_plan(
    conn: &mut sqlx::SqliteConnection,
    user_id: &str,
    plan: &crate::workout_yaml::WorkoutPlan,
) -> Result<Workout, AppError> {
    let mut workout = Workout::new(
        user_id.to_string(),
        plan.name.clone(),
        plan.description.clone(),
    );
    workout.schedule_type = plan.schedule_type.clone();
    workout.schedule_day = plan.schedule_day.map(|d| d as i32);

    sqlx::query!(
        "INSERT INTO workouts (id, user_id, name, description, is_active, schedule_type, schedule_day, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        workout.id,
        workout.user_id,
        workout.name,
        workout.description,
        workout.is_active,
        workout.schedule_type,
        workout.schedule_day,
        workout.created_at,
        workout.updated_at
    )
    .execute(&mut *conn)
    .await?;

    for (index, planned) in plan.exercises.iter().enumerate() {
        let position = index as i32 + 1;

        // Zuordnung über den Namen, ohne Groß-/Kleinschreibung. Ein Modell
        // kennt keine IDs — der Name ist das einzige stabile Merkmal.
        let existing = sqlx::query_scalar!(
            "SELECT id FROM exercises WHERE lower(trim(name)) = lower(trim(?)) LIMIT 1",
            planned.name
        )
        .fetch_optional(&mut *conn)
        .await?;

        let exercise_id = match existing {
            // Vorhandene Übung bleibt unverändert: ein Import ist kein Weg,
            // fremde Anleitungen in die eigene Bibliothek zu schreiben.
            Some(id) => id,
            None => {
                let instructions = planned
                    .instructions
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        AppError::BadRequest(format!(
                            "exercise {position} '{}': unknown exercise, so 'instructions' is required",
                            planned.name
                        ))
                    })?;
                let mut new_exercise = Exercise::new(
                    planned.name.clone(),
                    instructions.to_string(),
                    planned.video_url.clone(),
                );
                new_exercise.measure = planned.measure.clone();
                sqlx::query!(
                    "INSERT INTO exercises (id, name, instructions, video_url, created_at, measure) VALUES (?, ?, ?, ?, ?, ?)",
                    new_exercise.id,
                    new_exercise.name,
                    new_exercise.instructions,
                    new_exercise.video_url,
                    new_exercise.created_at,
                    new_exercise.measure
                )
                .execute(&mut *conn)
                .await?;
                new_exercise.id
            }
        };

        let mut link = WorkoutExercise::new(
            workout.id.clone(),
            exercise_id,
            position,
            planned.sets as i32,
            planned.weight.map(|w| w as f32),
        );
        link.notes = planned.notes.clone();
        (link.rep_min, link.rep_max) = planned
            .reps
            .map(|(min, max)| (min as i32, max as i32))
            .unzip();

        sqlx::query!(
            "INSERT INTO workout_exercises (id, workout_id, exercise_id, position, target_sets, target_weight, rep_min, rep_max, notes, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            link.id,
            link.workout_id,
            link.exercise_id,
            link.position,
            link.target_sets,
            link.target_weight,
            link.rep_min,
            link.rep_max,
            link.notes,
            link.created_at
        )
        .execute(&mut *conn)
        .await?;
    }

    Ok(workout)
}

pub async fn add_exercise_to_workout(
    Path(workout_id): Path<String>,
    State(database_pool): State<SqlitePool>,
    Form(form): Form<AddExerciseToWorkoutForm>,
) -> Result<impl IntoResponse, AppError> {
    // Validate input
    if form.exercise_id.is_empty() {
        return Err(AppError::BadRequest("Exercise ID cannot be empty".to_string()));
    }
    let target = form.target.checked().map_err(AppError::BadRequest)?;

    // Verify workout exists first
    sqlx::query_as!(
        Workout,
        "SELECT id, user_id, name, description, is_active, schedule_type as \"schedule_type!: String\", schedule_day as \"schedule_day: i32\", created_at, updated_at FROM workouts WHERE id = ?",
        workout_id
    ).fetch_optional(&database_pool).await?
        .ok_or_else(|| AppError::NotFound(format!("Workout '{}' not found", workout_id)))?;

    let max_position = sqlx::query_scalar!(
        "SELECT COALESCE(MAX(position), 0) FROM workout_exercises WHERE workout_id = ?",
        workout_id
    )
    .fetch_one(&database_pool)
    .await
    .unwrap_or(0) as i32;

    let new_exercise = WorkoutExercise::new(
        workout_id.clone(),
        form.exercise_id,
        max_position + 1,
        target.target_sets,
        target.target_weight,
    );

    sqlx::query!(
        "INSERT INTO workout_exercises (id, workout_id, exercise_id, position, target_sets, target_weight, rep_min, rep_max, notes, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        new_exercise.id,
        new_exercise.workout_id,
        new_exercise.exercise_id,
        new_exercise.position,
        new_exercise.target_sets,
        new_exercise.target_weight,
        target.rep_min,
        target.rep_max,
        target.notes,
        new_exercise.created_at
    ).execute(&database_pool).await?;

    let mut headers = HeaderMap::new();
    headers.insert(
        "HX-Redirect",
        HeaderValue::from_str(&format!("/workouts/{}", workout_id))?,
    );
    Ok((headers, Html("Exercise added".to_string())).into_response())
}

pub async fn update_plan_exercise(
    Path((workout_id, entry_id)): Path<(String, String)>,
    State(database_pool): State<SqlitePool>,
    session: Session,
    Form(form): Form<PlanTargetForm>,
) -> Result<impl IntoResponse, AppError> {
    require_own_workout(&database_pool, &session, &workout_id).await?;
    let target = form.checked().map_err(AppError::BadRequest)?;

    let updated = sqlx::query!(
        "UPDATE workout_exercises
         SET target_sets = ?, target_weight = ?, rep_min = ?, rep_max = ?, notes = ?
         WHERE id = ? AND workout_id = ?",
        target.target_sets,
        target.target_weight,
        target.rep_min,
        target.rep_max,
        target.notes,
        entry_id,
        workout_id
    )
    .execute(&database_pool)
    .await?;

    if updated.rows_affected() == 0 {
        return Err(AppError::NotFound("Exercise is not part of this workout".to_string()));
    }
    redirect_to_workout(&workout_id)
}

pub async fn remove_plan_exercise(
    Path((workout_id, entry_id)): Path<(String, String)>,
    State(database_pool): State<SqlitePool>,
    session: Session,
) -> Result<impl IntoResponse, AppError> {
    require_own_workout(&database_pool, &session, &workout_id).await?;

    let mut order = plan_order(&database_pool, &workout_id).await?;
    order.retain(|id| *id != entry_id);

    let mut tx = database_pool.begin().await?;
    sqlx::query!(
        "DELETE FROM workout_exercises WHERE id = ? AND workout_id = ?",
        entry_id,
        workout_id
    )
    .execute(&mut *tx)
    .await?;
    write_order(&mut tx, &order).await?;
    tx.commit().await?;

    redirect_to_workout(&workout_id)
}

pub async fn move_plan_exercise(
    Path((workout_id, entry_id)): Path<(String, String)>,
    State(database_pool): State<SqlitePool>,
    session: Session,
    Form(form): Form<MoveExerciseForm>,
) -> Result<impl IntoResponse, AppError> {
    require_own_workout(&database_pool, &session, &workout_id).await?;

    let mut order = plan_order(&database_pool, &workout_id).await?;
    let from = order
        .iter()
        .position(|id| *id == entry_id)
        .ok_or_else(|| AppError::NotFound("Exercise is not part of this workout".to_string()))?;
    let to = match form.direction.as_str() {
        "up" => from.saturating_sub(1),
        "down" => (from + 1).min(order.len() - 1),
        _ => return Err(AppError::BadRequest("Direction must be 'up' or 'down'".to_string())),
    };
    order.swap(from, to);

    let mut tx = database_pool.begin().await?;
    write_order(&mut tx, &order).await?;
    tx.commit().await?;

    redirect_to_workout(&workout_id)
}

async fn plan_order(database_pool: &SqlitePool, workout_id: &str) -> Result<Vec<String>, AppError> {
    Ok(sqlx::query_scalar!(
        "SELECT id FROM workout_exercises WHERE workout_id = ? ORDER BY position",
        workout_id
    )
    .fetch_all(database_pool)
    .await?)
}

/// Positionen lückenlos ab 1 vergeben.
async fn write_order(conn: &mut sqlx::SqliteConnection, order: &[String]) -> Result<(), AppError> {
    for (index, id) in order.iter().enumerate() {
        let position = index as i32 + 1;
        sqlx::query!("UPDATE workout_exercises SET position = ? WHERE id = ?", position, id)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

pub async fn update_workout_schedule(
    Path(workout_id): Path<String>,
    State(database_pool): State<SqlitePool>,
    Form(form): Form<UpdateWorkoutScheduleForm>,
) -> Result<impl IntoResponse, AppError> {
    // Verify workout exists
    sqlx::query_as!(
        Workout,
        "SELECT id, user_id, name, description, is_active, schedule_type as \"schedule_type!: String\", schedule_day as \"schedule_day: i32\", created_at, updated_at FROM workouts WHERE id = ?",
        workout_id
    ).fetch_optional(&database_pool).await?
        .ok_or_else(|| AppError::NotFound(format!("Workout '{}' not found", workout_id)))?;

    let updated_at = chrono::Utc::now().to_rfc3339();
    sqlx::query!(
        "UPDATE workouts SET schedule_type = ?, schedule_day = ?, updated_at = ? WHERE id = ?",
        form.schedule_type,
        form.schedule_day,
        updated_at,
        workout_id
    )
    .execute(&database_pool)
    .await?;

    let mut headers = HeaderMap::new();
    headers.insert(
        "HX-Redirect",
        HeaderValue::from_str(&format!("/workouts/{}", workout_id))?,
    );
    Ok((headers, Html("Schedule updated".to_string())).into_response())
}

pub async fn toggle_workout_active(
    Path(workout_id): Path<String>,
    State(database_pool): State<SqlitePool>,
) -> Result<impl IntoResponse, AppError> {
    let current_status =
        sqlx::query_scalar!("SELECT is_active FROM workouts WHERE id = ?", workout_id)
            .fetch_one(&database_pool)
            .await?;

    let new_status = !current_status.unwrap_or(true);
    let updated_at = chrono::Utc::now().to_rfc3339();
    sqlx::query!(
        "UPDATE workouts SET is_active = ?, updated_at = ? WHERE id = ?",
        new_status,
        updated_at,
        workout_id
    )
    .execute(&database_pool)
    .await?;

    let mut headers = HeaderMap::new();
    headers.insert(
        "HX-Redirect",
        HeaderValue::from_str(&format!("/workouts/{}", workout_id))?,
    );
    Ok((headers, Html("Status updated".to_string())).into_response())
}

pub fn router() -> Router<SqlitePool> {
    Router::new()
        .route("/workouts", get(list_workouts))
        .route("/workouts", post(create_workout))
        .route("/workouts/import", post(import_workout))
        .route("/workouts/{id}", get(show_workout))
        .route("/workouts/{id}/export", get(export_workout))
        .route("/workouts/{id}/exercises", post(add_exercise_to_workout))
        .route("/workouts/{id}/exercises/{entry}", post(update_plan_exercise))
        .route("/workouts/{id}/exercises/{entry}/delete", post(remove_plan_exercise))
        .route("/workouts/{id}/exercises/{entry}/move", post(move_plan_exercise))
        .route("/workouts/{id}/schedule", post(update_workout_schedule))
        .route("/workouts/{id}/toggle", post(toggle_workout_active))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workout_yaml::{PlanExercise, WorkoutPlan};

    fn plan_with_unknown_exercise_last() -> WorkoutPlan {
        WorkoutPlan {
            name: "Kaputter Plan".into(),
            description: None,
            schedule_type: "manual".into(),
            schedule_day: None,
            exercises: vec![
                PlanExercise {
                    name: "Neue Übung mit Anleitung".into(),
                    instructions: Some("Sauber ausführen.".into()),
                    video_url: None,
                    sets: 3,
                    reps: None,
                    measure: "reps".into(),
                    weight: None,
                    notes: None,
                },
                // Unbekannt und ohne Anleitung: bricht ab, nachdem oben
                // bereits Workout, Übung und Zuordnung geschrieben wurden.
                PlanExercise {
                    name: "Unbekannt ohne Anleitung".into(),
                    instructions: None,
                    video_url: None,
                    sets: 3,
                    reps: None,
                    measure: "reps".into(),
                    weight: None,
                    notes: None,
                },
            ],
        }
    }

    async fn counts(pool: &SqlitePool) -> (i32, i32, i32) {
        let workouts = sqlx::query_scalar!(r#"SELECT COUNT(*) as "c!: i32" FROM workouts"#)
            .fetch_one(pool).await.unwrap();
        let exercises = sqlx::query_scalar!(r#"SELECT COUNT(*) as "c!: i32" FROM exercises"#)
            .fetch_one(pool).await.unwrap();
        let links = sqlx::query_scalar!(r#"SELECT COUNT(*) as "c!: i32" FROM workout_exercises"#)
            .fetch_one(pool).await.unwrap();
        (workouts, exercises, links)
    }

    async fn seed_user(pool: &SqlitePool) -> String {
        let id = "test-user".to_string();
        sqlx::query!(
            "INSERT INTO users (id, name, created_at) VALUES (?, ?, ?)",
            id, "Test", "2026-01-01T00:00:00Z"
        ).execute(pool).await.unwrap();
        id
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn failed_import_leaves_nothing_behind(pool: SqlitePool) {
        let user_id = seed_user(&pool).await;
        let before = counts(&pool).await;

        let mut tx = pool.begin().await.unwrap();
        let result = write_plan(&mut tx, &user_id, &plan_with_unknown_exercise_last()).await;
        assert!(result.is_err(), "plan with an unknown exercise must not import");
        // Kein commit: die Transaktion fällt beim Verwerfen zurück.
        drop(tx);

        assert_eq!(counts(&pool).await, before, "a failed import must write nothing");
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn successful_import_writes_plan_exercises_and_order(pool: SqlitePool) {
        let user_id = seed_user(&pool).await;
        let mut plan = plan_with_unknown_exercise_last();
        plan.exercises.pop();
        plan.exercises.push(PlanExercise {
            name: "Zweite Übung".into(),
            instructions: Some("Auch sauber.".into()),
            video_url: None,
            sets: 5,
            reps: None,
            measure: "reps".into(),
            weight: Some(60.0),
            notes: Some("langsam".into()),
        });

        let mut tx = pool.begin().await.unwrap();
        let workout = write_plan(&mut tx, &user_id, &plan).await.unwrap();
        tx.commit().await.unwrap();

        let (workouts, exercises, links) = counts(&pool).await;
        assert_eq!((workouts, exercises, links), (1, 2, 2));

        let positions = sqlx::query!(
            r#"SELECT we.position as "position: i32", e.name
               FROM workout_exercises we JOIN exercises e ON e.id = we.exercise_id
               WHERE we.workout_id = ? ORDER BY we.position"#,
            workout.id
        ).fetch_all(&pool).await.unwrap();

        assert_eq!(positions[0].position, 1);
        assert_eq!(positions[0].name, "Neue Übung mit Anleitung");
        assert_eq!(positions[1].position, 2);
        assert_eq!(positions[1].name, "Zweite Übung");
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn known_exercise_is_reused_and_not_overwritten(pool: SqlitePool) {
        let user_id = seed_user(&pool).await;
        sqlx::query!(
            "INSERT INTO exercises (id, name, instructions, video_url, created_at) VALUES (?, ?, ?, ?, ?)",
            "ex-1", "Bench Press", "Originalanleitung", None::<String>, "2026-01-01T00:00:00Z"
        ).execute(&pool).await.unwrap();

        let plan = WorkoutPlan {
            name: "Plan".into(),
            description: None,
            schedule_type: "manual".into(),
            schedule_day: None,
            exercises: vec![PlanExercise {
                // andere Schreibweise, zusätzliche Leerzeichen
                name: "  bench press  ".into(),
                instructions: Some("Fremde Anleitung".into()),
                video_url: Some("https://example.com".into()),
                sets: 3,
                reps: None,
                measure: "reps".into(),
                weight: None,
                notes: None,
            }],
        };

        let mut tx = pool.begin().await.unwrap();
        write_plan(&mut tx, &user_id, &plan).await.unwrap();
        tx.commit().await.unwrap();

        let row = sqlx::query!(r#"SELECT COUNT(*) as "c!: i32" FROM exercises"#)
            .fetch_one(&pool).await.unwrap();
        assert_eq!(row.c, 1, "a known exercise must not be duplicated");

        let instructions = sqlx::query_scalar!("SELECT instructions FROM exercises WHERE id = 'ex-1'")
            .fetch_one(&pool).await.unwrap();
        assert_eq!(instructions, "Originalanleitung", "import must not overwrite the library");
    }

    use crate::test_support::{TestApp, run_sql, seed_training};

    async fn order(pool: &SqlitePool) -> Vec<(i64, String)> {
        sqlx::query_as("SELECT position, id FROM workout_exercises WHERE workout_id = 'w' ORDER BY position")
            .fetch_all(pool).await.unwrap()
    }

    async fn app_with_three_exercises(pool: &SqlitePool) -> TestApp {
        seed_training(pool).await;
        run_sql(pool, &[
            "INSERT INTO workout_exercises (id, workout_id, exercise_id, position, target_sets, created_at) VALUES ('x2', 'w', 'p', 2, 3, '')",
            "INSERT INTO workout_exercises (id, workout_id, exercise_id, position, target_sets, created_at) VALUES ('x3', 'w', 'e', 3, 3, '')",
        ]).await;
        TestApp::logged_in_as(router(), pool, "u").await
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn plan_exercise_can_be_edited_and_is_shown(pool: SqlitePool) {
        let app = app_with_three_exercises(&pool).await;
        let reply = app.post("/workouts/w/exercises/x2", "target_sets=2&target_weight=&rep_min=20&rep_max=40&notes=").await;
        assert_eq!(reply.status, 200, "{}", reply.body);
        assert!(app.get("/workouts/w").await.body.contains("Target 20–40 s"));
        assert_eq!(app.post("/workouts/w/exercises/x2", "target_sets=2&rep_min=12&rep_max=8").await.status, 400);
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn exercise_is_added_with_empty_optional_fields(pool: SqlitePool) {
        let app = app_with_three_exercises(&pool).await;
        let reply = app.post("/workouts/w/exercises", "exercise_id=e&target_sets=3&target_weight=7,5&rep_min=&rep_max=&notes=").await;
        assert_eq!(reply.status, 200, "{}", reply.body);
        assert_eq!(order(&pool).await.len(), 4);
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn moving_and_removing_keeps_positions_without_gaps(pool: SqlitePool) {
        let app = app_with_three_exercises(&pool).await;
        app.post("/workouts/w/exercises/x3/move", "direction=up").await;
        app.post("/workouts/w/exercises/we/move", "direction=up").await;
        assert_eq!(order(&pool).await, [(1, "we".into()), (2, "x3".into()), (3, "x2".into())]);
        app.post("/workouts/w/exercises/we/delete", "").await;
        assert_eq!(order(&pool).await, [(1, "x3".into()), (2, "x2".into())]);
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn foreign_plans_cannot_be_edited(pool: SqlitePool) {
        app_with_three_exercises(&pool).await;
        let stranger = TestApp::logged_in_as(router(), &pool, "someone-else").await;
        run_sql(&pool, &["INSERT INTO users (id, name, created_at) VALUES ('someone-else', 'X', '')"]).await;
        assert_eq!(stranger.post("/workouts/w/exercises/we/delete", "").await.status, 404);
        assert_eq!(stranger.post("/workouts/w/exercises/we", "target_sets=1").await.status, 404);
        assert_eq!(order(&pool).await.len(), 3);
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn schedule_without_a_day_is_accepted(pool: SqlitePool) {
        let app = app_with_three_exercises(&pool).await;
        assert_eq!(app.post("/workouts/w/schedule", "schedule_type=rotation&schedule_day=").await.status, 200);
    }
}
