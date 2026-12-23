use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct User {
    pub id: String,
    pub name: String,
    pub created_at: String,
    /// Verfügbare Gewichte in kg, durch Leerzeichen getrennt.
    pub available_weights: Option<String>,
    /// Pause zwischen zwei Sätzen, 0 schaltet die Uhr ab.
    pub rest_seconds: i64,
}

/// Gewichtsliste aus einem Textfeld: durch Leerzeichen getrennt, Komma oder
/// Punkt als Dezimalzeichen. Aufsteigend und ohne Doppelte.
pub fn parse_weights(raw: &str) -> Result<Vec<f32>, String> {
    let mut weights = Vec::new();
    for part in raw.split([' ', ';', '\n', '\r', '\t']) {
        let part = part.trim_end_matches(',');
        if part.is_empty() {
            continue;
        }
        match crate::models::active_workout::parse_weight(part)? {
            Some(weight) if weight > 0.0 && weight <= 1000.0 => weights.push(weight),
            _ => return Err(format!("„{part}“ liegt nicht zwischen 0 und 1000 kg.")),
        }
    }
    weights.sort_by(f32::total_cmp);
    weights.dedup();
    Ok(weights)
}

impl User {
    pub fn weights(&self) -> Vec<f32> {
        parse_weights(self.available_weights.as_deref().unwrap_or_default()).unwrap_or_default()
    }

    pub fn weights_input(&self) -> String {
        self.weights().into_iter().map(crate::training::kg).collect::<Vec<_>>().join(" ")
    }

    pub fn new(name: String) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name,
            created_at: chrono::Utc::now().to_rfc3339(),
            available_weights: None,
            rest_seconds: 90,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weights_are_sorted_and_deduplicated() {
        assert_eq!(parse_weights("10, 2, 7,5 7.5 3"), Ok(vec![2.0, 3.0, 7.5, 10.0]));
        assert_eq!(parse_weights("  "), Ok(vec![]));
    }

    #[test]
    fn unreadable_weights_are_rejected() {
        assert!(parse_weights("2 schwer").is_err());
        assert!(parse_weights("2,3,5").is_err());
        assert!(parse_weights("-5").is_err());
    }
}
