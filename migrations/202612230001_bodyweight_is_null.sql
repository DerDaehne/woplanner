-- 0 kg und "kein Gewicht" meinten beide Körpergewicht. Ab jetzt gibt es dafür nur NULL.
-- Zwölfstellige Version: 202509221 (completed_workouts) ist größer als jede achtstellige.
UPDATE completed_sets SET weight = NULL WHERE weight = 0;
UPDATE workout_exercises SET target_weight = NULL WHERE target_weight = 0;
