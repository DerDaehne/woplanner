use crate::error::AppError;
use crate::handlers::workouts::plan_exercises;
use crate::models::{
    ActiveWorkout, ActiveWorkoutView, CompleteSetForm, CompletedSet, CompletedSetDetail,
    CompletedWorkout, FinishTrainingForm, StartWorkoutForm, User, Workout, WorkoutExerciseDetail,
};
use crate::training::{PastSession, PastSet, kg, personal_record, suggest, too_heavy_hint};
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
#[template(path = "live_training/active.html")]
pub struct LiveTrainingTemplate {
    pub active_workout_view: ActiveWorkoutView,
    pub current_exercise_sets: Vec<CompletedSetDetail>,
    /// Vorbelegung des Gewichtsfelds: das zuletzt benutzte, sonst das geplante.
    pub weight_prefill: Option<f32>,
    pub current_user: Option<User>,
    pub is_dashboard: bool,
    pub personal_record: Option<String>,
    pub too_heavy_hint: Option<String>,
    pub next_set: Option<NextSet>,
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

async fn determine_current_exercise(
    database_pool: &SqlitePool,
    active_workout_id: &str,
    workout_id: &str,
) -> Result<Option<WorkoutExerciseDetail>, AppError> {
    for exercise in plan_exercises(database_pool, workout_id).await? {
        let completed_sets_count = sqlx::query_scalar!(
            "SELECT COUNT(*) FROM completed_sets WHERE active_workout_id = ? AND exercise_id = ?",
            active_workout_id,
            exercise.exercise_id
        )
        .fetch_one(database_pool)
        .await
        .unwrap_or(0) as i32;

        if completed_sets_count < exercise.target_sets {
            return Ok(Some(exercise));
        }
    }
    Ok(None)
}

async fn calculate_progress_percent(
    database_pool: &SqlitePool,
    active_workout_id: &str,
    workout_id: &str,
) -> Result<f32, AppError> {
    let total_planned_sets = sqlx::query_scalar!(
        "SELECT COALESCE(SUM(target_sets), 0) FROM workout_exercises WHERE workout_id = ?",
        workout_id
    )
    .fetch_one(database_pool)
    .await? as f32;

    if total_planned_sets == 0.0 {
        return Ok(0.0);
    }

    let completed_sets_count = sqlx::query_scalar!(
        "SELECT COUNT(*) FROM completed_sets WHERE active_workout_id = ?",
        active_workout_id
    )
    .fetch_one(database_pool)
    .await? as f32;

    Ok((completed_sets_count / total_planned_sets * 100.0).min(100.0))
}

/// Die letzten zwei abgeschlossenen Trainings mit dieser Übung, neuestes zuerst.
async fn last_sessions(
    database_pool: &SqlitePool,
    user_id: &str,
    exercise_id: &str,
) -> Result<Vec<PastSession>, AppError> {
    let rows = sqlx::query!(
        r#"SELECT
            cs.active_workout_id as session_id,
            CAST(julianday('now') - julianday(cw.completed_at) AS INTEGER) as "days_ago!: i64",
            cs.weight as "weight: f32",
            cs.reps as "reps: i32"
           FROM completed_sets cs
           JOIN completed_workouts cw ON cw.id = cs.active_workout_id
           WHERE cs.exercise_id = ?1 AND cw.id IN (
               SELECT DISTINCT w.id FROM completed_workouts w
               JOIN completed_sets s ON s.active_workout_id = w.id
               WHERE w.user_id = ?2 AND s.exercise_id = ?1
               ORDER BY w.completed_at DESC LIMIT 2
           )
           ORDER BY cw.completed_at DESC, cs.completed_at"#,
        exercise_id,
        user_id
    )
    .fetch_all(database_pool)
    .await?;

    let mut sessions: Vec<PastSession> = Vec::new();
    let mut current_id = None;
    for row in rows {
        if current_id.as_ref() != Some(&row.session_id) {
            sessions.push(PastSession { days_ago: row.days_ago, sets: Vec::new() });
            current_id = Some(row.session_id);
        }
        if let Some(session) = sessions.last_mut() {
            session.sets.push(PastSet { weight: row.weight, reps: row.reps });
        }
    }
    Ok(sessions)
}

/// Alle Sätze des Nutzers mit dieser Übung, auch aus dem laufenden Training.
async fn all_sets(
    database_pool: &SqlitePool,
    user_id: &str,
    exercise_id: &str,
) -> Result<Vec<PastSet>, AppError> {
    Ok(sqlx::query_as!(
        PastSet,
        r#"SELECT weight as "weight: f32", reps as "reps: i32" FROM completed_sets
           WHERE exercise_id = ?1 AND active_workout_id IN (
               SELECT id FROM completed_workouts WHERE user_id = ?2
               UNION ALL
               SELECT id FROM active_workouts WHERE user_id = ?2
           )"#,
        exercise_id,
        user_id
    )
    .fetch_all(database_pool)
    .await?)
}

async fn owned_weights(database_pool: &SqlitePool, user_id: &str) -> Result<Vec<f32>, AppError> {
    let user = sqlx::query_as!(User, "SELECT * FROM users WHERE id = ?", user_id)
        .fetch_one(database_pool)
        .await?;
    Ok(user.weights())
}

/// Was vor dem Satz auf dem Bildschirm steht.
pub struct NextSet {
    pub last_time: Option<String>,
    pub suggestion: String,
    pub reason: String,
}

pub async fn start_training(
    State(database_pool): State<SqlitePool>,
    session: Session,
    Form(form): Form<StartWorkoutForm>,
) -> Result<impl IntoResponse, AppError> {
    // Validate input
    if form.workout_id.is_empty() {
        return Err(AppError::BadRequest("Workout ID cannot be empty".to_string()));
    }

    let current_user = match get_current_user(&session, &database_pool).await? {
        Some(user) => user,
        None => {
            let mut headers = HeaderMap::new();
            headers.insert("HX-Redirect", HeaderValue::from_static("/users"));
            return Ok((headers, Html("Not logged in".to_string())).into_response());
        }
    };

    // Verify workout exists
    sqlx::query_as!(
        Workout,
        "SELECT id, user_id, name, description, is_active, schedule_type as \"schedule_type!: String\", schedule_day as \"schedule_day: i32\", created_at, updated_at FROM workouts WHERE id = ?",
        form.workout_id
    ).fetch_optional(&database_pool).await?
        .ok_or_else(|| AppError::NotFound(format!("Workout '{}' not found", form.workout_id)))?;

    let existing_active = sqlx::query_as!(
        ActiveWorkout,
        "SELECT * from active_workouts WHERE user_id = ? LIMIT 1",
        current_user.id
    )
    .fetch_optional(&database_pool)
    .await?;

    if let Some(active) = existing_active {
        let mut headers = HeaderMap::new();
        headers.insert(
            "HX-Redirect",
            HeaderValue::from_str(&format!("/live-training/{}", active.id))?,
        );
        return Ok((headers, Html("Redirecting to active training".to_string())).into_response());
    }

    let new_active = ActiveWorkout::new(current_user.id, form.workout_id);

    sqlx::query!(
        "INSERT INTO active_workouts (id, user_id, workout_id, started_at, created_at) VALUES (?, ?, ?, ?, ?)",
        new_active.id,
        new_active.user_id,
        new_active.workout_id,
        new_active.started_at,
        new_active.created_at
    ).execute(&database_pool).await?;

    let mut headers = HeaderMap::new();
    headers.insert(
        "HX-Redirect",
        HeaderValue::from_str(&format!("/live-training/{}", new_active.id))?,
    );
    Ok((headers, Html("Training started!".to_string())).into_response())
}

pub async fn show_live_training(
    Path(active_workout_id): Path<String>,
    State(database_pool): State<SqlitePool>,
    session: Session,
) -> Result<impl IntoResponse, AppError> {
    let current_user = get_current_user(&session, &database_pool).await?;

    let active_workout = sqlx::query_as!(
        ActiveWorkout,
        "SELECT * FROM active_workouts WHERE id = ?",
        active_workout_id
    )
    .fetch_optional(&database_pool)
    .await?;

    let active_workout = match active_workout {
        Some(workout) => workout,
        None => return Err(AppError::NotFound("Active workout not found".to_string())),
    };

    let workout = sqlx::query_as!(
        Workout,
        r#"SELECT
            id, user_id, name, description, is_active, schedule_type as "schedule_type!: String",
            schedule_day as "schedule_day: i32", created_at, updated_at FROM workouts WHERE id = ?"#,
        active_workout.workout_id
    ).fetch_one(&database_pool).await?;

    let current_exercise = determine_current_exercise(
        &database_pool,
        &active_workout_id,
        &active_workout.workout_id,
    )
    .await?;

    let progress_percent = calculate_progress_percent(
        &database_pool,
        &active_workout_id,
        &active_workout.workout_id,
    )
    .await?;

    let total_sets_completed = sqlx::query_scalar!(
        "SELECT COUNT(*) FROM completed_sets WHERE active_workout_id = ?",
        active_workout_id
    )
    .fetch_one(&database_pool)
    .await
    .unwrap_or(0) as i32;

    let current_exercise_sets = if let Some(ref exercise) = current_exercise {
        sqlx::query_as!(
            CompletedSetDetail,
            r#"SELECT
                cs.id,
                cs.set_number as "set_number: i32",
                cs.weight as "weight: f32",
                cs.reps as "reps: i32",
                cs.notes,
                cs.completed_at,
                e.name as exercise_name,
                e.instructions as exercise_instructions
               FROM completed_sets cs
               INNER JOIN exercises e ON cs.exercise_id = e.id
               WHERE cs.active_workout_id = ? AND cs.exercise_id = ?
               ORDER BY cs.completed_at DESC"#,
            active_workout_id,
            exercise.exercise_id
        )
        .fetch_all(&database_pool)
        .await?
    } else {
        Vec::new()
    };

    let mut next_set = None;
    let mut weight_prefill = None;
    if let Some(exercise) = &current_exercise {
        let owned = owned_weights(&database_pool, &active_workout.user_id).await?;
        let sessions = last_sessions(&database_pool, &active_workout.user_id, &exercise.exercise_id).await?;
        let target = exercise.training_target();
        let suggestion = suggest(&sessions, &target, &owned);

        // Neuester Satz zuerst (ORDER BY completed_at DESC).
        weight_prefill = match current_exercise_sets.first() {
            Some(last_set) => last_set.weight,
            None => suggestion.weight,
        };
        let unit = if target.timed { " s" } else { "" };
        let weight = suggestion.weight.map(|w| format!("{} kg × ", kg(w))).unwrap_or_default();
        next_set = Some(NextSet {
            last_time: sessions
                .first()
                .map(|s| format!("vor {} Tagen: {}", s.days_ago, s.summary(target.timed))),
            suggestion: format!("{} Sätze: {weight}{}{unit}", suggestion.sets, suggestion.reps),
            reason: suggestion.reason,
        });
    }

    let active_workout_view = ActiveWorkoutView {
        active_workout,
        workout_name: workout.name,
        total_sets_completed,
        current_exercise,
        progress_percent,
    };

    let personal_record: Option<String> = session.remove("personal_record").await?;
    let too_heavy_hint: Option<String> = session.remove("too_heavy_hint").await?;

    let template = LiveTrainingTemplate {
        active_workout_view,
        current_exercise_sets,
        weight_prefill,
        current_user,
        is_dashboard: false,
        personal_record,
        too_heavy_hint,
        next_set,
    };

    Ok(Html(template.render()?).into_response())
}

pub async fn complete_set(
    Path(active_workout_id): Path<String>,
    State(database_pool): State<SqlitePool>,
    session: Session,
    Form(form): Form<CompleteSetForm>,
) -> Result<impl IntoResponse, AppError> {
    // Validate input
    if form.exercise_id.is_empty() {
        return Err(AppError::BadRequest("Exercise ID cannot be empty".to_string()));
    }
    let measure = sqlx::query_scalar!("SELECT measure FROM exercises WHERE id = ?", form.exercise_id)
        .fetch_optional(&database_pool)
        .await?
        .ok_or_else(|| AppError::NotFound("Exercise not found".to_string()))?;
    let (unit, max) = if measure == "seconds" { ("Seconds", 3600) } else { ("Reps", 100) };
    if !(1..=max).contains(&form.reps) {
        return Err(AppError::BadRequest(format!("{unit} must be between 1 and {max}")));
    }
    if let Some(weight) = form.weight {
        if weight < 0.0 || weight > 10000.0 {
            return Err(AppError::BadRequest("Weight must be between 0 and 10000 kg".to_string()));
        }
    }

    // Get user_id from active workout
    let active_workout = sqlx::query_as!(
        ActiveWorkout,
        "SELECT * FROM active_workouts WHERE id = ?",
        active_workout_id
    )
    .fetch_optional(&database_pool)
    .await?;

    let active_workout = match active_workout {
        Some(workout) => workout,
        None => return Err(AppError::NotFound("Active workout not found".to_string())),
    };

    let earlier_sets = all_sets(&database_pool, &active_workout.user_id, &form.exercise_id).await?;

    let next_set_number = sqlx::query_scalar!(
        "SELECT COALESCE(MAX(set_number), 0) +1
         FROM completed_sets
         WHERE active_workout_id = ? AND exercise_id = ?",
        active_workout_id,
        form.exercise_id
    )
    .fetch_one(&database_pool)
    .await
    .unwrap_or(1) as i32;

    let mut completed_set = CompletedSet::new(
        active_workout_id.clone(),
        form.exercise_id.clone(),
        next_set_number,
        form.weight,
        form.reps,
    );
    // Leere Eingabe ist keine Notiz — sonst landet "" statt NULL in der DB
    // und das Template rendert ein einsames Paar Anführungszeichen.
    completed_set.notes = form.notes.filter(|n| !n.trim().is_empty());

    sqlx::query!(
        "INSERT INTO completed_sets (id, active_workout_id, exercise_id, set_number, weight, reps, notes, completed_at, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        completed_set.id,
        completed_set.active_workout_id,
        completed_set.exercise_id,
        completed_set.set_number,
        completed_set.weight,
        completed_set.reps,
        completed_set.notes,
        completed_set.completed_at,
        completed_set.created_at
    ).execute(&database_pool).await?;

    let set = PastSet { weight: completed_set.weight, reps: completed_set.reps };
    if let Some(record) = personal_record(&earlier_sets, set, measure == "seconds") {
        session.insert("personal_record", record).await?;
    }

    let planned = plan_exercises(&database_pool, &active_workout.workout_id).await?;
    if let Some(exercise) = planned.iter().find(|e| e.exercise_id == form.exercise_id) {
        let owned = owned_weights(&database_pool, &active_workout.user_id).await?;
        if let Some(hint) = too_heavy_hint(set, exercise.training_target().rep_min, &owned) {
            session.insert("too_heavy_hint", hint).await?;
        }
    }

    let mut headers = HeaderMap::new();
    headers.insert(
        "HX-Redirect",
        HeaderValue::from_str(&format!("/live-training/{}", active_workout_id))?,
    );
    Ok((headers, Html("Set completed".to_string())).into_response())
}

pub async fn finish_training(
    Path(active_workout_id): Path<String>,
    State(database_pool): State<SqlitePool>,
    Form(form): Form<FinishTrainingForm>,
) -> Result<impl IntoResponse, AppError> {
    let active_workout = sqlx::query_as!(
        ActiveWorkout,
        "SELECT * FROM active_workouts WHERE id = ?",
        active_workout_id
    )
    .fetch_optional(&database_pool)
    .await?;

    let active_workout = match active_workout {
        Some(workout) => workout,
        None => return Err(AppError::NotFound("Active workout not found".to_string())),
    };

    let total_sets = sqlx::query_scalar!(
        "SELECT COUNT(*) FROM completed_sets WHERE active_workout_id = ?",
        active_workout_id
    )
    .fetch_one(&database_pool)
    .await
    .unwrap_or(0) as i32;

    let total_volume_kg = sqlx::query_scalar!(
        r#"SELECT COALESCE(SUM(weight * reps), 0.0) as "total_volume!: f32"
            FROM completed_sets
            WHERE active_workout_id = ? AND weight IS NOT NULL"#,
        active_workout_id
    )
    .fetch_one(&database_pool)
    .await
    .unwrap_or(0.0);

    // Leere Eingabe ist keine Notiz — siehe complete_set weiter oben.
    let notes = form.notes.filter(|n| !n.trim().is_empty());
    let completed_workout =
        CompletedWorkout::new(active_workout, total_sets, total_volume_kg, notes);

    let mut tx = database_pool.begin().await?;

    sqlx::query!(
        r#"INSERT INTO completed_workouts
            (id, user_id, workout_id, started_at, completed_at, total_duration_minutes, total_sets, total_volume_kg, notes, created_at)
            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
        completed_workout.id,
        completed_workout.user_id,
        completed_workout.workout_id,
        completed_workout.started_at,
        completed_workout.completed_at,
        completed_workout.total_duration_minutes,
        completed_workout.total_sets,
        completed_workout.total_volume_kg,
        completed_workout.notes,
        completed_workout.created_at
    ).execute(&mut *tx).await?;

    sqlx::query!(
        "DELETE FROM active_workouts WHERE id = ?",
        active_workout_id
    )
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    let mut headers = HeaderMap::new();
    headers.insert("HX-Redirect", HeaderValue::from_static("/dashboard"));

    Ok((
        headers,
        Html("Training completed successfully!".to_string()),
    ).into_response())
}

pub fn router() -> Router<SqlitePool> {
    Router::new()
        .route("/start-training", post(start_training))
        .route("/live-training/{id}", get(show_live_training))
        .route("/live-training/{id}/complete-set", post(complete_set))
        .route("/live-training/{id}/finish", post(finish_training))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{TestApp, run_sql, seed_training};

    async fn app(pool: &SqlitePool) -> TestApp {
        seed_training(pool).await;
        TestApp::logged_in_as(router(), pool, "u").await
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn comma_point_zero_and_empty_weight_are_stored(pool: SqlitePool) {
        let app = app(&pool).await;
        for weight in ["7,5", "7.5", "0", ""] {
            let form = format!("exercise_id=e&weight={weight}&reps=8&notes=");
            assert_eq!(app.post("/live-training/a/complete-set", &form).await.status, 200);
        }
        let weights: Vec<Option<f32>> = sqlx::query_scalar("SELECT weight FROM completed_sets ORDER BY set_number")
            .fetch_all(&pool).await.unwrap();
        assert_eq!(weights, [Some(7.5), Some(7.5), None, None]);
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn suggestion_comes_from_the_last_training(pool: SqlitePool) {
        let app = app(&pool).await;
        run_sql(&pool, &[
            "UPDATE users SET available_weights = '10 12.5 15 17.5' WHERE id = 'u'",
            "INSERT INTO completed_workouts VALUES ('old', 'u', 'w', '', strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-337 days'), 40, 2, 0, NULL, '')",
            "INSERT INTO completed_sets VALUES ('s1', 'old', 'e', 1, 17.5, 12, NULL, '2026-01-20T10:00:00Z', '')",
            "INSERT INTO completed_sets VALUES ('s2', 'old', 'e', 2, 17.5, 10, NULL, '2026-01-20T10:05:00Z', '')",
        ]).await;
        let page = app.get("/live-training/a").await.body;
        assert!(page.contains("vor 337 Tagen: 17,5 kg × 12 · 17,5 kg × 10"), "{page}");
        assert!(page.contains("2 Sätze: 12,5 kg × 8"));
        assert!(page.contains(r#"value="12.5""#));
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn first_set_is_no_record_and_a_better_one_is_shown_once(pool: SqlitePool) {
        let app = app(&pool).await;
        app.post("/live-training/a/complete-set", "exercise_id=e&weight=10&reps=8").await;
        assert!(!app.get("/live-training/a").await.body.contains("Neuer PR"));
        app.post("/live-training/a/complete-set", "exercise_id=e&weight=10&reps=9").await;
        assert!(app.get("/live-training/a").await.body.contains("8 → 9 Wdh. mit 10 kg"));
        assert!(!app.get("/live-training/a").await.body.contains("Neuer PR"));
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn last_used_weight_is_prefilled(pool: SqlitePool) {
        let app = app(&pool).await;
        assert!(app.get("/live-training/a").await.body.contains(r#"value="10""#));
        app.post("/live-training/a/complete-set", "exercise_id=e&weight=12,5&reps=8").await;
        assert!(app.get("/live-training/a").await.body.contains(r#"value="12.5""#));
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn long_holds_are_allowed_only_for_timed_exercises(pool: SqlitePool) {
        let app = app(&pool).await;
        assert_eq!(app.post("/live-training/a/complete-set", "exercise_id=p&reps=150").await.status, 200);
        assert_eq!(app.post("/live-training/a/complete-set", "exercise_id=e&reps=150").await.status, 400);
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn failed_finish_keeps_the_training_open(pool: SqlitePool) {
        let app = app(&pool).await;
        // Der zweite Schritt scheitert: das Training darf nicht doppelt existieren.
        run_sql(&pool, &["CREATE TRIGGER no_delete BEFORE DELETE ON active_workouts BEGIN SELECT RAISE(ABORT, 'test'); END"]).await;
        assert_eq!(app.post("/live-training/a/finish", "notes=").await.status, 500);

        let completed: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM completed_workouts")
            .fetch_one(&pool).await.unwrap();
        assert_eq!(completed, 0);
    }
}
