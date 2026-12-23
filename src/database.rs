use anyhow::Result;
use sqlx::{SqlitePool, migrate::MigrateDatabase, sqlite::SqlitePoolOptions};

pub async fn create_database_pool(database_url: &str) -> Result<SqlitePool> {
    if !sqlx::Sqlite::database_exists(database_url)
        .await
        .unwrap_or(false)
    {
        println!("Creating database {}", database_url);
        match sqlx::Sqlite::create_database(database_url).await {
            Ok(_) => println!("Created db successfully"),
            Err(error) => panic!("error {}", error),
        }
    } else {
        println!("Database already created");
    }

    // SQLite kennt nur einen Schreiber. Mit mehreren Verbindungen scheitern
    // gleichzeitige Transaktionen sofort mit "database is locked".
    // ponytail: alles nacheinander, eigener Lese-Pool, falls es je zu langsam wird.
    let pool = SqlitePoolOptions::new().max_connections(1).connect(database_url).await?;

    println!("Running database migrations...");
    sqlx::migrate!("./migrations").run(&pool).await?;

    // Run seeds if SEED_DATABASE=true (default in development)
    let should_seed = std::env::var("SEED_DATABASE")
        .unwrap_or_else(|_| "true".to_string())
        .parse::<bool>()
        .unwrap_or(true);

    if should_seed {
        println!("Running database seeds...");
        run_seeds(&pool).await?;
    }

    println!("Database setup complete!");
    Ok(pool)
}

async fn run_seeds(pool: &SqlitePool) -> Result<()> {
    let seed_files = vec![
        ("seeds/01_users.sql", include_str!("../seeds/01_users.sql")),
        ("seeds/02_exercises.sql", include_str!("../seeds/02_exercises.sql")),
        ("seeds/03_workouts.sql", include_str!("../seeds/03_workouts.sql")),
    ];

    for (name, sql) in seed_files {
        match sqlx::query(sql).execute(pool).await {
            Ok(_) => println!("  ✓ Seeded {}", name),
            Err(e) => eprintln!("  ✗ Failed to seed {}: {}", name, e),
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tower_sessions::{SessionStore, session::Record};
    use tower_sessions_sqlx_store_chrono::SqliteStore;

    #[tokio::test]
    async fn simultaneous_logins_all_succeed() {
        let file = std::env::temp_dir().join(format!("woplanner-{}.db", uuid::Uuid::new_v4()));
        let pool = create_database_pool(&format!("sqlite:{}", file.display())).await.unwrap();
        let store = SqliteStore::new(pool.clone());
        store.migrate().await.unwrap();

        let logins = (0..16).map(|_| {
            let store = store.clone();
            tokio::spawn(async move {
                let expiry_date = tower_sessions::cookie::time::OffsetDateTime::now_utc() + tower_sessions::cookie::time::Duration::hours(1);
                let mut record = Record { id: Default::default(), data: Default::default(), expiry_date };
                store.create(&mut record).await
            })
        });
        let logins: Vec<_> = logins.collect();
        let mut failed = 0;
        for login in logins {
            failed += login.await.unwrap().is_err() as u32;
        }
        pool.close().await;
        let _ = std::fs::remove_file(file);
        assert_eq!(failed, 0);
    }
}
