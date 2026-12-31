//! What the app remembers between runs: past dictations, the dictionary and settings.

use crate::{
    learn::{corrections_needed, starts_sentence, Edit},
    text::{letters, Correction, Term},
};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

const MAX_HISTORY: usize = 500;
const MAX_PENDING: usize = 200;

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

/// A correction seen too few times to be applied yet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pending {
    pub heard: String,
    pub word: String,
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    /// Newest first.
    pub history: Vec<Entry>,
    pub dictionary: Vec<Term>,
    pub remove_fillers: bool,
    /// Learn from corrections made after pasting.
    pub learn_words: bool,
    /// Keep the floating bar on screen while not dictating.
    pub show_bar: bool,
    pub pending: Vec<Pending>,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            history: vec![],
            dictionary: vec![],
            remove_fillers: true,
            learn_words: true,
            show_bar: true,
            pending: vec![],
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
        self.dictionary.push(Term {
            word,
            heard_as,
            learned: false,
        });
        self.sort_dictionary();
    }

    fn sort_dictionary(&mut self) {
        self.dictionary.sort_by_key(|t| t.word.to_lowercase());
    }

    /// Takes in corrections the user made to `text`. Returns the words that were learned.
    pub fn learn(&mut self, edits: &[Edit], text: &str) -> Vec<String> {
        let mut learned = Vec::new();
        for edit in edits {
            if self.unlearn(edit) {
                continue;
            }
            let Some(needed) = corrections_needed(edit, starts_sentence(text, &edit.word)) else {
                continue;
            };
            let same =
                |p: &Pending| p.word == edit.word && letters(&p.heard) == letters(&edit.heard);
            let seen = 1 + self.pending.iter().find(|p| same(p)).map_or(0, |p| p.count);
            self.pending.retain(|p| !same(p));
            if seen >= needed {
                self.add_learned(edit);
                learned.push(edit.word.clone());
            } else {
                self.pending.push(Pending {
                    heard: edit.heard.clone(),
                    word: edit.word.clone(),
                    count: seen,
                });
                let excess = self.pending.len().saturating_sub(MAX_PENDING);
                self.pending.drain(..excess);
            }
        }
        learned
    }

    fn add_learned(&mut self, edit: &Edit) {
        let heard = letters(&edit.heard);
        let known = self.dictionary.iter().position(|t| t.word == edit.word);
        let at = known.unwrap_or_else(|| {
            self.dictionary.push(Term {
                word: edit.word.clone(),
                heard_as: vec![],
                learned: true,
            });
            self.dictionary.len() - 1
        });
        let term = &mut self.dictionary[at];
        if heard != letters(&term.word) && term.heard_as.iter().all(|h| letters(h) != heard) {
            term.heard_as.push(edit.heard.clone());
        }
        self.sort_dictionary();
    }

    /// If the user changed a learned word back, forget what caused the replacement.
    fn unlearn(&mut self, edit: &Edit) -> bool {
        let restored = letters(&edit.word);
        let Some(at) = self.dictionary.iter().position(|t| {
            t.learned && t.word == edit.heard && t.heard_as.iter().any(|h| letters(h) == restored)
        }) else {
            return false;
        };
        let term = &mut self.dictionary[at];
        term.heard_as.retain(|h| letters(h) != restored);
        if term.heard_as.is_empty() {
            self.dictionary.remove(at);
        }
        true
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
                heard_as: vec!["get hub".into()],
                learned: false
            }]
        );
    }

    fn edit(heard: &str, word: &str) -> Vec<Edit> {
        vec![Edit {
            heard: heard.into(),
            word: word.into(),
        }]
    }

    #[test]
    fn learns_then_applies() {
        let mut library = Library::default();
        let learned = library.learn(&edit("cooper netties", "Kubernetes"), "Use Kubernetes here");
        assert_eq!(learned, ["Kubernetes"]);
        let fixed = crate::text::polish("I like cooper netties", &library.dictionary, false);
        assert_eq!(fixed.unwrap().text, "I like Kubernetes");
    }

    #[test]
    fn everyday_words_take_three_corrections_and_can_be_undone() {
        let mut library = Library::default();
        for _ in 0..2 {
            assert!(library
                .learn(&edit("cloud", "Claudio"), "Ask Claudio now")
                .is_empty());
        }
        assert!(library.dictionary.is_empty());
        assert_eq!(
            library.learn(&edit("cloud", "Claudio"), "Ask Claudio now"),
            ["Claudio"]
        );
        assert!(library.pending.is_empty());

        library.learn(&edit("Claudio", "cloud"), "It's in the cloud");
        assert!(library.dictionary.is_empty());
    }

    #[test]
    fn never_removes_words_the_user_added() {
        let mut library = Library::default();
        library.save_term("Claude", &["cloud".into()]);
        library.learn(&edit("Claude", "cloud"), "It's in the cloud");
        assert_eq!(library.dictionary.len(), 1);
    }
}
