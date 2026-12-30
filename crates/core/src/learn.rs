//! Works out which words the user corrected after a dictation, and which are worth remembering.

use crate::text::{letters, resemblance, split};
use similar::{capture_diff_slices_deadline, Algorithm, DiffOp};
use std::{
    collections::HashSet,
    sync::OnceLock,
    time::{Duration, Instant},
};

/// A wrong word or phrase, and what the user changed it to.
#[derive(Debug, Clone, PartialEq)]
pub struct Edit {
    pub heard: String,
    pub word: String,
}

/// Longest phrase treated as one misheard term.
const MAX_WORDS: usize = 4;

/// Finds words of `pasted` that were replaced between two versions of the text around it. Returns
/// `None` if `pasted` isn't in `before`, or is mostly gone from `after` (sent, deleted, rewritten).
pub fn edits(before: &str, after: &str, pasted: &str) -> Option<Vec<Edit>> {
    let before: Vec<&str> = before.split_whitespace().collect();
    let after: Vec<&str> = after.split_whitespace().collect();
    let pasted: Vec<&str> = pasted.split_whitespace().collect();
    if pasted.is_empty() {
        return None;
    }
    let start = before.windows(pasted.len()).rposition(|w| w == pasted)?;
    let range = start..start + pasted.len();

    let deadline = Instant::now() + Duration::from_millis(500);
    let ops = capture_diff_slices_deadline(Algorithm::Myers, &before, &after, Some(deadline));
    let mut kept = 0;
    let mut found = Vec::new();
    for op in ops {
        match op {
            DiffOp::Equal { old_index, len, .. } => {
                let end = (old_index + len).min(range.end);
                kept += end.saturating_sub(old_index.max(range.start));
            }
            DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } if old_index >= range.start && old_index + old_len <= range.end => {
                collect(
                    &before[old_index..old_index + old_len],
                    &after[new_index..new_index + new_len],
                    &mut found,
                );
            }
            _ => {}
        }
    }
    let changed: usize = found
        .iter()
        .map(|e: &Edit| e.heard.split(' ').count())
        .sum();
    (2 * (kept + changed) >= pasted.len()).then_some(found)
}

/// Adds the replacement as one phrase if it sounds alike as a whole, else word by word.
fn collect(old: &[&str], new: &[&str], found: &mut Vec<Edit>) {
    let phrase = |words: &[&str]| {
        let joined = words.join(" ");
        let lead = split(words[0]).0.len();
        let trail = split(words[words.len() - 1]).2.len();
        joined
            .get(lead..joined.len().saturating_sub(trail))
            .unwrap_or_default()
            .to_owned()
    };
    let mut add = |old: &[&str], new: &[&str]| {
        let edit = Edit {
            heard: phrase(old),
            word: phrase(new),
        };
        let alike = edit.heard != edit.word && sounds_alike(&edit.heard, &edit.word);
        if alike {
            found.push(edit);
        }
        alike
    };
    if old.len() <= MAX_WORDS && new.len() <= MAX_WORDS && add(old, new) {
        return;
    }
    if old.len() == new.len() {
        for (old, new) in old.iter().zip(new) {
            add(&[old], &[new]);
        }
    }
}

/// Tells a corrected mishearing from a change of mind, such as "Thursday" to "Friday".
fn sounds_alike(heard: &str, word: &str) -> bool {
    let (heard, word) = (letters(heard), letters(word));
    !heard.is_empty() && !word.is_empty() && resemblance(&heard, &word) >= 0.55
}

/// How many times the user has to make this correction before it is applied automatically. `None`
/// means never: it's an ordinary edit, not a term the speech model doesn't know.
pub fn corrections_needed(edit: &Edit, starts_sentence: bool) -> Option<u32> {
    let words: Vec<&str> = edit.word.split(' ').collect();
    let odd_shape = |w: &str| {
        w.chars().skip(1).any(char::is_uppercase) || w.chars().any(|c| c.is_ascii_digit())
    };
    let (heard, word) = (letters(&edit.heard), letters(&edit.word));

    if heard == word {
        // Only capitals or spacing changed: "github" to "GitHub", but not "the" to "The".
        let distinctive = words.iter().any(|w| odd_shape(w))
            || (words.len() == 1 && !is_english(&edit.word) && !starts_sentence);
        let has_capital = edit.word.contains(char::is_uppercase);
        return (distinctive && has_capital).then_some(1);
    }
    // Endings ("record" to "recorded") are grammar, not vocabulary.
    if heard.starts_with(&word) || word.starts_with(&heard) {
        return None;
    }
    let unknown = words
        .iter()
        .any(|w| odd_shape(w) || !is_english(split(w).1));
    let name = words.iter().all(|w| w.starts_with(char::is_uppercase)) && !starts_sentence;
    let everyday = !edit.heard.contains(' ') && is_english(split(&edit.heard).1);
    // One ordinary word for another ("Tuesday" for "Thursday") is a change of mind.
    if !unknown && (!name || everyday) {
        return None;
    }
    // Replacing an everyday word such as "cloud" from now on needs more evidence than replacing
    // something that isn't a word, or an unusual phrase.
    Some(if unknown && !everyday { 1 } else { 3 })
}

fn is_english(word: &str) -> bool {
    static WORDS: OnceLock<HashSet<&str>> = OnceLock::new();
    let words = WORDS.get_or_init(|| include_str!("../data/english-words.txt").lines().collect());
    words.contains(word) || words.contains(word.to_lowercase().as_str())
}

/// Whether `word` opens the text or follows the end of a sentence, where a capital means nothing.
pub fn starts_sentence(text: &str, word: &str) -> bool {
    text.find(word).is_none_or(|at| {
        let before = text[..at].trim_end();
        before.is_empty() || before.ends_with(['.', '?', '!'])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(before: &str, after: &str, pasted: &str) -> Option<Vec<(String, String)>> {
        edits(before, after, pasted).map(|e| e.into_iter().map(|e| (e.heard, e.word)).collect())
    }

    fn one(heard: &str, word: &str) -> Option<Vec<(String, String)>> {
        Some(vec![(heard.into(), word.into())])
    }

    #[test]
    fn finds_corrections_inside_the_dictation_only() {
        let pasted = "Deploy it to cooper netties, please.";
        assert_eq!(
            pairs(
                "Hi Sam. Deploy it to cooper netties, please.",
                "Hi Samm. Deploy it to Kubernetes, please. Thanks!",
                pasted
            ),
            one("cooper netties", "Kubernetes")
        );
        assert_eq!(
            pairs(
                "I use cloud code daily",
                "I use Claude Code daily",
                "I use cloud code daily"
            ),
            one("cloud code", "Claude Code")
        );
    }

    #[test]
    fn ignores_changes_of_mind_and_vanished_text() {
        let said = "See you on Thursday at the office";
        assert_eq!(
            pairs(said, "See you on Friday at the office", said),
            Some(vec![])
        );
        assert_eq!(pairs(said, "", said), None);
        assert_eq!(pairs(said, "Something else entirely now", said), None);
        assert_eq!(pairs("Other text", "Other text", said), None);
    }

    #[test]
    fn splits_neighbouring_corrections() {
        assert_eq!(
            pairs(
                "ask manoff deepack today please",
                "ask Manav Deepak today please",
                "ask manoff deepack today please"
            ),
            one("manoff deepack", "Manav Deepak")
        );
    }

    fn needed(heard: &str, word: &str) -> Option<u32> {
        let edit = Edit {
            heard: heard.into(),
            word: word.into(),
        };
        corrections_needed(&edit, false)
    }

    #[test]
    fn learns_unknown_terms_at_once() {
        assert_eq!(needed("cooper netties", "Kubernetes"), Some(1));
        assert_eq!(needed("github", "GitHub"), Some(1));
        assert_eq!(needed("manoff", "Manav"), Some(1));
        assert_eq!(needed("cube cuttle", "kubectl"), Some(1));
        assert_eq!(needed("cloud code", "Claude Code"), Some(1));
    }

    #[test]
    fn is_careful_with_everyday_words() {
        assert_eq!(needed("cloud", "Claudette"), Some(3));
        assert_eq!(needed("Thursday", "Tuesday"), None);
        assert_eq!(needed("their", "there"), None);
        assert_eq!(needed("the", "The"), None);
        assert_eq!(needed("record", "recorded"), None);
        assert_eq!(needed("affect", "effect"), None);
    }

    #[test]
    fn knows_where_sentences_start() {
        assert!(starts_sentence("Hello there", "Hello"));
        assert!(starts_sentence("Hi. There you go", "There"));
        assert!(!starts_sentence("Ask Manav now", "Manav"));
    }
}
