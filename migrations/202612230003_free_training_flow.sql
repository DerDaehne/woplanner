-- Sätze gehören zum Planeintrag, nicht nur zur Übung: dieselbe Übung darf
-- zweimal im Plan stehen. Alte Sätze behalten NULL.
ALTER TABLE completed_sets ADD COLUMN workout_exercise_id TEXT;
-- Pause zwischen zwei Sätzen in Sekunden, 0 schaltet die Uhr ab.
ALTER TABLE users ADD COLUMN rest_seconds INTEGER NOT NULL DEFAULT 90;
