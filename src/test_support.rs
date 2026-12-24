//! Testhelfer: eine App mit angemeldetem Nutzer, angesprochen wie aus dem Browser.

use axum::{Router, body::Body, http::Request, routing::post};
use sqlx::SqlitePool;
use tower::ServiceExt;
use tower_sessions::{MemoryStore, Session, SessionManagerLayer};

pub struct TestApp {
    router: Router,
    cookie: String,
}

pub struct Reply {
    pub status: u16,
    pub body: String,
}

impl TestApp {
    pub async fn logged_in_as(routes: Router<SqlitePool>, pool: &SqlitePool, user_id: &'static str) -> Self {
        let login = post(move |session: Session| async move {
            session.insert("current_user_id", user_id).await.unwrap();
        });
        let router = routes
            .route("/test-login", login)
            .layer(SessionManagerLayer::new(MemoryStore::default()))
            .with_state(pool.clone());
        let request = Request::post("/test-login").body(Body::empty()).unwrap();
        let response = router.clone().oneshot(request).await.unwrap();
        let cookie = response.headers()["set-cookie"].to_str().unwrap();
        let cookie = cookie.split(';').next().unwrap().to_string();
        Self { router, cookie }
    }

    pub async fn get(&self, uri: &str) -> Reply {
        self.send(Request::get(uri).header("cookie", &self.cookie).body(Body::empty()).unwrap()).await
    }

    pub async fn post(&self, uri: &str, form: &str) -> Reply {
        let request = Request::post(uri)
            .header("cookie", &self.cookie)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from(form.to_string()))
            .unwrap();
        self.send(request).await
    }

    async fn send(&self, request: Request<Body>) -> Reply {
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status().as_u16();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
        // Geschützte Leerzeichen stören nur beim Vergleichen.
        Reply { status, body: String::from_utf8(body.to_vec()).unwrap().replace('\u{a0}', " ") }
    }
}

pub async fn run_sql(pool: &SqlitePool, statements: &[&'static str]) {
    for sql in statements {
        sqlx::query(*sql).execute(pool).await.unwrap_or_else(|e| panic!("{sql}: {e}"));
    }
}

/// Nutzer "u", Übungen "e" (Rudern) und "p" (Plank, Sekunden), Plan "w" mit
/// Rudern 3×10 kg, Ziel 8–12, und ein laufendes Training "a".
pub async fn seed_training(pool: &SqlitePool) {
    run_sql(pool, &[
        "INSERT INTO users (id, name, created_at) VALUES ('u', 'Test', '2026-01-01T00:00:00Z')",
        "INSERT INTO exercises (id, name, instructions, created_at) VALUES ('e', 'Rudern', 'Ziehen.', '2026-01-01T00:00:00Z')",
        "INSERT INTO exercises (id, name, instructions, created_at, measure) VALUES ('p', 'Plank', 'Halten.', '2026-01-01T00:00:00Z', 'seconds')",
        "INSERT INTO workouts (id, user_id, name, created_at, updated_at) VALUES ('w', 'u', 'Plan', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
        "INSERT INTO workout_exercises (id, workout_id, exercise_id, position, target_sets, target_weight, rep_min, rep_max, created_at) VALUES ('we', 'w', 'e', 1, 3, 10, 8, 12, '2026-01-01T00:00:00Z')",
        "INSERT INTO active_workouts (id, user_id, workout_id, started_at, created_at) VALUES ('a', 'u', 'w', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
    ]).await;
}
