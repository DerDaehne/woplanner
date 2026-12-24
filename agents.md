# Agent Instructions for WOPlanner

## Project Overview

WOPlanner is a Progressive Web App (PWA) for tracking strength training workouts. Built with Rust, Axum, HTMX, and SQLite, it focuses on mobile-first design and simplicity.

**Primary Goal:** Learning Rust and modern web development patterns while building a useful fitness tracking tool.

**Key Philosophy:** Simple, type-safe, mobile-first, no complex JavaScript.

## Technology Stack

### Backend
- **Language:** Rust
- **Web Framework:** Axum 0.8.4
- **Database:** SQLite with SQLx
- **Sessions:** tower-sessions with SQLite backend
- **Template Engine:** Askama
- **Error Handling:** anyhow

### Frontend
- **Interactivity:** HTMX 1.9.12
- **Design System:** Rekta 0.8.0, unverändert unter `static/rekta/` (Notiz `adr-003-woplanner-rekta-design`)
- **Eigenes CSS/JS:** `static/css/app.css`, `static/js/app.js`
- **Icons:** SVG-Sprite: Rektas `templates/rekta_icons.svg` plus eigene `wo-i-*` in `templates/icons.html`, keine Emoji

### Development
- **Build Tool:** Cargo
- **Dev Environment:** Nix Flakes
- **Hot Reload:** cargo-watch

## Architecture Patterns

### Project Structure
```
src/
├── main.rs              # Entry point, router composition
├── database.rs          # Connection pool & migrations
├── handlers/            # HTTP request handlers (one per domain)
└── models/              # Data structures (one per domain)

templates/               # Askama HTML templates
├── base.html           # Base layout with navigation
└── feature/            # Feature-specific templates

migrations/             # SQL migration files (chronological, schema only)
seeds/                  # Sample data for development and demos
static/                 # CSS, PWA manifest, icons
```


## Critical Implementation Rules

### Askama Template Limitations
**Problem:** Askama has very limited filter support

**Forbidden Patterns:**
```jinja2
{{ value | round }}        ❌ No round filter
{{ value | min(100) }}     ❌ No min/max
{{ list | sum }}           ❌ No aggregate filters
{% set_global var = x %}   ❌ No variable mutation
```

**Correct Patterns:**
```jinja2
{{ value as i32 }}         ✅ Type casting
{% if value > 100 %}       ✅ Inline conditionals
{% for item in list %}     ✅ Simple loops
{% match option %}         ✅ Pattern matching
```

**Rule:** Compute in Rust, display in templates. Keep template logic minimal.

### Session Management
```rust
async fn get_current_user(session: &Session, pool: &SqlitePool) -> Option<User> {
    if let Ok(Some(user_id)) = session.get::<String>("current_user_id").await {
        sqlx::query_as!(User, "SELECT * FROM users WHERE id = ?", user_id)
            .fetch_optional(pool)
            .await
            .ok()
            .flatten()
    } else {
        None
    }
}
```

### HTMX Redirects
```rust
use axum::http::{HeaderMap, HeaderValue};

let mut headers = HeaderMap::new();
headers.insert("HX-Redirect", HeaderValue::from_static("/path"));
(headers, Html("Message".to_string())).into_response()
```

## Design System

Die Oberfläche benutzt **Rekta**. Akzent ist `teal` (`data-accent` in
`base.html`), die Sprache ist Deutsch, Wörter der Oberfläche stehen klein.

- **Rekta nie von Hand ändern.** Neue Version: `scripts/sync-rekta.sh <sauberer Klon auf einem Tag>`.
  `scripts/sync-rekta.sh --verify` prüft, ob die Dateien unverändert sind.
- **Erst `.rk-*`, dann `app.css`.** Eigene Klassen heißen `.wo-*` und nur
  Rekta-Tokens (`--rk-*`) liefern Farben und Abstände.
- **Erfundene Klassen fallen im Test auf:** `cargo test` prüft jede Klasse in
  `templates/` gegen beide CSS-Dateien und meldet unbenutzte `.wo-*`.
- **Ein gefüllter Knopf je Ansicht.** Grün (`data-status="success"`) heißt
  geschafft oder Rekord, immer mit Wort. Rot heißt löschen oder Fehler.
- **Eigene Dateien immer mit `?v={{ crate::templates::asset_version() }}`
  einbinden.** Im Nix-Paket haben alle Dateien das Datum 1970, Browser halten
  sie sonst jahrelang für frisch.
- **Formulare stehen in `<dialog class="rk-sheet">`**, geöffnet mit `data-open="<id>"`.
- **Rückfragen:** `hx-confirm` plus `data-confirm-text` und `data-confirm-ok`.
- **Fehler:** Handler geben `AppError` mit einem deutschen Satz zurück. HTMX
  zeigt ihn im Formular, `error_pages` macht bei Seitenaufrufen eine Seite daraus.
- Fehlende Werte weglassen, nicht als `0` oder `-` zeigen. In Rust formatieren.

## Trainingspläne als YAML

Ein Plan verlässt die App über `GET /workouts/{id}/export` und kommt über
`POST /workouts/import` (Feld `yaml`) zurück — im UI über den zweiten Knopf
neben „+" auf `/workouts`. Zweck: Pläne außerhalb der App erarbeiten, etwa von
einem Sprachmodell, und ohne Abtippen importieren.

**Wenn du einen Plan erzeugen sollst, halte dich exakt an diese Form:**

```yaml
version: 1                                   # Pflicht
name: Push Day                               # Pflicht, max. 100 Zeichen
description: Brust, Schultern, Trizeps       # optional
schedule:                                    # optional, Standard: manual
  type: rotation                             # manual | rotation | weekly | disabled
  day: null                                  # 0 = Sonntag … 6 = Samstag, nur bei weekly
exercises:                                   # 1 bis 50
  - name: Bench Press                        # Pflicht
    instructions: |                          # Pflicht, wenn die Übung neu ist
      Auf die Bank legen, Hantel zur Brust führen,
      explosiv nach oben drücken.
    video_url: https://www.youtube.com/watch?v=xyz   # optional
    sets: 4                                  # 1 bis 50, Standard 3
    reps: 8-12                               # optional, Ziel je Satz; auch 10
    measure: reps                            # optional: reps | seconds (Halteübung), gilt nur für neue Übungen
    weight: 80.0                             # optional; fehlt = Körpergewicht
    notes: Aufwärmsatz mit 60 kg             # optional
```

Regeln, die beim Erzeugen zählen:

- **Keine IDs, keine Zeitstempel, kein Nutzerbezug.** Ein Plan ist eine Vorlage.
- **Keine `position`.** Die Reihenfolge der Liste ist die Reihenfolge im Plan.
- Übungen werden über den **Namen** zugeordnet (getrimmt, ohne Groß-/Kleinschreibung). Existiert die Übung, wird sie verwendet und ihre vorhandene Anleitung **nicht** überschrieben. Existiert sie nicht, ist `instructions` Pflicht.
- Der Leser versteht nur Block-Stil. Kein `{a: 1}`, keine Anker, keine Tabs, kein `---`. Unbekannte Felder sind ein Fehler, kein stilles Ignorieren.
- Fehlermeldungen nennen die Stelle: `Zeile 9: Übung 2: sets muss zwischen 1 und 50 liegen`.

Vollständige Begründung: Notiz `concept-workout-yaml`.
Implementierung: `src/workout_yaml.rs` (Format plus Parser, ohne Fremdbibliothek —
crates.io ist in dieser Umgebung nicht erreichbar).

## Trainingslogik

`src/training.rs` enthält Steigerungsvorschlag und PR-Regel als reine Funktionen
mit Tests. Handler laden nur Daten und zeigen das Ergebnis. PRs werden aus
`completed_sets` berechnet; die Tabelle `personal_records` wird nicht mehr benutzt.

Weitere reine Module: `src/progression.rs` (Verlauf je Übung) und `src/dates.rs`
(Datumsanzeige, Wochenserie). Sätze zählen je Planeintrag
(`completed_sets.workout_exercise_id`), ältere Sätze haben dort NULL.
Handler für laufende Trainings und Pläne prüfen den Besitzer
(`own_training`, `require_own_workout`).

Neue Migrationen brauchen eine **zwölfstellige** Version (`JJJJMMTTNNNN`):
`202509221` ist größer als jede achtstellige, eine kürzere liefe auf einer
frischen Datenbank vor den alten Tabellen.

Tests, die einen angemeldeten Nutzer brauchen, benutzen `src/test_support.rs`.

## Mobile-First PWA Considerations

### Viewport Meta Tag
`user-scalable=no` ist verboten (WCAG 1.4.4). Korrekt:
```html
<meta name="viewport" content="width=device-width, initial-scale=1.0, viewport-fit=cover">
```

## Database Schema

### Core Tables
```sql
users                       -- User accounts
├── workouts                -- Workout templates
│   └── workout_exercises   -- Exercises in workout
│       └── exercises       -- Exercise library
├── active_workouts         -- Currently training
│   └── completed_sets      -- Sets in active session
└── completed_workouts      -- Finished trainings
```

### Key Relationships
- One User → Many Workouts
- One Workout → Many WorkoutExercises → Many Exercises
- One User → One ActiveWorkout (at most)
- One ActiveWorkout → Many CompletedSets
- One ActiveWorkout → One CompletedWorkout (after finish)

## Common Tasks

### Adding a New Feature
1. **Database:** Create migration in `migrations/`
2. **Models:** Define structs in `src/models/feature.rs`
3. **Handler:** Create `src/handlers/feature.rs` with router
4. **Templates:** Add templates in `templates/feature/`
5. **Integration:** 
   - Add to `src/handlers/mod.rs`
   - Merge router in `src/main.rs`
   - Update navigation (dock or dashboard)
6. **Testing:** Test on mobile PWA (iOS + Android)

### Creating a Migration
```sql
-- migrations/JJJJMMTTNNNN_description.sql
-- Migrations should ONLY contain schema changes (tables, indexes, constraints)
-- NO sample data in migrations!
CREATE TABLE IF NOT EXISTS table_name (
    id TEXT PRIMARY KEY NOT NULL,
    field TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_name ON table(field);
```

### Creating Seeds (Sample Data)
```sql
-- seeds/XX_description.sql
-- Seeds are for development and demos only
-- Use INSERT OR IGNORE for idempotency
INSERT OR IGNORE INTO table_name (id, field, created_at) VALUES
    ('sample-id-001', 'Sample Value', '2024-12-03T10:00:00Z');
```

**Important:**
- Seeds run automatically in development (`SEED_DATABASE=true`, default)
- Disable for production: `SEED_DATABASE=false`
- Seeds must be registered in `src/database.rs`

### Writing SQLx Queries
```rust
// Fetch one
let model = sqlx::query_as!(
    Model,
    "SELECT * FROM table WHERE id = ?",
    id
).fetch_one(&pool).await?;

// Fetch optional
let model = sqlx::query_as!(
    Model,
    "SELECT * FROM table WHERE id = ?",
    id
).fetch_optional(&pool).await?;

// Fetch many
let models = sqlx::query_as!(
    Model,
    "SELECT * FROM table ORDER BY created_at DESC"
).fetch_all(&pool).await?;
```

## Best Practices

### Code Quality
- Run `cargo fmt` before committing
- Address `cargo clippy` warnings
- Use descriptive variable names
- Add comments for complex logic
- Keep functions focused and small

### Performance
- Use database indexes for frequent queries
- Add `LIMIT` to unbounded queries
- Compute aggregates in SQL when possible
- Keep templates simple (logic in Rust)

### Security
- Never trust user input
- Use SQLx parameterized queries (prevents SQL injection)
- Validate form data before processing
- Keep sessions secure (HTTPOnly, Secure in production)

### User Experience
- Mobile-first responsive design
- Touch-friendly (large targets)
- Immediate visual feedback
- Loading states for async operations
- Error messages that help users

## Resources

- **Rust Book:** https://doc.rust-lang.org/book/
- **Axum Docs:** https://docs.rs/axum/
- **SQLx Docs:** https://docs.rs/sqlx/
- **HTMX Docs:** https://htmx.org/docs/
- **Askama Docs:** https://docs.rs/askama/
- **PWA Guide:** https://web.dev/progressive-web-apps/

## Project Status (kabai)

See [`PROJECT_STATUS.md`](PROJECT_STATUS.md) for detailed kabai board configuration.

### Completed Features
- User management with sessions
- Exercise library (CRUD)
- Workout planning with scheduling
- Live training with guided flow
- Dashboard with real stats
- PWA manifest and iOS fixes

### In Progress
- Offline support

### Planned

> **Project Status & kabai Configuration**
> 
> See [`PROJECT_STATUS.md`](PROJECT_STATUS.md) for detailed kabai board configuration, status definitions, and allowed workflow transitions.

- Body measurements tracking
- Workout templates
- Full offline support
