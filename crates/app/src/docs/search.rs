//! Case-insensitive line search with an excerpt around the hit; linear in the text.

/// Characters of an excerpt at most.
const EXCERPT_CHARS: usize = 160;

fn lowercase(text: &str) -> String {
    text.chars().flat_map(char::to_lowercase).collect()
}

/// A trimmed query, lower-cased letter by letter.
pub(super) struct Needle {
    lowered: String,
    chars: usize,
}

impl Needle {
    #[must_use]
    pub(super) fn new(query: &str) -> Self {
        Self {
            lowered: lowercase(query),
            chars: query.chars().count(),
        }
    }

    /// The excerpt around the first hit in `line`, none when it has no hit.
    #[must_use]
    pub(super) fn excerpt(&self, line: &str) -> Option<String> {
        let found = lowercase(line).find(&self.lowered)?;
        let mut at: usize = 0;
        let mut lowered_bytes = 0;
        for letter in line.chars() {
            if lowered_bytes >= found {
                break;
            }
            lowered_bytes += letter.to_lowercase().map(char::len_utf8).sum::<usize>();
            at += 1;
        }
        let total = line.chars().count();
        let start = at
            .saturating_sub(EXCERPT_CHARS.saturating_sub(self.chars) / 2)
            .min(total.saturating_sub(EXCERPT_CHARS));
        let excerpt: String = line.chars().skip(start).take(EXCERPT_CHARS).collect();
        Some(excerpt.trim().to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hit_ignores_the_case_of_non_ascii_letters() {
        let needle = Needle::new("\u{e4}rger");
        assert_eq!(
            needle.excerpt("Viel \u{c4}RGER hier").as_deref(),
            Some("Viel \u{c4}RGER hier")
        );
        assert_eq!(needle.excerpt("nothing here"), None);
    }

    #[test]
    fn a_hit_after_a_letter_that_grows_when_lower_cased_is_still_found() {
        // U+0130 lower-cases to two characters
        let line = format!("{}needle", "\u{130}".repeat(200));
        let excerpt = Needle::new("NEEDLE").excerpt(&line).unwrap();
        assert!(excerpt.ends_with("needle"), "{excerpt}");
        assert_eq!(excerpt.chars().count(), EXCERPT_CHARS);
    }

    #[test]
    fn a_long_line_is_cut_around_the_hit_at_character_boundaries() {
        let line = format!("{}needle{}", "\u{e4}".repeat(300), "\u{f6}".repeat(300));
        let excerpt = Needle::new("needle").excerpt(&line).unwrap();
        assert_eq!(excerpt.chars().count(), EXCERPT_CHARS);
        assert!(excerpt.contains("needle"));
        assert!(excerpt.starts_with('\u{e4}') && excerpt.ends_with('\u{f6}'));
    }

    #[test]
    fn a_hit_at_the_ends_of_a_long_line_keeps_a_full_excerpt() {
        let tail = format!("{}needle", "x".repeat(400));
        let head = format!("needle{}", "x".repeat(400));
        let needle = Needle::new("needle");
        assert_eq!(
            needle.excerpt(&tail).unwrap().chars().count(),
            EXCERPT_CHARS
        );
        assert!(needle.excerpt(&tail).unwrap().ends_with("needle"));
        assert!(needle.excerpt(&head).unwrap().starts_with("needle"));
    }

    #[test]
    fn a_short_line_is_the_excerpt_without_its_outer_blanks() {
        assert_eq!(
            Needle::new("ab").excerpt("  an abacus  ").as_deref(),
            Some("an abacus")
        );
    }
}
