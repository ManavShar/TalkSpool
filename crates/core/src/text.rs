//! Turns raw model output into the text to paste: drops filler words and applies the dictionary.

use serde::{Deserialize, Serialize};

/// A word or phrase the user wants spelled a particular way.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Term {
    pub word: String,
    /// What the speech model tends to write instead.
    #[serde(default)]
    pub heard_as: Vec<String>,
    /// Picked up from the user's corrections rather than typed in.
    #[serde(default)]
    pub learned: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Correction {
    pub heard: String,
    pub used: String,
}

#[derive(Debug, PartialEq)]
pub struct Polished {
    pub text: String,
    pub corrections: Vec<Correction>,
}

/// Returns `None` if nothing was said.
pub fn polish(raw: &str, dictionary: &[Term], remove_fillers: bool) -> Option<Polished> {
    let mut words: Vec<String> = raw.split_whitespace().map(str::to_owned).collect();
    if remove_fillers {
        words = without_fillers(words);
    }
    let corrections = apply_dictionary(&mut words, dictionary);
    let text = words.join(" ");
    text.chars()
        .any(char::is_alphanumeric)
        .then_some(Polished { text, corrections })
}

const FILLERS: [&str; 6] = ["um", "umm", "uhm", "uh", "uhh", "erm"];

fn without_fillers(words: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(words.len());
    let mut capitalize_next = false;
    for word in words {
        let (_, core, trail) = split(&word);
        if FILLERS.contains(&core.to_lowercase().as_str()) {
            capitalize_next |= core.starts_with(char::is_uppercase);
            if let Some(previous) = out.last_mut() {
                if trail.starts_with(['.', '?', '!']) {
                    // "I think so, um." -> "I think so."
                    if !previous.ends_with(['.', '?', '!']) {
                        previous.truncate(previous.trim_end_matches(',').len());
                        previous.push_str(trail);
                    }
                } else if trail == "," && previous.ends_with(',') {
                    // "I, um, think" -> "I think"
                    previous.pop();
                }
            }
            continue;
        }
        if std::mem::take(&mut capitalize_next) {
            let mut chars = word.chars();
            let first = chars.next().into_iter().flat_map(char::to_uppercase);
            out.push(first.chain(chars).collect());
        } else {
            out.push(word);
        }
    }
    out
}

/// Splits `"code's,` into its leading punctuation, the word, and what follows it.
pub(crate) fn split(word: &str) -> (&str, &str, &str) {
    let rest = word.trim_start_matches(|c: char| !c.is_alphanumeric());
    let lead = &word[..word.len() - rest.len()];
    let mut core = rest.trim_end_matches(|c: char| !c.is_alphanumeric());
    for possessive in ["'s", "\u{2019}s"] {
        core = core.strip_suffix(possessive).unwrap_or(core);
    }
    (lead, core, &rest[core.len()..])
}

struct Match<'a> {
    start: usize,
    len: usize,
    score: f64,
    word: &'a str,
}

fn apply_dictionary(words: &mut Vec<String>, dictionary: &[Term]) -> Vec<Correction> {
    let mut matches = Vec::new();
    for term in dictionary {
        let targets: Vec<String> = std::iter::once(&term.word)
            .chain(&term.heard_as)
            .map(|s| letters(s))
            .filter(|s| !s.is_empty())
            .collect();
        let count = term.word.split_whitespace().count();
        let longest = term
            .heard_as
            .iter()
            .map(|s| s.split_whitespace().count())
            .fold(count + 1, usize::max);
        for start in 0..words.len() {
            for len in 1..=longest.min(words.len() - start) {
                let Some(heard) = phrase(&words[start..start + len]) else {
                    break;
                };
                let score = if targets.contains(&heard) {
                    Some(1.0)
                } else {
                    sounds_like(&heard, &letters(&term.word), count)
                };
                if let Some(score) = score {
                    matches.push(Match {
                        start,
                        len,
                        score,
                        word: &term.word,
                    });
                }
            }
        }
    }

    // Best match first, so "so Supabase" can't beat the "Supabase" inside it.
    matches.sort_by(|a, b| b.score.total_cmp(&a.score).then(b.len.cmp(&a.len)));
    let mut chosen: Vec<Match> = Vec::new();
    for m in matches {
        if chosen
            .iter()
            .all(|c| m.start + m.len <= c.start || c.start + c.len <= m.start)
        {
            chosen.push(m);
        }
    }

    // Replace from the end so that earlier positions stay valid.
    chosen.sort_by_key(|m| std::cmp::Reverse(m.start));
    let mut corrections = Vec::new();
    for m in chosen {
        let range = m.start..m.start + m.len;
        let original = words[range.clone()].join(" ");
        let lead = split(&words[m.start]).0;
        let trail = split(&words[range.end - 1]).2;
        let heard = original[lead.len()..original.len() - trail.len()].to_owned();
        if heard != m.word {
            let replacement = format!("{lead}{}{trail}", m.word);
            words.splice(range, [replacement]);
            corrections.push(Correction {
                heard,
                used: m.word.to_owned(),
            });
        }
    }
    corrections.reverse();
    corrections
}

/// The words as one run of letters, or `None` if punctuation separates them.
fn phrase(words: &[String]) -> Option<String> {
    let last = words.len() - 1;
    let mut out = String::new();
    for (i, word) in words.iter().enumerate() {
        let (lead, core, trail) = split(word);
        if (i > 0 && !lead.is_empty()) || (i < last && !trail.is_empty()) {
            return None;
        }
        out += &letters(core);
    }
    Some(out)
}

pub(crate) fn letters(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Scores a near miss such as "cloud code" for "Claude Code". Deliberately cautious, since a wrong
/// replacement is worse than a missed one: short single words only match if listed in `heard_as`.
fn sounds_like(heard: &str, target: &str, target_words: usize) -> Option<f64> {
    let phrase = target_words > 1;
    if target.chars().count() < if phrase { 5 } else { 7 } {
        return None;
    }
    // Plurals, verb endings, or a neighbouring word: not a mishearing.
    if heard.starts_with(target) || target.starts_with(heard) {
        return None;
    }
    let (a, b) = (consonants(heard), consonants(target));
    if a.chars().next() != b.chars().next() {
        return None;
    }
    let similarity = strsim::normalized_levenshtein(heard, target);
    (similarity >= 0.65 && a == b || phrase && similarity >= 0.8).then_some(similarity)
}

/// How alike two words sound, from 0 to 1, going by letters or by consonants.
pub(crate) fn resemblance(a: &str, b: &str) -> f64 {
    strsim::normalized_levenshtein(a, b).max(strsim::normalized_levenshtein(
        &consonants(a),
        &consonants(b),
    ))
}

/// A rough sketch of how something sounds: its consonants, with similar ones merged. A vowel at
/// the start is kept as `a`.
fn consonants(s: &str) -> String {
    let mut out = String::new();
    for (i, c) in s.replace("ph", "f").chars().enumerate() {
        let c = match c {
            'a' | 'e' | 'i' | 'o' | 'u' | 'y' | 'h' | 'w' if i > 0 => continue,
            'a' | 'e' | 'i' | 'o' | 'u' => 'a',
            'c' | 'q' => 'k',
            'z' => 's',
            c => c,
        };
        if !out.ends_with(c) {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn term(word: &str, heard_as: &[&str]) -> Term {
        Term {
            word: word.into(),
            heard_as: heard_as.iter().map(|s| s.to_string()).collect(),
            learned: false,
        }
    }

    fn fix(raw: &str, dictionary: &[Term]) -> String {
        polish(raw, dictionary, false).unwrap().text
    }

    fn unfill(raw: &str) -> String {
        polish(raw, &[], true).unwrap().text
    }

    #[test]
    fn nothing_said() {
        for raw in ["", "  ", ".", "Um."] {
            assert_eq!(polish(raw, &[], true), None, "{raw:?}");
        }
    }

    #[test]
    fn removes_fillers() {
        assert_eq!(unfill("Um, can you hear me?"), "Can you hear me?");
        assert_eq!(unfill("I, uh, think so, um."), "I think so.");
        assert_eq!(
            unfill("It was uh great. Uh, thanks."),
            "It was great. Thanks."
        );
        assert_eq!(
            unfill("Bring an umbrella to Uhura."),
            "Bring an umbrella to Uhura."
        );
        assert_eq!(
            polish("um die Ecke", &[], false).unwrap().text,
            "um die Ecke"
        );
    }

    #[test]
    fn fixes_near_misses_and_keeps_punctuation() {
        let d = [term("Claude Code", &["claw code"])];
        assert_eq!(fix("I like cloud code.", &d), "I like Claude Code.");
        assert_eq!(fix("Claw code, please.", &d), "Claude Code, please.");
        assert_eq!(
            fix("Is \"claude code's\" UI a cloud code?", &d),
            "Is \"Claude Code's\" UI a Claude Code?"
        );
        assert_eq!(
            fix("Open git hub now", &[term("GitHub", &[])]),
            "Open GitHub now"
        );
        assert_eq!(
            fix(
                "So cooper netties and so supabase",
                &[
                    term("Supabase", &[]),
                    term("Kubernetes", &["cooper netties"])
                ]
            ),
            "So Kubernetes and so Supabase"
        );
    }

    #[test]
    fn leaves_real_words_alone() {
        assert_eq!(
            fix("Move it to the cloud", &[term("Claude", &[])]),
            "Move it to the cloud"
        );
        assert_eq!(
            fix(
                "I handled the recordings",
                &[term("Handler", &[]), term("Recording", &[])]
            ),
            "I handled the recordings"
        );
        assert_eq!(
            fix("In the cloud, code runs", &[term("Claude Code", &[])]),
            "In the cloud, code runs"
        );
        assert_eq!(
            fix("The code is on a cloud", &[term("Claude Code", &[])]),
            "The code is on a cloud"
        );
    }

    #[test]
    fn reports_corrections_in_order() {
        let d = [term("Claude Code", &[]), term("GitHub", &[])];
        let got = polish("Cloud code uses git hub, GitHub.", &d, true).unwrap();
        let pairs: Vec<_> = got
            .corrections
            .iter()
            .map(|c| (c.heard.as_str(), c.used.as_str()))
            .collect();
        assert_eq!(
            pairs,
            [("Cloud code", "Claude Code"), ("git hub", "GitHub")]
        );
    }
}
