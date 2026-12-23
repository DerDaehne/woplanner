use crate::models::User;
use askama::Template;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::LazyLock;

#[derive(Template)]
#[template(path = "error_page.html")]
pub struct ErrorPage {
    pub status_code: u16,
    pub message: String,
    pub current_user: Option<User>,
}

/// Hängt an jeder Adresse einer eigenen Datei. Im Nix-Paket haben alle Dateien
/// das Datum 1970, Browser halten sie deshalb jahrelang für frisch.
pub fn asset_version() -> &'static str {
    static VERSION: LazyLock<String> = LazyLock::new(|| {
        let mut hasher = DefaultHasher::new();
        for path in ["static/css/app.css", "static/js/app.js", "static/rekta/SHA256SUMS"] {
            std::fs::read(path).unwrap_or_default().hash(&mut hasher);
        }
        format!("{:x}", hasher.finish())
    });
    &VERSION
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;

    fn templates(dir: &Path, out: &mut String) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                templates(&path, out);
            } else if path.extension().is_some_and(|e| e == "html") {
                out.push_str(&std::fs::read_to_string(path).unwrap());
            }
        }
    }

    /// CSS scheitert lautlos: ein erfundener Klassenname fällt sonst niemandem auf.
    #[test]
    fn every_class_in_the_markup_exists_and_every_own_class_is_used() {
        let mut markup = String::new();
        templates(Path::new("templates"), &mut markup);
        let used: BTreeSet<&str> = markup
            .split("class=\"")
            .skip(1)
            .flat_map(|rest| rest.split('"').next().unwrap().split_whitespace())
            .collect();
        let css = ["static/rekta/rekta.css", "static/css/app.css"].map(|f| std::fs::read_to_string(f).unwrap());
        let defined: BTreeSet<&str> = css
            .iter()
            .flat_map(|text| text.split('.').skip(1))
            .map(|rest| rest.split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_').next().unwrap())
            .collect();
        let hooks = BTreeSet::from(["wo-chart"]);
        let unknown: Vec<_> = used.iter().filter(|c| !defined.contains(*c) && !hooks.contains(*c)).collect();
        assert!(unknown.is_empty(), "nicht definiert: {unknown:?}");
        let unused: Vec<_> = defined.iter().filter(|c| c.starts_with("wo-") && !used.contains(*c)).collect();
        assert!(unused.is_empty(), "nie benutzt: {unused:?}");
    }
}
