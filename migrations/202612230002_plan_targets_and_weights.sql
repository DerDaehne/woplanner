-- Wiederholungsziel je Planübung. NULL heißt: kein eigenes Ziel, es gilt der Standard.
ALTER TABLE workout_exercises ADD COLUMN rep_min INTEGER;
ALTER TABLE workout_exercises ADD COLUMN rep_max INTEGER;

-- Halteübungen zählen Sekunden. completed_sets.reps trägt dann Sekunden.
ALTER TABLE exercises ADD COLUMN measure TEXT NOT NULL DEFAULT 'reps' CHECK (measure IN ('reps', 'seconds'));

-- Verfügbare Gewichte in kg, durch Leerzeichen getrennt: "2 3 5 7.5". NULL heißt: nicht angegeben.
ALTER TABLE users ADD COLUMN available_weights TEXT;
