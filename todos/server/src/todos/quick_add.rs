//! Quick add's grammar (one line in, one task out), as pure functions:
//!
//! - `#name`: a project or a label, matched case-insensitively; multi-word names match the longest
//!   existing one. A project wins over a label and only the first project counts. No match: a label
//!   named after that word is created.
//! - `/name`: a section of the chosen project (or the Inbox), matched the same way; created if missing.
//! - `p1`–`p4`: priority.
//! - `@day`: when, as `day::parse` reads it: `@today`, `@fri`, `@31dec`. Anything else after `@` stays text.
//! - `\word` keeps a token as text; everything else is the task's content.

use std::collections::{BTreeMap, HashMap};

use time::Date;

use crate::todos::day;

/// Names (lower-cased) to ids.
pub type Names = HashMap<String, i64>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    /// A project named with `#`.
    pub project: Option<i64>,
    pub labels: Vec<i64>,
    /// `#words` that matched nothing: labels to create.
    pub new_labels: Vec<String>,
    pub priority: Option<i16>,
    pub due: Option<Date>,
    /// Index of the `/section` word, if any (resolved against the project's sections afterwards).
    pub section_at: Option<usize>,
    /// The content's words by index.
    pub content: BTreeMap<usize, String>,
}

/// The longest name the words start with, and how many words it spans.
fn longest(words: &[&str], names: &Names) -> Option<(i64, usize)> {
    (1..=words.len()).rev().find_map(|n| {
        names
            .get(&words[..n].join(" ").to_lowercase())
            .map(|&id| (id, n))
    })
}

pub fn parse(words: &[&str], projects: &Names, labels: &Names, today: Date) -> Parsed {
    let mut used = vec![false; words.len()];
    let mut out = Parsed {
        project: None,
        labels: Vec::new(),
        new_labels: Vec::new(),
        priority: None,
        due: None,
        section_at: None,
        content: BTreeMap::new(),
    };
    // First the #tokens, so a /section anywhere in the line uses the project named.
    for i in 0..words.len() {
        let Some(name) = words[i].strip_prefix('#').filter(|n| !n.is_empty()) else {
            continue;
        };
        if used[i] {
            continue;
        }
        let rest: Vec<&str> = std::iter::once(name)
            .chain(words[i + 1..].iter().copied())
            .collect();
        let span = match (out.project, longest(&rest, projects)) {
            (None, Some((id, n))) => {
                out.project = Some(id);
                n
            }
            _ => match longest(&rest, labels) {
                Some((id, n)) => {
                    if !out.labels.contains(&id) {
                        out.labels.push(id);
                    }
                    n
                }
                None => {
                    out.new_labels.push(name.to_owned());
                    1
                }
            },
        };
        used[i..i + span].iter_mut().for_each(|u| *u = true);
    }
    for (i, word) in words.iter().enumerate() {
        if used[i] {
            continue;
        }
        if let Some(text) = word.strip_prefix('\\') {
            out.content.insert(i, text.to_owned());
        } else if let Some(p) = priority(word) {
            out.priority = Some(p);
        } else if let Some(d) = word.strip_prefix('@').and_then(|d| day::parse(d, today)) {
            out.due = Some(d);
        } else if word.len() > 1 && word.starts_with('/') && out.section_at.is_none() {
            out.section_at = Some(i);
        } else {
            out.content.insert(i, (*word).to_owned());
        }
    }
    out
}

fn priority(word: &str) -> Option<i16> {
    let b = word.as_bytes();
    (b.len() == 2 && b[0].eq_ignore_ascii_case(&b'p') && (b'1'..=b'4').contains(&b[1]))
        .then(|| i16::from(b[1] - b'0'))
}

/// Resolves the `/section` word against `sections` (the chosen project's): an existing section, with
/// the content words its name spans removed from `content`, or the name of a section to create.
pub enum SectionPick {
    Existing(i64),
    New(String),
}

pub fn pick_section(
    words: &[&str],
    at: usize,
    content: &mut BTreeMap<usize, String>,
    sections: &Names,
) -> SectionPick {
    let first = words[at].trim_start_matches('/');
    // Only words still in the content can be part of a section's name.
    let following: Vec<usize> = content.range(at + 1..).map(|(&j, _)| j).collect();
    let candidate: Vec<&str> = std::iter::once(first)
        .chain(following.iter().map(|&j| words[j]))
        .collect();
    match longest(&candidate, sections) {
        Some((id, n)) => {
            for j in following.iter().take(n - 1) {
                content.remove(j);
            }
            SectionPick::Existing(id)
        }
        None => SectionPick::New(first.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    fn parse_today(words: &[&str], projects: &Names, labels: &Names) -> Parsed {
        parse(words, projects, labels, date!(2026 - 12 - 24))
    }

    #[test]
    fn a_day_after_an_at_sign() {
        let p = parse_today(
            &["Call", "bob@home", "@tomorrow", "@work"],
            &Names::new(),
            &Names::new(),
        );
        assert_eq!(p.due, Some(date!(2026 - 12 - 25)));
        let content: Vec<&str> = p.content.values().map(String::as_str).collect();
        assert_eq!(content, ["Call", "bob@home", "@work"]);
    }

    fn names(pairs: &[(&str, i64)]) -> Names {
        pairs
            .iter()
            .map(|(n, id)| (n.to_lowercase(), *id))
            .collect()
    }

    fn content(p: &Parsed) -> String {
        p.content.values().cloned().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn plain_text_is_content() {
        let p = parse_today(&["Buy", "milk"], &Names::new(), &Names::new());
        assert_eq!(content(&p), "Buy milk");
        assert_eq!(p.priority, None);
    }

    #[test]
    fn projects_win_over_labels_and_match_the_longest_name() {
        let projects = names(&[("Home", 1), ("Home Office", 2)]);
        let labels = names(&[("home", 9)]);
        let p = parse_today(
            &["Fix", "#home", "office", "lamp", "p2"],
            &projects,
            &labels,
        );
        assert_eq!(p.project, Some(2));
        assert_eq!(content(&p), "Fix lamp");
        assert_eq!(p.priority, Some(2));
    }

    #[test]
    fn only_the_first_project_counts_then_labels_and_new_labels() {
        let projects = names(&[("Work", 1), ("Home", 2)]);
        let labels = names(&[("urgent", 7)]);
        let p = parse_today(
            &["#work", "#home", "#urgent", "#new-one", "call"],
            &projects,
            &labels,
        );
        assert_eq!(p.project, Some(1));
        assert_eq!(p.labels, vec![7]);
        assert_eq!(p.new_labels, vec!["home", "new-one"]);
        assert_eq!(content(&p), "call");
    }

    #[test]
    fn escapes_keep_tokens_as_text() {
        let p = parse_today(&[r"\#1", r"\p1", "fan"], &Names::new(), &Names::new());
        assert_eq!(content(&p), "#1 p1 fan");
        assert_eq!(p.priority, None);
    }

    #[test]
    fn sections_match_the_longest_name_in_the_content() {
        let words = ["Paint", "/back", "garden", "fence"];
        let mut p = parse_today(&words, &Names::new(), &Names::new());
        assert_eq!(p.section_at, Some(1));
        let sections = names(&[("Back garden", 5)]);
        let pick = pick_section(&words, 1, &mut p.content, &sections);
        assert!(matches!(pick, SectionPick::Existing(5)));
        assert_eq!(content(&p), "Paint fence");
        let mut q = parse_today(&words, &Names::new(), &Names::new());
        assert!(matches!(
            pick_section(&words, 1, &mut q.content, &Names::new()),
            SectionPick::New(n) if n == "back"
        ));
    }
}
