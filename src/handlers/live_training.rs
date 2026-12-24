use crate::error::AppError;
use crate::handlers::workouts::plan_exercises;
use crate::models::{
    ActiveWorkout, CompleteSetForm, CompletedSet, CompletedSetDetail, CompletedWorkout,
    FinishTrainingForm, SetForm, StartWorkoutForm, User, WorkoutExerciseDetail,
};
use crate::training::{PastSession, PastSet, amount, kg, ladder, personal_record, suggest, too_heavy_hint};
use askama::Template;
use axum::{
    Form, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use tower_sessions::Session;

#[derive(Template)]
#[template(path = "live_training/active.html")]
pub struct LiveTrainingTemplate {
    /// Unter dieser Adresse zeigt ein Neuladen dieselbe Übung.
    pub address: String,
    pub training: ActiveWorkout,
    pub workout_name: String,
    pub entries: Vec<PlanEntry>,
    /// `None`, wenn alle Sätze geschafft sind und nichts gewählt ist.
    pub current: Option<PlanEntry>,
    /// Sätze der gewählten Übung, neuester zuerst.
    pub sets: Vec<CompletedSetDetail>,
    pub sets_done: i32,
    pub sets_planned: i32,
    pub any_sets: bool,
    /// Vorbelegung: das zuletzt benutzte Gewicht, sonst der Vorschlag.
    pub weight_prefill: String,
    pub reps_prefill: i32,
    /// Der nächste Satz, groß: "82,5 kg × 8".
    pub goal: String,
    /// Wählbare Gewichte für + und −, mit Leerzeichen getrennt.
    pub weight_steps: String,
    pub rest_seconds: i64,
    pub rest: Option<Rest>,
    pub current_user: Option<User>,
    pub personal_record: Option<String>,
    pub too_heavy_hint: Option<String>,
    pub next_set: Option<NextSet>,
    /// Gerade gelöschter Satz, solange „rückgängig“ angeboten wird.
    pub removed_set: Option<String>,
}

/// Ein gelöschter Satz in der Session, damit er vollständig zurückkommen kann.
#[derive(Serialize, Deserialize)]
struct RemovedSet {
    id: String,
    active_workout_id: String,
    exercise_id: String,
    workout_exercise_id: Option<String>,
    set_number: i64,
    weight: Option<f64>,
    reps: i64,
    notes: Option<String>,
    completed_at: String,
    created_at: String,
}

/// Ein Eintrag im Plan und wie viele Sätze davon geschafft sind.
#[derive(Clone)]
pub struct PlanEntry {
    pub plan: WorkoutExerciseDetail,
    pub done: i32,
    pub is_current: bool,
}

impl PlanEntry {
    pub fn is_done(&self) -> bool {
        self.done >= self.plan.target_sets
    }
}

/// Pause nach dem letzten Satz. Negativ heißt: schon vorbei.
pub struct Rest {
    pub set_id: String,
    pub seconds_left: i64,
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

/// Das laufende Training, wenn es dem angemeldeten Nutzer gehört.
async fn own_training(
    database_pool: &SqlitePool,
    session: &Session,
    training_id: &str,
) -> Result<(ActiveWorkout, User), AppError> {
    let user = get_current_user(session, database_pool).await?.ok_or(AppError::Unauthorized)?;
    let training = sqlx::query_as!(
        ActiveWorkout,
        "SELECT * FROM active_workouts WHERE id = ? AND user_id = ?",
        training_id,
        user.id
    )
    .fetch_optional(database_pool)
    .await?
    .ok_or_else(|| AppError::NotFound("Dieses Training läuft nicht mehr.".into()))?;
    Ok((training, user))
}

async fn plan_with_progress(
    database_pool: &SqlitePool,
    training: &ActiveWorkout,
) -> Result<Vec<PlanEntry>, AppError> {
    let counts = sqlx::query!(
        r#"SELECT workout_exercise_id as "entry_id!", COUNT(*) as "done!: i32" FROM completed_sets
           WHERE active_workout_id = ? AND workout_exercise_id IS NOT NULL
           GROUP BY workout_exercise_id"#,
        training.id
    )
    .fetch_all(database_pool)
    .await?;
    let plan = plan_exercises(database_pool, &training.workout_id).await?;
    Ok(plan
        .into_iter()
        .map(|plan| PlanEntry {
            done: counts.iter().find(|c| c.entry_id == plan.id).map_or(0, |c| c.done),
            plan,
            is_current: false,
        })
        .collect())
}

/// Die gewählte Übung, sonst die erste mit offenen Sätzen.
fn mark_current(entries: &mut [PlanEntry], wanted: Option<&str>) -> Option<PlanEntry> {
    let index = entries
        .iter()
        .position(|e| wanted == Some(e.plan.id.as_str()))
        .or_else(|| entries.iter().position(|e| !e.is_done()))?;
    entries[index].is_current = true;
    Some(entries[index].clone())
}

fn go_to(address: &str) -> Result<Response, AppError> {
    let mut headers = HeaderMap::new();
    headers.insert("HX-Redirect", HeaderValue::from_str(address)?);
    Ok((headers, Html("")).into_response())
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

/// Was vor dem Satz auf dem Bildschirm steht.
pub struct NextSet {
    /// "letztes Mal, satz 3: 80 kg × 7"
    pub last_time: Option<String>,
    /// Steht vor der Begründung. Ab dem zweiten Satz folgt das Feld dem letzten
    /// Satz, dann ist nur noch die Zahl der Sätze zu erklären.
    pub question: Option<String>,
    /// Weniger Sätze als im Plan: dann muss die Begründung sichtbar sein.
    pub fewer_sets: bool,
    pub reason: String,
}

pub async fn start_training(
    State(database_pool): State<SqlitePool>,
    session: Session,
    Form(form): Form<StartWorkoutForm>,
) -> Result<Response, AppError> {
    let user = get_current_user(&session, &database_pool).await?.ok_or(AppError::Unauthorized)?;

    let running = sqlx::query_scalar!("SELECT id FROM active_workouts WHERE user_id = ? LIMIT 1", user.id)
        .fetch_optional(&database_pool)
        .await?;
    if let Some(id) = running {
        return go_to(&format!("/live-training/{id}"));
    }

    sqlx::query_scalar!("SELECT id FROM workouts WHERE id = ? AND user_id = ?", form.workout_id, user.id)
        .fetch_optional(&database_pool)
        .await?
        .ok_or_else(|| AppError::NotFound("Diesen Plan gibt es nicht.".into()))?;

    let training = ActiveWorkout::new(user.id, form.workout_id);
    sqlx::query!(
        "INSERT INTO active_workouts (id, user_id, workout_id, started_at, created_at) VALUES (?, ?, ?, ?, ?)",
        training.id,
        training.user_id,
        training.workout_id,
        training.started_at,
        training.created_at
    )
    .execute(&database_pool)
    .await?;
    go_to(&format!("/live-training/{}", training.id))
}

#[derive(Deserialize)]
pub struct Choice {
    /// Gewählter Planeintrag.
    pub uebung: Option<String>,
}

pub async fn show_live_training(
    Path(training_id): Path<String>,
    Query(choice): Query<Choice>,
    State(database_pool): State<SqlitePool>,
    session: Session,
) -> Result<Response, AppError> {
    let (training, user) = own_training(&database_pool, &session, &training_id).await?;
    training_page(&database_pool, &session, training, user, choice.uebung.as_deref()).await
}

/// Die ganze Seite. Auch die Antwort auf jede Änderung an einem Satz, damit der
/// Browser ohne zweite Anfrage weiß, wie es weitergeht.
async fn training_page(
    database_pool: &SqlitePool,
    session: &Session,
    training: ActiveWorkout,
    user: User,
    wanted: Option<&str>,
) -> Result<Response, AppError> {
    let workout_name = sqlx::query_scalar!("SELECT name FROM workouts WHERE id = ?", training.workout_id)
        .fetch_one(database_pool)
        .await?;

    let mut entries = plan_with_progress(database_pool, &training).await?;
    let current = mark_current(&mut entries, wanted);
    let sets_planned = entries.iter().map(|e| e.plan.target_sets).sum();
    // Zusatzsätze gleichen keine ausgelassenen aus.
    let sets_done = entries.iter().map(|e| e.done.min(e.plan.target_sets)).sum();
    let any_sets = entries.iter().any(|e| e.done > 0);

    let entry_id = current.as_ref().map(|e| e.plan.id.clone());
    let sets = sqlx::query_as!(
        CompletedSetDetail,
        r#"SELECT cs.id, cs.weight as "weight: f32", cs.reps as "reps: i32", e.measure, cs.notes
           FROM completed_sets cs JOIN exercises e ON e.id = cs.exercise_id
           WHERE cs.active_workout_id = ? AND cs.workout_exercise_id = ?
           ORDER BY cs.set_number DESC, cs.completed_at DESC"#,
        training.id,
        entry_id
    )
    .fetch_all(database_pool)
    .await?;

    let mut next_set = None;
    let mut weight_prefill = String::new();
    let mut reps_prefill = 0;
    let mut goal = String::new();
    if let Some(entry) = &current {
        let sessions = last_sessions(database_pool, &user.id, &entry.plan.exercise_id).await?;
        let target = entry.plan.training_target();
        let suggestion = suggest(&sessions, &target, &user.weights());
        let weight = sets.first().map_or(suggestion.weight, |last| last.weight);
        weight_prefill = weight.map(kg).unwrap_or_default();
        reps_prefill = suggestion.reps;
        goal = amount(weight, reps_prefill, target.timed);

        let fewer_sets = suggestion.sets < target.sets;
        let what = [
            fewer_sets.then(|| format!("nur {} Sätze", suggestion.sets)),
            sets.is_empty().then(|| amount(suggestion.weight, suggestion.reps, target.timed)),
        ];
        let what: Vec<String> = what.into_iter().flatten().collect();
        next_set = Some(NextSet {
            last_time: sessions.first().map(|last| match last.sets.get(sets.len()) {
                Some(set) => format!("letztes Mal, satz {}: {}", sets.len() + 1, amount(set.weight, set.reps, target.timed)),
                None if last.sets.len() == 1 => "letztes Mal: 1 Satz".into(),
                None => format!("letztes Mal: {} Sätze", last.sets.len()),
            }),
            question: (!what.is_empty()).then(|| format!("warum {}", what.join(", "))),
            fewer_sets,
            reason: suggestion.reason,
        });
    }

    let template = LiveTrainingTemplate {
        address: match wanted.zip(entry_id) {
            Some((_, entry)) => format!("/live-training/{}?uebung={entry}", training.id),
            None => format!("/live-training/{}", training.id),
        },
        goal,
        weight_steps: ladder(&user.weights()).iter().map(f32::to_string).collect::<Vec<_>>().join(" "),
        rest_seconds: user.rest_seconds,
        rest: rest_after_last_set(database_pool, &training.id, user.rest_seconds).await?,
        personal_record: session.remove("personal_record").await?,
        too_heavy_hint: session.remove("too_heavy_hint").await?,
        removed_set: session.remove("removed_notice").await?,
        current_user: Some(user),
        training,
        workout_name,
        entries,
        current,
        sets,
        sets_done,
        sets_planned,
        any_sets,
        weight_prefill,
        reps_prefill,
        next_set,
    };
    Ok(Html(template.render()?).into_response())
}

async fn rest_after_last_set(
    database_pool: &SqlitePool,
    training_id: &str,
    rest_seconds: i64,
) -> Result<Option<Rest>, AppError> {
    /// So lange lässt sich eine abgelaufene Pause noch verlängert haben.
    const FORGET_AFTER_SECONDS: i64 = 900;
    if rest_seconds == 0 {
        return Ok(None);
    }
    let last = sqlx::query!(
        "SELECT id, completed_at FROM completed_sets WHERE active_workout_id = ? ORDER BY completed_at DESC LIMIT 1",
        training_id
    )
    .fetch_optional(database_pool)
    .await?;
    Ok(last.and_then(|set| {
        let completed = crate::dates::parse(&set.completed_at)?;
        let since = (time::OffsetDateTime::now_utc() - completed).whole_seconds();
        (since < rest_seconds + FORGET_AFTER_SECONDS)
            .then(|| Rest { set_id: set.id, seconds_left: rest_seconds - since })
    }))
}

pub async fn complete_set(
    Path(training_id): Path<String>,
    State(database_pool): State<SqlitePool>,
    session: Session,
    Form(form): Form<CompleteSetForm>,
) -> Result<Response, AppError> {
    let (training, user) = own_training(&database_pool, &session, &training_id).await?;
    let entries = plan_with_progress(&database_pool, &training).await?;
    let entry = entries
        .iter()
        .find(|e| e.plan.id == form.entry_id)
        .ok_or_else(|| AppError::NotFound("Diese Übung steht nicht im Plan.".into()))?;
    let timed = entry.plan.is_timed();
    let set = form.set.checked(timed).map_err(AppError::BadRequest)?;

    let earlier_sets = all_sets(&database_pool, &user.id, &entry.plan.exercise_id).await?;
    let set_number = sqlx::query_scalar!(
        r#"SELECT COALESCE(MAX(set_number), 0) + 1 as "next!: i32" FROM completed_sets
           WHERE active_workout_id = ? AND workout_exercise_id = ?"#,
        training_id,
        entry.plan.id
    )
    .fetch_one(&database_pool)
    .await?;
    let mut completed = CompletedSet::new(
        training_id.clone(),
        entry.plan.exercise_id.clone(),
        set_number,
        set.weight,
        set.reps,
    );
    if let Some(id) = form.set_id.as_deref().and_then(|id| uuid::Uuid::parse_str(id).ok()) {
        completed.id = id.to_string();
    }
    let is_new = sqlx::query_scalar!("SELECT id FROM completed_sets WHERE id = ?", completed.id)
        .fetch_optional(&database_pool)
        .await?
        .is_none();

    // Noch einmal gesendet, weil die Antwort ausblieb: es gelten die letzten Werte.
    sqlx::query!(
        "INSERT INTO completed_sets (id, active_workout_id, exercise_id, workout_exercise_id, set_number, weight, reps, notes, completed_at, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (id) DO UPDATE SET weight = excluded.weight, reps = excluded.reps
         WHERE active_workout_id = excluded.active_workout_id AND workout_exercise_id = excluded.workout_exercise_id",
        completed.id,
        completed.active_workout_id,
        completed.exercise_id,
        entry.plan.id,
        completed.set_number,
        completed.weight,
        completed.reps,
        set.notes,
        completed.completed_at,
        completed.created_at
    )
    .execute(&database_pool)
    .await?;

    let done = PastSet { weight: completed.weight, reps: completed.reps };
    if is_new && let Some(record) = personal_record(&earlier_sets, done, timed) {
        session.insert("personal_record", record).await?;
    }
    if let Some(hint) = too_heavy_hint(done, entry.plan.training_target().rep_min, &user.weights()) {
        session.insert("too_heavy_hint", hint).await?;
    }

    // Bei der gewählten Übung bleiben, bis ihre Sätze voll sind.
    let is_open = entry.done + i32::from(is_new) < entry.plan.target_sets;
    training_page(&database_pool, &session, training, user, is_open.then_some(entry.plan.id.as_str())).await
}

/// Planeintrag des Satzes, und ob er Sekunden zählt.
async fn entry_of_set(
    database_pool: &SqlitePool,
    training_id: &str,
    set_id: &str,
) -> Result<(String, bool), AppError> {
    let set = sqlx::query!(
        r#"SELECT cs.workout_exercise_id, e.measure FROM completed_sets cs
           JOIN exercises e ON e.id = cs.exercise_id
           WHERE cs.id = ? AND cs.active_workout_id = ?"#,
        set_id,
        training_id
    )
    .fetch_optional(database_pool)
    .await?
    .ok_or_else(|| AppError::NotFound("Diesen Satz gibt es nicht mehr.".into()))?;
    Ok((set.workout_exercise_id.unwrap_or_default(), set.measure == "seconds"))
}

pub async fn update_set(
    Path((training_id, set_id)): Path<(String, String)>,
    State(database_pool): State<SqlitePool>,
    session: Session,
    Form(form): Form<SetForm>,
) -> Result<Response, AppError> {
    let (training, user) = own_training(&database_pool, &session, &training_id).await?;
    let (entry, timed) = entry_of_set(&database_pool, &training_id, &set_id).await?;
    let set = form.checked(timed).map_err(AppError::BadRequest)?;
    sqlx::query!(
        "UPDATE completed_sets SET weight = ?, reps = ?, notes = ? WHERE id = ?",
        set.weight,
        set.reps,
        set.notes,
        set_id
    )
    .execute(&database_pool)
    .await?;
    training_page(&database_pool, &session, training, user, Some(&entry)).await
}

pub async fn delete_set(
    Path((training_id, set_id)): Path<(String, String)>,
    State(database_pool): State<SqlitePool>,
    session: Session,
) -> Result<Response, AppError> {
    let (training, user) = own_training(&database_pool, &session, &training_id).await?;
    let (entry, timed) = entry_of_set(&database_pool, &training_id, &set_id).await?;
    let removed = sqlx::query_as!(
        RemovedSet,
        r#"SELECT id, active_workout_id, exercise_id, workout_exercise_id, set_number, weight, reps, notes, completed_at, created_at
           FROM completed_sets WHERE id = ?"#,
        set_id
    )
    .fetch_one(&database_pool)
    .await?;
    let shown = CompletedSetDetail {
        id: String::new(),
        weight: removed.weight.map(|w| w as f32),
        reps: removed.reps as i32,
        measure: if timed { "seconds" } else { "reps" }.into(),
        notes: None,
    };
    session.insert("removed_set", &removed).await?;
    session.insert("removed_notice", shown.display()).await?;
    sqlx::query!("DELETE FROM completed_sets WHERE id = ?", set_id).execute(&database_pool).await?;
    training_page(&database_pool, &session, training, user, Some(&entry)).await
}

/// Den zuletzt gelöschten Satz unverändert zurückholen.
pub async fn restore_set(
    Path(training_id): Path<String>,
    State(database_pool): State<SqlitePool>,
    session: Session,
) -> Result<Response, AppError> {
    let (training, user) = own_training(&database_pool, &session, &training_id).await?;
    let set = session
        .remove::<RemovedSet>("removed_set")
        .await?
        .filter(|set| set.active_workout_id == training_id)
        .ok_or_else(|| AppError::NotFound("Es gibt nichts zurückzuholen.".into()))?;
    sqlx::query!(
        "INSERT INTO completed_sets (id, active_workout_id, exercise_id, workout_exercise_id, set_number, weight, reps, notes, completed_at, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        set.id,
        set.active_workout_id,
        set.exercise_id,
        set.workout_exercise_id,
        set.set_number,
        set.weight,
        set.reps,
        set.notes,
        set.completed_at,
        set.created_at
    )
    .execute(&database_pool)
    .await?;
    let (entry, _) = entry_of_set(&database_pool, &training_id, &set.id).await?;
    training_page(&database_pool, &session, training, user, Some(&entry)).await
}

/// Training ohne Spur beenden: Sätze und Training verschwinden.
pub async fn discard_training(
    Path(training_id): Path<String>,
    State(database_pool): State<SqlitePool>,
    session: Session,
) -> Result<Response, AppError> {
    own_training(&database_pool, &session, &training_id).await?;
    let mut tx = database_pool.begin().await?;
    sqlx::query!("DELETE FROM completed_sets WHERE active_workout_id = ?", training_id).execute(&mut *tx).await?;
    sqlx::query!("DELETE FROM active_workouts WHERE id = ?", training_id).execute(&mut *tx).await?;
    tx.commit().await?;
    go_to("/dashboard")
}

pub async fn finish_training(
    Path(training_id): Path<String>,
    State(database_pool): State<SqlitePool>,
    session: Session,
    Form(form): Form<FinishTrainingForm>,
) -> Result<Response, AppError> {
    let (training, _) = own_training(&database_pool, &session, &training_id).await?;
    let totals = sqlx::query!(
        r#"SELECT COUNT(*) as "sets!: i32", COALESCE(SUM(weight * reps), 0.0) as "volume!: f32"
           FROM completed_sets WHERE active_workout_id = ?"#,
        training_id
    )
    .fetch_one(&database_pool)
    .await?;
    if totals.sets == 0 {
        return Err(AppError::BadRequest("Noch kein Satz eingetragen. Verwirf das Training stattdessen.".into()));
    }

    // Leere Eingabe ist keine Notiz.
    let notes = form.notes.filter(|n| !n.trim().is_empty());
    let completed = CompletedWorkout::new(training, totals.sets, totals.volume, notes);

    let mut tx = database_pool.begin().await?;
    sqlx::query!(
        r#"INSERT INTO completed_workouts
            (id, user_id, workout_id, started_at, completed_at, total_duration_minutes, total_sets, total_volume_kg, notes, created_at)
            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
        completed.id,
        completed.user_id,
        completed.workout_id,
        completed.started_at,
        completed.completed_at,
        completed.total_duration_minutes,
        completed.total_sets,
        completed.total_volume_kg,
        completed.notes,
        completed.created_at
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!("DELETE FROM active_workouts WHERE id = ?", training_id).execute(&mut *tx).await?;
    tx.commit().await?;
    go_to("/dashboard")
}

pub fn router() -> Router<SqlitePool> {
    Router::new()
        .route("/start-training", post(start_training))
        .route("/live-training/{id}", get(show_live_training))
        .route("/live-training/{id}/sets", post(complete_set))
        .route("/live-training/{id}/sets/restore", post(restore_set))
        .route("/live-training/{id}/sets/{set}", post(update_set))
        .route("/live-training/{id}/sets/{set}/delete", post(delete_set))
        .route("/live-training/{id}/discard", post(discard_training))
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
            let form = format!("entry_id=we&weight={weight}&reps=8&notes=");
            assert_eq!(app.post("/live-training/a/sets", &form).await.status, 200);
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
            "INSERT INTO completed_sets VALUES ('s1', 'old', 'e', 1, 17.5, 12, NULL, '2026-01-20T10:00:00Z', '', NULL)",
            "INSERT INTO completed_sets VALUES ('s2', 'old', 'e', 2, 17.5, 10, NULL, '2026-01-20T10:05:00Z', '', NULL)",
        ]).await;
        let page = app.get("/live-training/a").await.body;
        assert!(page.contains("letztes Mal, satz 1: 17,5 kg × 12"), "{page}");
        assert!(page.contains("<details open><summary>warum nur 2 Sätze, 12,5 kg × 8"));
        assert!(page.contains(r#"value="12,5""#) && page.contains(">12,5 kg × 8</p>"));

        // Danach folgt das Feld dem letzten Satz, die Begründung nennt kein anderes Gewicht mehr.
        let page = app.post("/live-training/a/sets", "entry_id=we&weight=15&reps=8").await.body;
        assert!(page.contains("letztes Mal, satz 2: 17,5 kg × 10") && page.contains(">15 kg × 8</p>"), "{page}");
        assert!(page.contains("<summary>warum nur 2 Sätze</summary>"));
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn first_set_is_no_record_and_a_better_one_is_shown_once(pool: SqlitePool) {
        let app = app(&pool).await;
        assert!(!app.post("/live-training/a/sets", "entry_id=we&weight=10&reps=8").await.body.contains("neuer rekord"));
        assert!(app.post("/live-training/a/sets", "entry_id=we&weight=10&reps=9").await.body.contains("8 → 9 Wdh. mit 10 kg"));
        assert!(!app.get("/live-training/a").await.body.contains("neuer rekord"));
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn last_used_weight_is_prefilled(pool: SqlitePool) {
        let app = app(&pool).await;
        assert!(app.get("/live-training/a").await.body.contains(r#"value="10""#));
        app.post("/live-training/a/sets", "entry_id=we&weight=12,5&reps=8").await;
        assert!(app.get("/live-training/a").await.body.contains(r#"value="12,5""#));
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn a_set_sent_twice_is_stored_once_and_the_answer_shows_the_next(pool: SqlitePool) {
        let app = app(&pool).await;
        let send = |id: u8, reps: u8| format!("entry_id=we&set_id=00000000-0000-4000-8000-00000000000{id}&weight=10&reps={reps}");
        app.post("/live-training/a/sets", &send(1, 8)).await;
        assert!(app.post("/live-training/a/sets", &send(2, 9)).await.body.contains("satz 3 von 3 fertig"));
        // Die Antwort kam nicht an, die Wiederholungen sind inzwischen berichtigt.
        let again = app.post("/live-training/a/sets", &send(2, 10)).await.body;
        assert!(again.contains("satz 3 von 3 fertig") && again.contains("<b>10 kg × 10</b>"), "{again}");
        assert!(!again.contains("<b>10 kg × 9</b>") && !again.contains("neuer rekord"), "{again}");
        assert!(again.contains(r#"data-address="/live-training/a?uebung=we""#));

        let last = app.post("/live-training/a/sets", &send(3, 9)).await.body;
        assert!(last.contains("Alles geschafft.") && last.contains("fertig · 3 / 3"));
        assert!(last.contains(r#"data-address="/live-training/a""#));
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM completed_sets").fetch_one(&pool).await.unwrap();
        assert_eq!(count, 3);
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn long_holds_are_allowed_only_for_timed_exercises(pool: SqlitePool) {
        let app = app(&pool).await;
        run_sql(&pool, &["INSERT INTO workout_exercises (id, workout_id, exercise_id, position, target_sets, created_at) VALUES ('wp', 'w', 'p', 2, 2, '')"]).await;
        assert_eq!(app.post("/live-training/a/sets", "entry_id=wp&reps=150").await.status, 200);
        assert_eq!(app.post("/live-training/a/sets", "entry_id=we&reps=150").await.status, 400);
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn failed_finish_keeps_the_training_open(pool: SqlitePool) {
        let app = app(&pool).await;
        app.post("/live-training/a/sets", "entry_id=we&weight=10&reps=8").await;
        // Der zweite Schritt scheitert: das Training darf nicht doppelt existieren.
        run_sql(&pool, &["CREATE TRIGGER no_delete BEFORE DELETE ON active_workouts BEGIN SELECT RAISE(ABORT, 'test'); END"]).await;
        assert_eq!(app.post("/live-training/a/finish", "notes=").await.status, 500);

        let completed: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM completed_workouts")
            .fetch_one(&pool).await.unwrap();
        assert_eq!(completed, 0);
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn same_exercise_twice_counts_separately_and_any_can_be_chosen(pool: SqlitePool) {
        let app = app(&pool).await;
        run_sql(&pool, &["INSERT INTO workout_exercises (id, workout_id, exercise_id, position, target_sets, created_at) VALUES ('we2', 'w', 'e', 2, 1, '')"]).await;
        let chosen = app.get("/live-training/a?uebung=we2").await.body;
        assert!(chosen.contains(r#"name="entry_id" value="we2""#));
        app.post("/live-training/a/sets", "entry_id=we2&weight=10&reps=8").await;
        let next = app.get("/live-training/a").await.body;
        assert!(next.contains(r#"name="entry_id" value="we""#));
        assert!(next.contains("0 / 3") && next.contains("1 / 1") && next.contains("1 von 4 sätzen"), "{next}");
        // Ein Zusatzsatz gleicht keinen ausgelassenen aus.
        app.post("/live-training/a/sets", "entry_id=we2&weight=10&reps=8").await;
        assert!(app.get("/live-training/a").await.body.contains("1 von 4 sätzen"));
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn corrected_and_deleted_sets_change_the_records(pool: SqlitePool) {
        let app = app(&pool).await;
        app.post("/live-training/a/sets", "entry_id=we&weight=100&reps=8").await;
        let id: String = sqlx::query_scalar("SELECT id FROM completed_sets").fetch_one(&pool).await.unwrap();
        assert_eq!(app.post(&format!("/live-training/a/sets/{id}"), "weight=10&reps=8&notes=").await.status, 200);
        assert!(app.post("/live-training/a/sets", "entry_id=we&weight=10&reps=9").await.body.contains("neuer rekord"));
        assert_eq!(app.post(&format!("/live-training/a/sets/{id}/delete"), "").await.status, 200);
        assert_eq!(app.post(&format!("/live-training/a/sets/{id}/delete"), "").await.status, 404);
        let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM completed_sets").fetch_one(&pool).await.unwrap();
        assert_eq!(left, 1);
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn training_can_end_early_or_be_discarded(pool: SqlitePool) {
        let app = app(&pool).await;
        assert_eq!(app.post("/live-training/a/finish", "notes=").await.status, 400);
        app.post("/live-training/a/sets", "entry_id=we&weight=10&reps=8").await;
        assert_eq!(app.post("/live-training/a/finish", "notes=").await.status, 200);
        run_sql(&pool, &["INSERT INTO active_workouts VALUES ('b', 'u', 'w', '2026-01-01T00:00:00Z', '')"]).await;
        app.post("/live-training/b/sets", "entry_id=we&weight=10&reps=8").await;
        assert_eq!(app.post("/live-training/b/discard", "").await.status, 200);
        let counts: (i64, i64, i64) = sqlx::query_as("SELECT (SELECT COUNT(*) FROM active_workouts), (SELECT COUNT(*) FROM completed_workouts), (SELECT COUNT(*) FROM completed_sets)")
            .fetch_one(&pool).await.unwrap();
        assert_eq!(counts, (0, 1, 1));
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn foreign_trainings_look_missing(pool: SqlitePool) {
        seed_training(&pool).await;
        run_sql(&pool, &["INSERT INTO users (id, name, created_at) VALUES ('x', 'Fremd', '')"]).await;
        let app = TestApp::logged_in_as(router(), &pool, "x").await;
        assert_eq!(app.get("/live-training/a").await.status, 404);
        for action in ["sets", "discard", "finish"] {
            assert_eq!(app.post(&format!("/live-training/a/{action}"), "entry_id=we&weight=10&reps=8&notes=").await.status, 404);
        }
        assert_eq!(app.post("/start-training", "workout_id=w").await.status, 404);
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn rest_starts_with_the_set_and_can_be_switched_off(pool: SqlitePool) {
        let app = app(&pool).await;
        assert!(!app.get("/live-training/a").await.body.contains("data-left"));
        let page = app.post("/live-training/a/sets", "entry_id=we&weight=10&reps=8").await.body;
        assert!(page.contains("data-left=\"9") || page.contains("data-left=\"8"));
        run_sql(&pool, &["UPDATE users SET rest_seconds = 0"]).await;
        assert!(!app.get("/live-training/a").await.body.contains("id=\"rest\""));
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn a_deleted_set_comes_back_complete_and_only_once(pool: SqlitePool) {
        let app = app(&pool).await;
        app.post("/live-training/a/sets", "entry_id=we&weight=7,5&reps=8&notes=links").await;
        let row = "SELECT id || set_number || weight || reps || notes || completed_at || workout_exercise_id FROM completed_sets";
        let before: String = sqlx::query_scalar(row).fetch_one(&pool).await.unwrap();
        let id: String = sqlx::query_scalar("SELECT id FROM completed_sets").fetch_one(&pool).await.unwrap();
        assert!(app.post(&format!("/live-training/a/sets/{id}/delete"), "").await.body.contains("7,5 kg × 8 gelöscht"));
        assert!(!app.get("/live-training/a").await.body.contains("× 8 gelöscht"));
        assert_eq!(app.post("/live-training/a/sets/restore", "").await.status, 200);
        assert_eq!(sqlx::query_scalar::<_, String>(row).fetch_one(&pool).await.unwrap(), before);
        assert_eq!(app.post("/live-training/a/sets/restore", "").await.status, 404);
    }
}
