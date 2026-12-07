//! Global search: the query every search shares, the filter of the global one and the hit text.

use std::collections::BTreeSet;

use strum::{EnumString, IntoStaticStr, VariantArray};
use uuid::Uuid;

use crate::search_logs::LOG_HITS_MAX;
use crate::{Board, Id, Project, RuleError, Timestamp, normalize_labels, utf16_len};

pub const SEARCH_QUERY_MAX: usize = 500;
pub const SEARCH_TERMS_MAX: usize = 20;
/// Words under three characters scan whole rows; a search holds at most this many.
pub const SEARCH_SHORT_TERMS_MAX: usize = 4;
pub const SEARCH_LIMIT_DEFAULT: u32 = 20;
pub const SEARCH_LIMIT_MAX: u32 = 100;
pub const SEARCH_LABELS_MAX: usize = 20;
/// Characters of the text a snippet spans.
const SNIPPET_CHARS: usize = 160;
/// Characters shown before the first match when the text has them.
const SNIPPET_BEFORE: usize = 40;
const SNIPPET_CUT: &str = "...";

/// Marks the start of a match in a snippet; the same character in a text becomes a space.
pub const MATCH_START: char = '\u{2}';
/// Marks the end of a match in a snippet.
pub const MATCH_END: char = '\u{3}';

/// Fewer characters than a trigram are matched by plain containment.
const TRIGRAM: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SearchQueryError {
    #[error("the search has more than {SEARCH_QUERY_MAX} characters")]
    TooLong,
    #[error("the search has more than {SEARCH_TERMS_MAX} words")]
    TooManyTerms,
    #[error("the search has more than {SEARCH_SHORT_TERMS_MAX} words under three characters")]
    TooManyShortTerms,
    #[error("the search holds a control character")]
    Control,
}

/// Words every hit must contain, in any case.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchQuery {
    terms: Vec<String>,
}

/// Every spelling of `word` with each letter in lower or upper case; words are under three.
fn case_variants(word: &str) -> Vec<String> {
    let mut variants = vec![String::new()];
    for letter in word.chars() {
        let mut forms: Vec<String> = vec![
            letter.to_lowercase().collect(),
            letter.to_uppercase().collect(),
        ];
        forms.dedup();
        variants = variants
            .iter()
            .flat_map(|start| forms.iter().map(move |form| format!("{start}{form}")))
            .collect();
    }
    variants.sort();
    variants.dedup();
    variants
}

impl SearchQuery {
    pub fn parse(text: &str) -> Result<Self, SearchQueryError> {
        if utf16_len(text) > SEARCH_QUERY_MAX {
            return Err(SearchQueryError::TooLong);
        }
        let mut terms: Vec<String> = Vec::new();
        for word in text.split_whitespace() {
            if word.chars().any(char::is_control) {
                return Err(SearchQueryError::Control);
            }
            let word = word.to_lowercase();
            if !terms.contains(&word) {
                terms.push(word);
            }
        }
        if terms.len() > SEARCH_TERMS_MAX {
            return Err(SearchQueryError::TooManyTerms);
        }
        let short = terms.iter().filter(|term| term.chars().count() < TRIGRAM);
        if short.count() > SEARCH_SHORT_TERMS_MAX {
            return Err(SearchQueryError::TooManyShortTerms);
        }
        Ok(Self { terms })
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    /// The lowercase words, each once.
    #[must_use]
    pub fn terms(&self) -> &[String] {
        &self.terms
    }

    /// The FTS5 match expression of the words long enough for trigrams.
    #[must_use]
    pub fn fts_match(&self) -> Option<String> {
        let phrases: Vec<String> = self
            .terms
            .iter()
            .filter(|term| term.chars().count() >= TRIGRAM)
            .map(|term| format!("\"{}\"", term.replace('"', "\"\"")))
            .collect();
        (!phrases.is_empty()).then(|| phrases.join(" AND "))
    }

    /// The words too short for trigrams, each as every way of writing its letters' case.
    #[must_use]
    pub fn short_terms(&self) -> Vec<Vec<String>> {
        self.terms
            .iter()
            .filter(|term| term.chars().count() < TRIGRAM)
            .map(|term| case_variants(term))
            .collect()
    }
}

/// What a search can find.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    IntoStaticStr,
    EnumString,
    VariantArray,
)]
#[strum(serialize_all = "kebab-case")]
pub enum SearchKind {
    Ticket,
    Question,
    Note,
    Run,
}

impl SearchKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

/// The status of a hit: a ticket status, a question state, a note state or a run status.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    IntoStaticStr,
    EnumString,
    VariantArray,
)]
#[strum(serialize_all = "kebab-case")]
pub enum SearchStatus {
    Backlog,
    InPlanning,
    Planned,
    InProgress,
    Blocked,
    Done,
    NotNeeded,
    /// A question or a note not decided yet.
    Open,
    Promoted,
    Dropped,
    Answered,
    Discarded,
    Starting,
    Running,
    Succeeded,
    Failed,
    Cancelled,
    TimedOut,
    Lost,
}

impl SearchStatus {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }

    /// Whether items of `kind` can have this status.
    #[must_use]
    pub fn applies_to(self, kind: SearchKind) -> bool {
        match self {
            Self::Backlog
            | Self::InPlanning
            | Self::Planned
            | Self::InProgress
            | Self::Blocked
            | Self::Done
            | Self::NotNeeded => kind == SearchKind::Ticket,
            Self::Open => matches!(kind, SearchKind::Question | SearchKind::Note),
            Self::Promoted | Self::Dropped => kind == SearchKind::Note,
            Self::Answered | Self::Discarded => kind == SearchKind::Question,
            Self::Starting
            | Self::Running
            | Self::Succeeded
            | Self::Failed
            | Self::Cancelled
            | Self::TimedOut
            | Self::Lost => kind == SearchKind::Run,
        }
    }
}

/// The text a hit was found in.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    IntoStaticStr,
    EnumString,
    VariantArray,
)]
#[strum(serialize_all = "kebab-case")]
pub enum SearchField {
    Title,
    Description,
    Acceptance,
    Plan,
    Handbook,
    DecisionText,
    DecisionReason,
    Body,
    Comment,
    /// The label of a run.
    Label,
    /// The error a run ended with.
    Error,
    AbortReason,
}

impl SearchField {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SearchError {
    #[error("the search is empty; give at least one word")]
    QueryEmpty,
    #[error(transparent)]
    Query(#[from] SearchQueryError),
    #[error("kind {0} is invalid; allowed: ticket, question, note, run")]
    InvalidKind(String),
    #[error(
        "status {0} is invalid; allowed: backlog, in-planning, planned, in-progress, blocked, \
         done, not-needed, open, promoted, dropped, answered, discarded, starting, running, \
         succeeded, failed, cancelled, timed-out, lost"
    )]
    InvalidStatus(String),
    #[error("the search names more than {SEARCH_LABELS_MAX} labels")]
    TooManyLabels,
    #[error(transparent)]
    Label(#[from] RuleError),
    #[error("from must not be negative")]
    FromNegative,
    #[error("to must not be negative")]
    ToNegative,
    #[error("from must be before to")]
    RangeReversed,
    #[error("the limit {0} is invalid; use {SEARCH_LIMIT_DEFAULT} or 1 to {SEARCH_LIMIT_MAX}")]
    InvalidLimit(i64),
    #[error("the limit {0} is invalid; use 1 to {LOG_HITS_MAX}")]
    InvalidLogLimit(i64),
    #[error("the cursor is not one this search gave")]
    InvalidCursor,
}

/// A request as typed: comma lists stay text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SearchRequest<'a> {
    pub q: &'a str,
    pub kinds: Option<&'a str>,
    pub status: Option<&'a str>,
    pub label: Option<&'a str>,
    pub from: Option<i64>,
    pub to: Option<i64>,
    pub limit: Option<i64>,
}

/// A checked search; the project and the board are set once the use case has looked them up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchFilter {
    pub query: SearchQuery,
    kinds: Vec<SearchKind>,
    statuses: Option<Vec<SearchStatus>>,
    pub labels: Vec<String>,
    /// Inclusive start of the time of a hit.
    pub from: Option<Timestamp>,
    /// Exclusive end of the time of a hit.
    pub to: Option<Timestamp>,
    pub limit: u32,
    pub project: Option<Id<Project>>,
    pub board: Option<Id<Board>>,
}

/// The entries of a comma list, trimmed; blank ones are dropped.
fn list_items(text: Option<&str>) -> Vec<&str> {
    text.into_iter()
        .flat_map(|text| text.split(','))
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .collect()
}

impl SearchFilter {
    pub fn parse(request: &SearchRequest<'_>) -> Result<Self, SearchError> {
        let query = SearchQuery::parse(request.q)?;
        if query.is_empty() {
            return Err(SearchError::QueryEmpty);
        }
        let mut kinds = BTreeSet::new();
        for item in list_items(request.kinds) {
            kinds.insert(
                item.parse::<SearchKind>()
                    .map_err(|_| SearchError::InvalidKind(item.to_owned()))?,
            );
        }
        let kinds = if kinds.is_empty() {
            SearchKind::VARIANTS.to_vec()
        } else {
            kinds.into_iter().collect()
        };
        let mut statuses = BTreeSet::new();
        for item in list_items(request.status) {
            statuses.insert(
                item.parse::<SearchStatus>()
                    .map_err(|_| SearchError::InvalidStatus(item.to_owned()))?,
            );
        }
        let labels = normalize_labels(&[request.label.unwrap_or_default()])?;
        if labels.len() > SEARCH_LABELS_MAX {
            return Err(SearchError::TooManyLabels);
        }
        if request.from.is_some_and(|from| from < 0) {
            return Err(SearchError::FromNegative);
        }
        if request.to.is_some_and(|to| to < 0) {
            return Err(SearchError::ToNegative);
        }
        if let (Some(from), Some(to)) = (request.from, request.to)
            && from >= to
        {
            return Err(SearchError::RangeReversed);
        }
        let limit = match request.limit {
            None => SEARCH_LIMIT_DEFAULT,
            Some(limit) => u32::try_from(limit)
                .ok()
                .filter(|limit| (1..=SEARCH_LIMIT_MAX).contains(limit))
                .ok_or(SearchError::InvalidLimit(limit))?,
        };
        Ok(Self {
            query,
            kinds,
            statuses: (!statuses.is_empty()).then(|| statuses.into_iter().collect()),
            labels,
            from: request.from.map(Timestamp::from_millis),
            to: request.to.map(Timestamp::from_millis),
            limit,
            project: None,
            board: None,
        })
    }

    /// The kinds a search reads once the board and the statuses are applied.
    #[must_use]
    pub fn kinds_in_play(&self) -> Vec<SearchKind> {
        self.kinds
            .iter()
            .copied()
            .filter(|kind| self.board.is_none() || *kind != SearchKind::Question)
            .filter(|kind| {
                self.statuses
                    .as_ref()
                    .is_none_or(|statuses| statuses.iter().any(|status| status.applies_to(*kind)))
            })
            .collect()
    }

    /// The statuses a hit of `kind` may have; none when any does.
    #[must_use]
    pub fn statuses_for(&self, kind: SearchKind) -> Option<Vec<SearchStatus>> {
        self.statuses.as_ref().map(|statuses| {
            statuses
                .iter()
                .copied()
                .filter(|status| status.applies_to(kind))
                .collect()
        })
    }
}

/// One item the search found, once, with the text it was found in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    pub kind: SearchKind,
    /// The ticket, question or note.
    pub id: Uuid,
    /// `ARC-0042` or `ARC-Q0007`; none for notes.
    pub key: Option<String>,
    /// The number of a note.
    pub number: Option<i64>,
    pub title: String,
    pub field: SearchField,
    pub comment_id: Option<Uuid>,
    /// Text around the first match, matches between [`MATCH_START`] and [`MATCH_END`].
    pub snippet: String,
    /// None for a run without a ticket or question.
    pub project_id: Option<Id<Project>>,
    pub project_key: Option<String>,
    pub board_id: Option<Id<Board>>,
    pub board_name: Option<String>,
    pub status: SearchStatus,
    pub labels: Vec<String>,
    /// When the item changed; when its comment was written for a hit in a comment.
    pub at: Timestamp,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchResults {
    /// By kind, then best first.
    pub items: Vec<SearchHit>,
    /// The kinds that had more hits than the limit.
    pub more: Vec<SearchKind>,
}

/// Letters the trigram tokenizer folds although their lowercase is themselves.
const FOLDED_TO: [(char, char); 12] = [
    ('\u{b5}', '\u{3bc}'),
    ('\u{17f}', 's'),
    ('\u{3c2}', '\u{3c3}'),
    ('\u{3d0}', '\u{3b2}'),
    ('\u{3d1}', '\u{3b8}'),
    ('\u{3d5}', '\u{3c6}'),
    ('\u{3d6}', '\u{3c0}'),
    ('\u{3f0}', '\u{3ba}'),
    ('\u{3f1}', '\u{3c1}'),
    ('\u{3f5}', '\u{3b5}'),
    ('\u{1e9b}', '\u{1e61}'),
    ('\u{1fbe}', '\u{3b9}'),
];

/// A letter whose lowercase is one character is lowered; any other character stays.
fn fold_char(letter: char) -> char {
    if letter.is_ascii() {
        return letter.to_ascii_lowercase();
    }
    if let Some((_, folded)) = FOLDED_TO.iter().find(|(from, _)| *from == letter) {
        return *folded;
    }
    let mut lower = letter.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(one), None) => one,
        _ => letter,
    }
}

fn folded(text: &str) -> Vec<char> {
    text.chars().map(fold_char).collect()
}

/// A word to find in folded text in one linear pass (Knuth-Morris-Pratt).
#[derive(Debug)]
struct Pattern {
    word: Vec<char>,
    /// Length of the longest border of each prefix of the word.
    border: Vec<usize>,
}

impl Pattern {
    fn new(word: Vec<char>) -> Self {
        let mut border = vec![0; word.len()];
        let mut length = 0;
        for at in 1..word.len() {
            while length > 0 && word[at] != word[length] {
                length = border[length - 1];
            }
            if word[at] == word[length] {
                length += 1;
            }
            border[at] = length;
        }
        Self { word, border }
    }

    /// Calls `found` with the start of every occurrence, overlapping ones too, until it says stop.
    fn scan(&self, text: &[char], mut found: impl FnMut(usize) -> bool) {
        let mut length = 0;
        for (at, letter) in text.iter().enumerate() {
            while length > 0 && (length == self.word.len() || self.word[length] != *letter) {
                length = self.border[length - 1];
            }
            if self.word[length] == *letter {
                length += 1;
            }
            if length == self.word.len() && !found(at + 1 - length) {
                return;
            }
        }
    }

    fn first_in(&self, text: &[char]) -> Option<usize> {
        let mut first = None;
        self.scan(text, |at| {
            first = Some(at);
            false
        });
        first
    }
}

/// The field a hit shows and the text around its first match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Located {
    pub field: SearchField,
    pub snippet: String,
}

/// How a field fares against the words: how many it holds and where the first one starts.
struct Fit {
    index: usize,
    words: usize,
    first: usize,
    text: Vec<char>,
}

/// The first field holding every word, else the one holding most.
#[must_use]
pub fn locate(query: &SearchQuery, fields: &[(SearchField, &str)]) -> Located {
    let patterns: Vec<Pattern> = query
        .terms()
        .iter()
        .map(|term| Pattern::new(folded(term)))
        .filter(|pattern| !pattern.word.is_empty())
        .collect();
    let mut best: Option<Fit> = None;
    for (index, (_, text)) in fields.iter().enumerate() {
        if text.is_empty() {
            continue;
        }
        let letters = folded(text);
        let starts: Vec<usize> = patterns
            .iter()
            .filter_map(|pattern| pattern.first_in(&letters))
            .collect();
        let words = starts.len();
        let Some(first) = starts.into_iter().min() else {
            continue;
        };
        if best.as_ref().is_none_or(|best| words > best.words) {
            best = Some(Fit {
                index,
                words,
                first,
                text: letters,
            });
        }
        if words == patterns.len() {
            break;
        }
    }
    if let Some(fit) = best {
        let (field, text) = fields[fit.index];
        return Located {
            field,
            snippet: snippet(text, &fit, &patterns),
        };
    }
    let (field, text) = fields
        .iter()
        .find(|(_, text)| !text.is_empty())
        .or(fields.first())
        .copied()
        .unwrap_or((SearchField::Title, ""));
    let letters: Vec<char> = text.chars().collect();
    let end = window_end(&letters, 0, 0);
    Located {
        field,
        snippet: render(&letters, 0, end, &[]),
    }
}

/// The words of a query, built once to find them in many texts.
#[derive(Debug)]
pub struct TextMatcher {
    patterns: Vec<Pattern>,
}

impl TextMatcher {
    #[must_use]
    pub fn new(query: &SearchQuery) -> Self {
        let patterns = query
            .terms()
            .iter()
            .map(|term| Pattern::new(folded(term)))
            .filter(|pattern| !pattern.word.is_empty())
            .collect();
        Self { patterns }
    }

    /// The first field holding every word, with the text around the first match.
    #[must_use]
    pub fn find(&self, fields: &[(SearchField, &str)]) -> Option<Located> {
        if self.patterns.is_empty() {
            return None;
        }
        for (field, text) in fields {
            if text.is_empty() {
                continue;
            }
            let letters = folded(text);
            let mut first = usize::MAX;
            let mut every = true;
            for pattern in &self.patterns {
                if let Some(at) = pattern.first_in(&letters) {
                    first = first.min(at);
                } else {
                    every = false;
                    break;
                }
            }
            if every {
                let fit = Fit {
                    index: 0,
                    words: self.patterns.len(),
                    first,
                    text: letters,
                };
                return Some(Located {
                    field: *field,
                    snippet: snippet(text, &fit, &self.patterns),
                });
            }
        }
        None
    }

    /// Whether every word is in some text, as the words of one row may be split between texts.
    #[must_use]
    pub fn covers(&self, texts: &[&str]) -> bool {
        if self.patterns.is_empty() {
            return false;
        }
        let mut missing: Vec<&Pattern> = self.patterns.iter().collect();
        for text in texts.iter().filter(|text| !text.is_empty()) {
            let letters = folded(text);
            missing.retain(|pattern| pattern.first_in(&letters).is_none());
            if missing.is_empty() {
                return true;
            }
        }
        false
    }

    /// The text around the first match when the text holds every word.
    #[must_use]
    pub fn snippet_of(&self, text: &str) -> Option<String> {
        self.find(&[(SearchField::Body, text)])
            .map(|located| located.snippet)
    }
}

/// The end of a window from `start`, at a word boundary after `keep` letters.
fn window_end(letters: &[char], start: usize, keep: usize) -> usize {
    let total = letters.len();
    let mut end = (start + SNIPPET_CHARS).min(total);
    if end < total
        && !letters[end].is_whitespace()
        && let Some(gap) = letters[keep..end]
            .iter()
            .rposition(|letter| letter.is_whitespace())
        && gap > 0
    {
        // cut at a word boundary unless the match itself reaches that far
        end = keep + gap;
    }
    while end > start && letters[end - 1].is_whitespace() {
        end -= 1;
    }
    end
}

/// The window of the text around the first match with every match in it marked.
fn snippet(text: &str, fit: &Fit, patterns: &[Pattern]) -> String {
    let letters: Vec<char> = text.chars().collect();
    let total = letters.len();
    let mut start = fit
        .first
        .saturating_sub(SNIPPET_BEFORE)
        .min(total.saturating_sub(SNIPPET_CHARS));
    if start > 0 && !letters[start - 1].is_whitespace() {
        start = match letters[start..fit.first]
            .iter()
            .position(|letter| letter.is_whitespace())
        {
            Some(gap) => {
                let mut next = start + gap;
                while next < fit.first && letters[next].is_whitespace() {
                    next += 1;
                }
                next
            }
            None => fit.first,
        };
    }
    let end = window_end(&letters, start, fit.first);
    let window = &fit.text[start..end];
    let mut marked = vec![0_i32; window.len() + 1];
    for pattern in patterns {
        pattern.scan(window, |at| {
            marked[at] += 1;
            marked[at + pattern.word.len()] -= 1;
            true
        });
    }
    render(&letters, start, end, &marked)
}

/// The letters `start..end` with the marked ones between the match marks and cuts as `...`.
fn render(letters: &[char], start: usize, end: usize, marked: &[i32]) -> String {
    let mut out = String::new();
    let text_before = letters[..start]
        .iter()
        .any(|letter| !letter.is_whitespace());
    if text_before {
        out.push_str(SNIPPET_CUT);
    }
    let mut depth = 0;
    let mut open = false;
    // a window never starts with a space
    let mut spaced = true;
    for (at, letter) in letters[start..end].iter().enumerate() {
        depth += marked.get(at).copied().unwrap_or(0);
        let inside = depth > 0;
        if inside && !open {
            out.push(MATCH_START);
        } else if !inside && open {
            out.push(MATCH_END);
        }
        open = inside;
        if letter.is_whitespace() || *letter == MATCH_START || *letter == MATCH_END {
            if !spaced {
                out.push(' ');
            }
            spaced = true;
        } else {
            out.push(*letter);
            spaced = false;
        }
    }
    if open {
        out.push(MATCH_END);
    }
    if letters[end..].iter().any(|letter| !letter.is_whitespace()) {
        out.push_str(SNIPPET_CUT);
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests fail loudly")]

    use super::*;

    fn query(text: &str) -> SearchQuery {
        SearchQuery::parse(text).unwrap()
    }

    fn mark(text: &str) -> String {
        text.replace('[', &MATCH_START.to_string())
            .replace(']', &MATCH_END.to_string())
    }

    fn found(text: &str, words: &str) -> String {
        locate(&query(words), &[(SearchField::Body, text)]).snippet
    }

    #[test]
    fn queries_split_words_and_quote_them_for_fts() {
        let parsed = query("  WAL \"x\" mode wal ab");
        assert_eq!(
            parsed.fts_match().as_deref(),
            Some("\"wal\" AND \"\"\"x\"\"\" AND \"mode\"")
        );
        assert_eq!(parsed.short_terms(), [["AB", "Ab", "aB", "ab"]]);
        assert_eq!(parsed.terms(), ["wal", "\"x\"", "mode", "ab"]);
        assert!(query(" ").is_empty());
        assert_eq!(query("ab").fts_match(), None);
    }

    #[test]
    fn queries_have_bounds() {
        assert_eq!(
            SearchQuery::parse(&"x".repeat(SEARCH_QUERY_MAX + 1)),
            Err(SearchQueryError::TooLong)
        );
        assert!(SearchQuery::parse(&"x".repeat(SEARCH_QUERY_MAX)).is_ok());
        let words: Vec<String> = (0..=SEARCH_TERMS_MAX).map(|n| format!("word{n}")).collect();
        assert_eq!(
            SearchQuery::parse(&words.join(" ")),
            Err(SearchQueryError::TooManyTerms)
        );
        assert!(SearchQuery::parse(&words[..SEARCH_TERMS_MAX].join(" ")).is_ok());
        assert!(SearchQuery::parse("a b c d long words").is_ok());
        assert_eq!(
            SearchQuery::parse("a b c d e"),
            Err(SearchQueryError::TooManyShortTerms)
        );
    }

    #[test]
    fn a_control_character_in_a_word_is_refused_but_white_space_splits() {
        for bad in ["abc\0def", "\u{2}x", "ab\u{3}", "a\u{7f}", "ok \u{1b}[0m"] {
            assert_eq!(
                SearchQuery::parse(bad),
                Err(SearchQueryError::Control),
                "{bad:?}"
            );
        }
        assert_eq!(
            SearchFilter::parse(&request("abc\0def")),
            Err(SearchError::Query(SearchQueryError::Control))
        );
        assert_eq!(query("one\ttwo\nthree").terms(), ["one", "two", "three"]);
    }

    fn request(q: &str) -> SearchRequest<'_> {
        SearchRequest {
            q,
            ..SearchRequest::default()
        }
    }

    #[test]
    fn an_empty_search_is_refused() {
        assert_eq!(
            SearchFilter::parse(&request("  \t")),
            Err(SearchError::QueryEmpty)
        );
        assert_eq!(
            SearchFilter::parse(&request(&"x".repeat(SEARCH_QUERY_MAX + 1))),
            Err(SearchError::Query(SearchQueryError::TooLong))
        );
    }

    #[test]
    fn a_filter_has_defaults_and_checks_every_part() {
        let filter = SearchFilter::parse(&request("wal")).unwrap();
        assert_eq!(filter.limit, 20);
        assert_eq!(filter.kinds_in_play(), SearchKind::VARIANTS);
        assert_eq!(filter.statuses_for(SearchKind::Note), None);
        let asked = SearchRequest {
            q: "wal",
            kinds: Some(" note, ticket,note,, "),
            status: Some("done,open"),
            label: Some("UI, ui ,db"),
            from: Some(5),
            to: Some(6),
            limit: Some(100),
        };
        let filter = SearchFilter::parse(&asked).unwrap();
        assert_eq!(
            filter.kinds_in_play(),
            [SearchKind::Ticket, SearchKind::Note]
        );
        assert_eq!(filter.labels, ["UI", "db"]);
        assert_eq!(filter.from, Some(Timestamp::from_millis(5)));
        assert_eq!(filter.to, Some(Timestamp::from_millis(6)));
        assert_eq!(filter.limit, 100);
        let blank = SearchRequest {
            q: "wal",
            kinds: Some(" "),
            status: Some(","),
            label: Some(""),
            ..SearchRequest::default()
        };
        assert_eq!(
            SearchFilter::parse(&blank).unwrap().kinds_in_play().len(),
            4
        );
    }

    #[test]
    fn unknown_values_and_bad_numbers_are_refused() {
        let with = |change: fn(&mut SearchRequest<'static>)| {
            let mut request = SearchRequest {
                q: "wal",
                ..SearchRequest::default()
            };
            change(&mut request);
            SearchFilter::parse(&request).unwrap_err()
        };
        assert_eq!(
            with(|r| r.kinds = Some("run,plan")),
            SearchError::InvalidKind(String::from("plan"))
        );
        assert_eq!(
            with(|r| r.status = Some("done,late")),
            SearchError::InvalidStatus(String::from("late"))
        );
        let long = "l".repeat(101);
        let request = SearchRequest {
            q: "wal",
            label: Some(&long),
            ..SearchRequest::default()
        };
        assert_eq!(
            SearchFilter::parse(&request),
            Err(SearchError::Label(RuleError::LabelTooLong {
                label: "l".repeat(30),
                length: 101
            }))
        );
        assert_eq!(with(|r| r.from = Some(-1)), SearchError::FromNegative);
        assert_eq!(with(|r| r.to = Some(-1)), SearchError::ToNegative);
        assert_eq!(
            with(|r| (r.from, r.to) = (Some(7), Some(7))),
            SearchError::RangeReversed
        );
        assert_eq!(
            with(|r| (r.from, r.to) = (Some(8), Some(7))),
            SearchError::RangeReversed
        );
        assert_eq!(with(|r| r.limit = Some(0)), SearchError::InvalidLimit(0));
        assert_eq!(
            with(|r| r.limit = Some(101)),
            SearchError::InvalidLimit(101)
        );
        assert_eq!(with(|r| r.limit = Some(-5)), SearchError::InvalidLimit(-5));
        let labels = (0..=SEARCH_LABELS_MAX)
            .map(|n| format!("l{n}"))
            .collect::<Vec<_>>()
            .join(",");
        let request = SearchRequest {
            q: "wal",
            label: Some(&labels),
            ..SearchRequest::default()
        };
        assert_eq!(
            SearchFilter::parse(&request),
            Err(SearchError::TooManyLabels)
        );
    }

    #[test]
    fn statuses_pick_the_kinds_and_a_board_leaves_out_questions() {
        let parse = |status: &str| {
            SearchFilter::parse(&SearchRequest {
                q: "wal",
                status: Some(status),
                ..SearchRequest::default()
            })
            .unwrap()
        };
        let filter = parse("done");
        assert_eq!(filter.kinds_in_play(), [SearchKind::Ticket]);
        assert_eq!(
            filter.statuses_for(SearchKind::Ticket),
            Some(vec![SearchStatus::Done])
        );
        let filter = parse("open,planned");
        assert_eq!(
            filter.kinds_in_play(),
            [SearchKind::Ticket, SearchKind::Question, SearchKind::Note]
        );
        assert_eq!(
            filter.statuses_for(SearchKind::Question),
            Some(vec![SearchStatus::Open])
        );
        assert_eq!(
            filter.statuses_for(SearchKind::Ticket),
            Some(vec![SearchStatus::Planned])
        );
        assert_eq!(parse("promoted").kinds_in_play(), [SearchKind::Note]);
        let filter = parse("failed,timed-out,done");
        assert_eq!(
            filter.kinds_in_play(),
            [SearchKind::Ticket, SearchKind::Run]
        );
        assert_eq!(
            filter.statuses_for(SearchKind::Run),
            Some(vec![SearchStatus::Failed, SearchStatus::TimedOut])
        );
        assert_eq!(parse("lost").kinds_in_play(), [SearchKind::Run]);
        assert_eq!(parse("answered").kinds_in_play(), [SearchKind::Question]);
        let mut filter = parse("open");
        filter.board = Some(Id::from_uuid(Uuid::from_u128(1)));
        assert_eq!(filter.kinds_in_play(), [SearchKind::Note]);
        let mut filter = SearchFilter::parse(&request("wal")).unwrap();
        filter.board = Some(Id::from_uuid(Uuid::from_u128(1)));
        assert_eq!(
            filter.kinds_in_play(),
            [SearchKind::Ticket, SearchKind::Note, SearchKind::Run]
        );
    }

    #[test]
    fn every_status_belongs_to_the_kinds_that_have_it() {
        for status in SearchStatus::VARIANTS {
            let kinds: Vec<SearchKind> = SearchKind::VARIANTS
                .iter()
                .copied()
                .filter(|kind| status.applies_to(*kind))
                .collect();
            assert!(!kinds.is_empty(), "{status:?} fits no kind");
            assert_eq!(status.as_str().parse::<SearchStatus>(), Ok(*status));
        }
        assert_eq!(SearchStatus::NotNeeded.as_str(), "not-needed");
        assert_eq!(SearchField::DecisionReason.as_str(), "decision-reason");
        assert_eq!(SearchField::AbortReason.as_str(), "abort-reason");
        assert_eq!(SearchStatus::TimedOut.as_str(), "timed-out");
    }

    #[test]
    fn the_matcher_wants_every_word_in_one_text() {
        let matcher = TextMatcher::new(&query("harbour GATE"));
        let found = matcher
            .find(&[
                (SearchField::Label, "only the harbour"),
                (SearchField::Error, "the Gate of the HARBOUR failed"),
                (SearchField::AbortReason, "harbour gate"),
            ])
            .unwrap();
        assert_eq!(found.field, SearchField::Error);
        assert_eq!(found.snippet, mark("the [Gate] of the [HARBOUR] failed"));
        assert_eq!(matcher.find(&[(SearchField::Label, "harbour")]), None);
        let apart = [
            (SearchField::Label, "harbour"),
            (SearchField::Error, "gate"),
        ];
        assert_eq!(matcher.find(&apart), None);
        assert_eq!(matcher.find(&[(SearchField::Label, "")]), None);
        assert_eq!(
            matcher.snippet_of("gate to the harbour"),
            Some(mark("[gate] to the [harbour]"))
        );
        assert_eq!(matcher.snippet_of("gate"), None);
    }

    #[test]
    fn the_words_of_a_row_may_be_split_between_its_texts() {
        let matcher = TextMatcher::new(&query("harbour GATE"));
        assert!(matcher.covers(&["the harbour", "", "a Gate"]));
        assert!(matcher.covers(&["gate harbour"]));
        assert!(!matcher.covers(&["harbour", "harbour harbour"]));
        assert!(!matcher.covers(&[]));
        assert!(!matcher.covers(&["", ""]));
    }

    #[test]
    fn the_matcher_folds_like_locate() {
        let matcher = TextMatcher::new(&query("stra\u{df}e \u{3c3}"));
        assert_eq!(
            matcher.snippet_of("Stra\u{df}e \u{3a3}x"),
            Some(mark("[Stra\u{df}e] [\u{3a3}]x"))
        );
        assert_eq!(matcher.snippet_of("STRASSE \u{3c3}"), None);
    }

    #[test]
    fn a_word_is_marked_wherever_it_occurs_in_the_window() {
        assert_eq!(
            found("The WAL mode keeps wal files", "wal"),
            mark("The [WAL] mode keeps [wal] files")
        );
        assert_eq!(found("aaa", "aa"), mark("[aaa]"));
        assert_eq!(found("abcd", "ab cd"), mark("[abcd]"));
    }

    #[test]
    fn words_under_three_characters_are_found_and_marked() {
        assert_eq!(found("Go to the Moon", "to go"), mark("[Go] [to] the Moon"));
        assert_eq!(found("x = 1", "1"), mark("x = [1]"));
    }

    #[test]
    fn matching_folds_letter_by_letter_so_positions_never_shift() {
        // the lowercase of a dotted capital I is two characters, so the letter stays
        assert_eq!(
            found("\u{130}stanbul is big", "stan"),
            mark("\u{130}[stan]bul is big")
        );
        assert_eq!(
            found("\u{c4}pfel and \u{e4}pfel", "\u{e4}pfel"),
            mark("[\u{c4}pfel] and [\u{e4}pfel]")
        );
        assert_eq!(found("Stra\u{df}e", "stra\u{df}e"), mark("[Stra\u{df}e]"));
        assert_eq!(
            found("STRASSE Stra\u{df}e", "ra\u{df}"),
            mark("STRASSE St[ra\u{df}]e")
        );
        // a three byte capital becomes a one byte letter without moving later marks
        assert_eq!(
            found("\u{212a}elvin kelvin", "kelvin"),
            mark("[\u{212a}elvin] [kelvin]")
        );
    }

    #[test]
    fn letters_the_tokenizer_folds_match_too() {
        assert_eq!(
            found("\u{392}\u{392}\u{3a3} x", "\u{3b2}\u{3b2}\u{3c2}"),
            mark("[\u{392}\u{392}\u{3a3}] x")
        );
        assert_eq!(
            found("\u{3b2}\u{3b2}\u{3c2} x", "\u{392}\u{392}\u{3a3}"),
            mark("[\u{3b2}\u{3b2}\u{3c2}] x")
        );
        assert_eq!(found("\u{17f}tone", "stone"), mark("[\u{17f}tone]"));
        assert_eq!(found("\u{b5}m", "\u{3bc}m"), mark("[\u{b5}m]"));
    }

    #[test]
    fn a_long_text_is_cut_at_word_boundaries_with_dots() {
        let text = format!(
            "{} needle {}",
            "before ".repeat(30).trim_end(),
            "after ".repeat(30).trim_end()
        );
        let snippet = found(&text, "needle");
        assert!(snippet.starts_with("...before"), "{snippet}");
        assert!(snippet.ends_with("after..."), "{snippet}");
        assert!(snippet.contains(&mark("[needle]")));
        assert!(snippet.chars().count() < SNIPPET_CHARS + 20, "{snippet}");
        let near = found(&format!("needle {}", "word ".repeat(80)), "needle");
        assert!(near.starts_with(&mark("[needle]")), "{near}");
        assert!(near.ends_with("word..."), "{near}");
    }

    fn visible(snippet: &str) -> String {
        snippet.replace([MATCH_START, MATCH_END], "")
    }

    #[test]
    fn a_match_near_the_end_still_shows_a_full_window() {
        let text = format!("{}needle end", "word ".repeat(56));
        let snippet = found(&text, "needle");
        assert!(snippet.starts_with("...word"), "{snippet}");
        assert!(snippet.ends_with(&format!("{} end", mark("[needle]"))));
        assert!(snippet.contains(&mark("[needle]")));
        // the window reaches back to fill the characters the text has after the match
        assert_eq!(visible(&snippet).chars().count(), SNIPPET_CHARS + 3);
        let just = format!("{}needle", "word ".repeat(40));
        assert!(!found(&just, "needle").ends_with("..."));
    }

    #[test]
    fn a_short_field_is_shown_whole_without_dots() {
        let text = format!("{}needle {}", "word ".repeat(20), "tail ".repeat(8));
        assert!(text.chars().count() < SNIPPET_CHARS);
        let expected = text.trim_end().replace("needle", "[needle]");
        assert_eq!(found(&text, "needle"), mark(&expected));
        let almost = format!("{}needle{}", "w".repeat(100), "t".repeat(54));
        let snippet = found(&almost, "needle");
        assert!(!snippet.contains("..."), "{snippet}");
    }

    #[test]
    fn a_window_never_starts_with_a_space() {
        assert_eq!(found("   needle here", "needle"), mark("[needle] here"));
        let text = format!(
            "{}{}needle{}",
            "b".repeat(10),
            " ".repeat(60),
            " x".repeat(100)
        );
        let snippet = found(&text, "needle");
        assert!(
            snippet.starts_with(&format!("...{}", mark("[needle]"))),
            "{snippet}"
        );
        let spaced = format!("{}needle{}", " ".repeat(60), " x".repeat(100));
        let snippet = found(&spaced, "needle");
        assert!(snippet.starts_with(&mark("[needle]")), "{snippet}");
    }

    #[test]
    fn a_match_inside_a_huge_word_still_shows() {
        let text = format!("{}needle{}", "a".repeat(400), "b".repeat(400));
        let snippet = found(&text, "needle");
        assert!(
            snippet.starts_with(&format!("...{MATCH_START}")),
            "{snippet}"
        );
        assert!(snippet.contains(&mark("[needle]")));
    }

    #[test]
    fn whitespace_runs_and_match_marks_in_the_text_collapse() {
        assert_eq!(
            found("one\n\n  two\u{2}\u{3}three needle", "needle"),
            mark("one two three [needle]")
        );
    }

    #[test]
    fn the_first_field_with_every_word_wins() {
        let fields = [
            (SearchField::Title, "Fix login"),
            (SearchField::Description, "The login page and the cache"),
            (SearchField::Plan, "login cache"),
        ];
        let hit = locate(&query("cache login"), &fields);
        assert_eq!(hit.field, SearchField::Description);
        assert_eq!(hit.snippet, mark("The [login] page and the [cache]"));
        assert_eq!(locate(&query("login"), &fields).field, SearchField::Title);
    }

    #[test]
    fn words_spread_over_fields_show_the_field_with_most_of_them() {
        let fields = [
            (SearchField::Title, "Fix login"),
            (SearchField::Description, ""),
            (SearchField::Plan, "cache then login again"),
        ];
        let hit = locate(&query("login cache zzz"), &fields);
        assert_eq!(hit.field, SearchField::Plan);
        assert_eq!(hit.snippet, mark("[cache] then [login] again"));
        let tie = locate(&query("fix cache"), &fields);
        assert_eq!(tie.field, SearchField::Title);
    }

    #[test]
    fn a_text_without_any_word_still_gets_a_plain_snippet() {
        let fields = [
            (SearchField::Title, ""),
            (SearchField::Body, "nothing to see here"),
        ];
        let hit = locate(&query("zzz"), &fields);
        assert_eq!(hit.field, SearchField::Body);
        assert_eq!(hit.snippet, "nothing to see here");
        assert_eq!(locate(&query("zzz"), &[]).snippet, "");
    }

    #[test]
    fn a_long_text_without_any_word_is_cut_at_a_word_boundary() {
        let text = "word ".repeat(100);
        let hit = locate(&query("zzz"), &[(SearchField::Body, text.as_str())]);
        assert!(hit.snippet.starts_with("word word"), "{}", hit.snippet);
        assert!(hit.snippet.ends_with("word..."), "{}", hit.snippet);
        assert!(hit.snippet.chars().count() <= SNIPPET_CHARS + 3);
    }

    #[test]
    fn a_huge_text_is_searched_in_one_pass() {
        let text = format!("{}needle", "ab ".repeat(1_000_000));
        let hit = locate(&query("needle ab"), &[(SearchField::Body, text.as_str())]);
        assert!(hit.snippet.contains(&mark("[ab]")));
    }
}
