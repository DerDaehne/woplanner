use crate::dates;
use crate::error::AppError;
use crate::handlers::history::CompletedWorkoutWithName;
use crate::models::{ActiveWorkout, User, user::parse_weights};
use askama::Template;
use axum::{
    Form, Router,
    extract::{Path, State},
    http::{HeaderMap, HeaderValue},
    response::{Html, IntoResponse},
    routing::{get, post},
};
use chrono::Datelike;
use serde::Deserialize;
use sqlx::SqlitePool;
use tower_sessions::Session;

#[derive(Debug, Deserialize)]
pub struct CreateUserForm {
    pub name: String,
}

#[derive(Template)]
#[template(path = "users/list.html")]
pub struct UserListTemplate {
    pub users: Vec<User>,
    pub current_user: Option<User>,
}

#[derive(Template)]
#[template(path = "users/user_list_partial.html")]
pub struct UserListPartialTemplate {
    pub users: Vec<User>,
}

#[derive(Template)]
#[template(path = "dashboard.html")]
pub struct DashboardTemplate {
    pub user: User,
    pub current_user: Option<User>,
    pub recent_workouts: Vec<CompletedWorkoutWithName>,
    pub active_workout: Option<ActiveWorkout>,
    pub active_name: String,
    pub next_workout: Option<NextWorkout>,
    pub last_training: Option<String>,
    pub stats: DashboardStats,
}

pub struct DashboardStats {
    pub week_streak: usize,
    pub workouts_this_week: usize,
    pub total_workouts: usize,
    pub total_volume_kg: f32,
}

impl DashboardStats {
    pub fn volume_display(&self) -> String {
        if self.total_volume_kg >= 1000.0 {
            format!("{:.1} t", self.total_volume_kg / 1000.0).replace('.', ",")
        } else {
            format!("{:.0} kg", self.total_volume_kg)
        }
    }
}

/// Der Plan, der laut Zeitplan dran ist.
pub struct NextWorkout {
    pub id: String,
    pub name: String,
    pub last_completed: Option<String>,
}

impl NextWorkout {
    pub fn last_display(&self) -> String {
        match self.last_completed.as_deref().and_then(dates::parse_day) {
            Some(day) => format!("zuletzt {}", dates::days_ago(day, dates::today())),
            None => "noch nie gemacht".into(),
        }
    }
}

/// Was heute im Wochenplan steht und noch nicht gemacht ist, sonst der Plan
/// im Wechsel, der am längsten her ist. Freie Pläne wählt der Nutzer selbst.
async fn next_workout(database_pool: &SqlitePool, user_id: &str) -> Result<Option<NextWorkout>, AppError> {
    let today = dates::today();
    let weekday = today.weekday().num_days_from_sunday() as i32;
    let today = today.to_string();
    Ok(sqlx::query_as!(
        NextWorkout,
        r#"SELECT id as "id!", name as "name!", last as "last_completed: String" FROM (
             SELECT w.id, w.name, w.schedule_type, w.schedule_day,
                    (SELECT MAX(completed_at) FROM completed_workouts WHERE workout_id = w.id) as last
             FROM workouts w WHERE w.user_id = ? AND COALESCE(w.is_active, 1) = 1
           )
           WHERE schedule_type = 'rotation'
              OR (schedule_type = 'weekly' AND schedule_day = ? AND COALESCE(last, '') < ?)
           ORDER BY schedule_type = 'weekly' DESC, last, name LIMIT 1"#,
        user_id,
        weekday,
        today
    )
    .fetch_optional(database_pool)
    .await?)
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

pub async fn list_users(
    State(database_pool): State<SqlitePool>,
    session: Session,
) -> Result<impl IntoResponse, AppError> {
    let users = sqlx::query_as!(User, "select * from users;")
        .fetch_all(&database_pool)
        .await?;

    let current_user = get_current_user(&session, &database_pool).await?;

    let template = UserListTemplate {
        users,
        current_user,
    };
    Ok(Html(template.render()?).into_response())
}

pub async fn create_user(
    State(database_pool): State<SqlitePool>,
    Form(form_data): Form<CreateUserForm>,
) -> Result<impl IntoResponse, AppError> {
    // Validate input
    let name = form_data.name.trim().to_string();
    if name.is_empty() {
        return Err(AppError::BadRequest("Das Profil braucht einen Namen.".to_string()));
    }

    let new_user = User::new(name.clone());
    sqlx::query_as!(
        User,
        "INSERT INTO users (id, name, created_at) VALUES (?, ?, ?)",
        new_user.id,
        new_user.name,
        new_user.created_at
    )
    .execute(&database_pool)
    .await?;

    let users = sqlx::query_as!(User, "SELECT * from users")
        .fetch_all(&database_pool)
        .await?;
    let template = UserListPartialTemplate {
        users: users.clone(),
    };
    Ok(Html(template.render()?).into_response())
}

#[derive(Debug, Deserialize)]
pub struct SettingsForm {
    pub weights: String,
    pub rest_seconds: i64,
}

/// Vorhandene Gewichte und Pausenlänge des angemeldeten Nutzers.
pub async fn update_settings(
    State(database_pool): State<SqlitePool>,
    session: Session,
    Form(form): Form<SettingsForm>,
) -> Result<impl IntoResponse, AppError> {
    let user = get_current_user(&session, &database_pool).await?.ok_or(AppError::Unauthorized)?;
    let weights = parse_weights(&form.weights).map_err(AppError::BadRequest)?;
    if !(0..=600).contains(&form.rest_seconds) {
        return Err(AppError::BadRequest("Die Pause muss zwischen 0 und 600 Sekunden liegen.".into()));
    }
    let stored = (!weights.is_empty())
        .then(|| weights.iter().map(f32::to_string).collect::<Vec<_>>().join(" "));

    sqlx::query!("UPDATE users SET available_weights = ?, rest_seconds = ? WHERE id = ?", stored, form.rest_seconds, user.id)
        .execute(&database_pool)
        .await?;

    let mut headers = HeaderMap::new();
    headers.insert("HX-Redirect", HeaderValue::from_static("/users"));
    Ok((headers, Html("")).into_response())
}

pub async fn select_user(
    Path(user_id): Path<String>,
    State(database_pool): State<SqlitePool>,
    session: Session,
) -> Result<impl IntoResponse, AppError> {
    let user = sqlx::query_as!(User, "SELECT * FROM users WHERE id = ?", user_id)
        .fetch_optional(&database_pool)
        .await?;

    let user = user.ok_or_else(|| AppError::NotFound("Dieses Profil gibt es nicht.".into()))?;
    session.insert("current_user_id", &user.id).await?;
    let mut headers = HeaderMap::new();
    headers.insert("HX-Redirect", HeaderValue::from_static("/dashboard"));
    Ok((headers, Html("")).into_response())
}

pub async fn dashboard(
    State(database_pool): State<SqlitePool>,
    session: Session,
) -> Result<impl IntoResponse, AppError> {
    let user = get_current_user(&session, &database_pool).await?.ok_or(AppError::Unauthorized)?;

    // Mit Workout-Namen, damit die Zeile im Dashboard denselben Aufbau hat
    // wie die History-Liste: Name oben, Datum und Kennzahlen darunter.
    let recent_workouts = sqlx::query_as!(
        CompletedWorkoutWithName,
        r#"SELECT
            cw.id as "id!",
            w.name as "workout_name!",
            cw.completed_at as "completed_at!",
            cw.total_duration_minutes as "total_duration_minutes: i32",
            cw.total_sets as "total_sets: i32",
            cw.total_volume_kg as "total_volume_kg: f32",
            cw.notes
            FROM completed_workouts cw
            JOIN workouts w ON w.id = cw.workout_id
            WHERE cw.user_id = ?
            ORDER BY cw.completed_at DESC LIMIT 3"#,
        user.id
    )
    .fetch_all(&database_pool)
    .await?;

    let active_workout = sqlx::query_as!(
        ActiveWorkout,
        "SELECT * FROM active_workouts WHERE user_id = ? LIMIT 1",
        user.id
    )
    .fetch_optional(&database_pool)
    .await?;

    let active_name = match &active_workout {
        Some(active) => sqlx::query_scalar!("SELECT name FROM workouts WHERE id = ?", active.workout_id)
            .fetch_one(&database_pool)
            .await?,
        None => String::new(),
    };

    let finished = sqlx::query!(
        r#"SELECT completed_at, total_volume_kg as "volume: f32" FROM completed_workouts WHERE user_id = ?"#,
        user.id
    )
    .fetch_all(&database_pool)
    .await?;
    let days: Vec<_> = finished.iter().filter_map(|w| dates::parse_day(&w.completed_at)).collect();
    let today = dates::today();
    let stats = DashboardStats {
        week_streak: dates::week_streak(&days, today),
        workouts_this_week: dates::trainings_this_week(&days, today),
        total_workouts: finished.len(),
        total_volume_kg: finished.iter().map(|w| w.volume).sum(),
    };
    let next_workout = next_workout(&database_pool, &user.id).await?;

    let template = DashboardTemplate {
        user: user.clone(),
        current_user: Some(user),
        recent_workouts,
        active_workout,
        active_name,
        next_workout,
        last_training: days.iter().max().map(|day| dates::days_ago(*day, today)),
        stats,
    };
    Ok(Html(template.render()?).into_response())
}

pub async fn logout(session: Session) -> Result<impl IntoResponse, AppError> {
    session.flush().await?;
    let mut headers = HeaderMap::new();
    headers.insert("HX-Redirect", HeaderValue::from_static("/users"));
    Ok((
        headers,
        Html(r#"<meta http-equiv="refresh" content="0; url=/users">"#.to_string()),
    ).into_response())
}

pub fn router() -> Router<SqlitePool> {
    Router::new()
        .route("/users", get(list_users))
        .route("/users", post(create_user))
        .route("/users/settings", post(update_settings))
        .route("/users/{id}/select", post(select_user))
        .route("/dashboard", get(dashboard))
        .route("/logout", post(logout))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{TestApp, run_sql, seed_training};

    #[sqlx::test(migrations = "./migrations")]
    async fn settings_are_saved_and_shown(pool: SqlitePool) {
        seed_training(&pool).await;
        let app = TestApp::logged_in_as(router(), &pool, "u").await;
        assert_eq!(app.post("/users/settings", "weights=10+2+7,5&rest_seconds=120").await.status, 200);
        assert!(app.get("/users").await.body.contains(r#"value="2 7,5 10""#));
        assert!(app.get("/users").await.body.contains(r#"value="120""#));
        assert_eq!(app.post("/users/settings", "weights=viele&rest_seconds=90").await.status, 400);
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn next_is_todays_plan_then_the_longest_ago_in_rotation(pool: SqlitePool) {
        seed_training(&pool).await;
        run_sql(&pool, &[
            "DELETE FROM active_workouts",
            "INSERT INTO workouts (id, user_id, name, schedule_type, created_at, updated_at) VALUES ('r1', 'u', 'A', 'rotation', '', ''), ('r2', 'u', 'B', 'rotation', '', '')",
            "INSERT INTO completed_workouts VALUES ('c1', 'u', 'r1', '', '2026-01-02T10:00:00Z', 40, 2, 0, NULL, '')",
        ]).await;
        let next = async || next_workout(&pool, "u").await.unwrap().unwrap().name;
        assert_eq!(next().await, "B");
        run_sql(&pool, &["INSERT INTO completed_workouts VALUES ('c2', 'u', 'r2', '', '2026-01-03T10:00:00Z', 40, 2, 0, NULL, '')"]).await;
        assert_eq!(next().await, "A");
        run_sql(&pool, &["UPDATE workouts SET schedule_type = 'weekly', schedule_day = strftime('%w', 'now') WHERE id = 'w'"]).await;
        assert_eq!(next().await, "Plan");
        run_sql(&pool, &["INSERT INTO completed_workouts VALUES ('c3', 'u', 'w', '', strftime('%Y-%m-%dT%H:%M:%SZ', 'now'), 40, 2, 0, NULL, '')"]).await;
        assert_eq!(next().await, "A");
        let page = TestApp::logged_in_as(router(), &pool, "u").await.get("/dashboard").await.body;
        assert!(page.contains("als nächstes") && page.contains("letztes training heute"), "{page}");
    }
}
