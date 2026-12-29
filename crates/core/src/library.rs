//! What the app remembers between runs: past dictations, the dictionary and settings.

use crate::text::{Correction, Term};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

const MAX_HISTORY: usize = 500;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: u64,
    /// Milliseconds since 1970.
    pub at: u64,
    pub text: String,
    pub corrections: Vec<Correction>,
    pub audio_ms: u64,
    pub transcribe_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    /// Newest first.
    pub history: Vec<Entry>,
    pub dictionary: Vec<Term>,
    pub remove_fillers: bool,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            history: vec![],
            dictionary: vec![],
            remove_fillers: true,
        }
    }
}

impl Library {
    /// Starts fresh if there is no file. An unreadable file is set aside rather than overwritten.
    pub fn load(path: &Path) -> Self {
        let Ok(json) = fs::read(path) else {
            return Self::default();
        };
        serde_json::from_slice(&json).unwrap_or_else(|_| {
            let _ = fs::rename(path, path.with_extension("damaged.json"));
            Self::default()
        })
    }

    /// Writes to a second file first, so a crash can't leave a half-written library.
    pub fn save(&self, path: &Path) -> Result<()> {
        let partial = path.with_extension("partial");
        path.parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| fs::write(&partial, serde_json::to_vec(self)?))
            .and_then(|()| fs::rename(&partial, path))
            .context("Could not save your history and dictionary")
    }

    /// Adds an entry, giving it a fresh id.
    pub fn add(&mut self, mut entry: Entry) {
        entry.id = self.history.first().map_or(1, |e| e.id + 1);
        self.history.insert(0, entry);
        self.history.truncate(MAX_HISTORY);
    }

    /// Adds a term, or replaces the one with the same word.
    pub fn save_term(&mut self, word: &str, heard_as: &[String]) {
        let tidy = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        let word = tidy(word);
        if !word.contains(char::is_alphanumeric) {
            return;
        }
        let heard_as = heard_as
            .iter()
            .map(|s| tidy(s))
            .filter(|s| !s.is_empty())
            .collect();
        self.dictionary
            .retain(|t| t.word.to_lowercase() != word.to_lowercase());
        self.dictionary.push(Term { word, heard_as });
        self.dictionary.sort_by_key(|t| t.word.to_lowercase());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(text: &str) -> Entry {
        Entry {
            id: 0,
            at: 0,
            text: text.into(),
            corrections: vec![],
            audio_ms: 0,
            transcribe_ms: 0,
        }
    }

    #[test]
    fn survives_a_restart_and_damage() {
        let dir = std::env::temp_dir().join(format!("talkspool-library-{}", std::process::id()));
        let path = dir.join("library.json");
        let mut library = Library::load(&path);
        library.add(entry("one"));
        library.save_term("  Claude   Code ", &["claw code".into(), " ".into()]);
        library.save(&path).unwrap();
        library.save(&path).unwrap();
        assert_eq!(Library::load(&path), library);

        fs::write(&path, "{").unwrap();
        assert_eq!(Library::load(&path), Library::default());
        assert!(dir.join("library.damaged.json").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn history_is_newest_first_and_bounded() {
        let mut library = Library::default();
        for i in 0..MAX_HISTORY + 5 {
            library.add(entry(&i.to_string()));
        }
        assert_eq!(library.history.len(), MAX_HISTORY);
        assert_eq!(library.history[0].text, (MAX_HISTORY + 4).to_string());
        assert!(library.history.windows(2).all(|w| w[0].id > w[1].id));
    }

    #[test]
    fn editing_a_term_replaces_it() {
        let mut library = Library::default();
        library.save_term("github", &[]);
        library.save_term("GitHub", &["get hub".into()]);
        library.save_term("?!", &[]);
        assert_eq!(
            library.dictionary,
            [Term {
                word: "GitHub".into(),
                heard_as: vec!["get hub".into()]
            }]
        );
    }
}
