//! Reads the answer of a question run: the JSON array of questions, typed field by field.

use nullradix_domain::doc_draft::ReadSource;
use nullradix_domain::question_draft::{
    QUESTION_ANSWER_MAX, QUESTION_DRAFTS_MAX, QuestionDraftError, QuestionDraftSet, QuestionFields,
    assemble, read_draft, read_source,
};
use serde_json::{Map, Value};

/// Reads the drafts from the text of the answer: the array from the first `[` to the last `]`.
pub(super) fn parse_answer(answer: &str) -> Result<QuestionDraftSet, QuestionDraftError> {
    if answer.len() > QUESTION_ANSWER_MAX {
        return Err(QuestionDraftError::AnswerTooLarge);
    }
    let items = answer_items(answer)?;
    // the items beyond the cap are counted, not read
    let read = items
        .iter()
        .take(QUESTION_DRAFTS_MAX)
        .map(|item| fields(item).and_then(|fields| read_draft(&fields)))
        .collect();
    Ok(assemble(read, items.len()))
}

fn answer_items(answer: &str) -> Result<Vec<Value>, QuestionDraftError> {
    let start = answer.find('[').ok_or(QuestionDraftError::AnswerNotArray)?;
    let end = answer
        .rfind(']')
        .filter(|end| *end > start)
        .ok_or(QuestionDraftError::AnswerNotArray)?;
    serde_json::from_str(&answer[start..=end]).map_err(|_| QuestionDraftError::AnswerNotArray)
}

/// The fields of one item; a field of the wrong type is the reason to drop the item.
fn fields(item: &Value) -> Result<QuestionFields<'_>, String> {
    let item = item.as_object().ok_or("the item is not an object")?;
    Ok(QuestionFields {
        title: text(item, "title")?,
        description: text(item, "description")?,
        source: source(item),
    })
}

fn text<'a>(item: &'a Map<String, Value>, name: &str) -> Result<Option<&'a str>, String> {
    match item.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        Some(_) => Err(format!("the {name} is not text")),
    }
}

/// The place of an item; what is wrong with it leaves the place out, never the item.
fn source(item: &Map<String, Value>) -> Option<Result<ReadSource, String>> {
    match item.get("source") {
        None | Some(Value::Null) => None,
        Some(Value::Object(place)) => Some(place_of(place)),
        Some(_) => Some(Err(String::from("the source is not an object"))),
    }
}

fn place_of(place: &Map<String, Value>) -> Result<ReadSource, String> {
    let heading = match place.get("heading") {
        None | Some(Value::Null) => None,
        Some(Value::String(heading)) => Some(heading.as_str()),
        Some(_) => return Err(String::from("the heading is not text")),
    };
    let line = |name: &str| place.get(name).and_then(Value::as_u64);
    read_source(heading, line("startLine"), line("endLine"))
}

#[cfg(test)]
mod tests {
    use nullradix_domain::question_draft::{QUESTION_ANSWER_MAX, QUESTION_DRAFTS_MAX};
    use serde_json::json;

    use super::*;
    use nullradix_domain::doc_draft::DraftSource;

    fn item(title: &str) -> Value {
        json!({
            "title": title,
            "description": format!("About {title}"),
            "source": { "heading": "Open", "startLine": 3, "endLine": 4 },
        })
    }

    fn with(mut item: Value, field: &str, value: Value) -> Value {
        item[field] = value;
        item
    }

    fn parse(items: &[Value]) -> QuestionDraftSet {
        parse_answer(&serde_json::to_string(items).unwrap()).unwrap()
    }

    fn titles(set: &QuestionDraftSet) -> Vec<&str> {
        set.drafts
            .iter()
            .map(|draft| draft.title.as_str())
            .collect()
    }

    fn reasons(set: &QuestionDraftSet) -> Vec<(usize, &str)> {
        set.dropped
            .iter()
            .map(|dropped| (dropped.index, dropped.reason.as_str()))
            .collect()
    }

    #[test]
    fn a_clean_answer_becomes_drafts_with_their_source_and_no_drops() {
        let set = parse(&[item("A"), item("B")]);
        assert_eq!(set.dropped, Vec::new());
        assert_eq!(titles(&set), ["A", "B"]);
        assert_eq!(set.drafts[0].description, "About A");
        assert_eq!(
            set.drafts[0].source,
            Some(DraftSource {
                heading: Some(String::from("Open")),
                start_line: 3,
                end_line: 4,
            })
        );
    }

    #[test]
    fn an_empty_array_gives_no_drafts_and_no_failure() {
        for answer in [
            "[]",
            " [ ] ",
            "No open questions:\n[]\n",
            "```json\n[]\n```",
        ] {
            let set = parse_answer(answer).unwrap();
            assert_eq!(set.drafts, Vec::new(), "{answer}");
            assert_eq!(set.dropped, Vec::new(), "{answer}");
        }
    }

    #[test]
    fn the_array_is_cut_out_of_prose_and_fences() {
        let body = serde_json::to_string(&[item("A")]).unwrap();
        let wrapped = format!("Here you go:\n```json\n{body}\n```\nAnything else?");
        assert_eq!(titles(&parse_answer(&wrapped).unwrap()), ["A"]);
    }

    #[test]
    fn an_answer_without_an_array_is_refused() {
        for answer in [
            "",
            "no questions today",
            "{\"title\":\"A\"}",
            "] before [",
            "[not json]",
            "[{\"title\":\"A\"}",
        ] {
            assert_eq!(
                parse_answer(answer),
                Err(QuestionDraftError::AnswerNotArray),
                "{answer}"
            );
        }
    }

    #[test]
    fn an_answer_one_byte_over_the_cap_is_refused_before_it_is_read() {
        let filler = " ".repeat(QUESTION_ANSWER_MAX - 2);
        let at_cap = format!("[]{filler}");
        assert_eq!(at_cap.len(), QUESTION_ANSWER_MAX);
        assert_eq!(parse_answer(&at_cap).unwrap().drafts, Vec::new());
        assert_eq!(
            parse_answer(&format!("{at_cap} ")),
            Err(QuestionDraftError::AnswerTooLarge)
        );
        // the cap counts bytes, not characters
        let wide = "\u{e9}".repeat(QUESTION_ANSWER_MAX / 2);
        assert_eq!(
            parse_answer(&format!("[]{wide}")),
            Err(QuestionDraftError::AnswerTooLarge)
        );
    }

    #[test]
    fn twenty_one_items_keep_twenty_and_the_last_is_not_read() {
        let mut items: Vec<Value> = (1..=QUESTION_DRAFTS_MAX)
            .map(|n| item(&format!("Q{n}")))
            .collect();
        assert_eq!(parse(&items).dropped, Vec::new());
        items.push(with(item("Q21"), "title", json!(5)));
        let set = parse(&items);
        assert_eq!(set.drafts.len(), QUESTION_DRAFTS_MAX);
        assert_eq!(
            reasons(&set),
            [(20, "question #21 left out, at most 20 are kept")]
        );
    }

    #[test]
    fn an_item_without_a_usable_title_or_description_is_dropped_with_its_position() {
        let set = parse(&[
            item("A"),
            with(item("B"), "title", json!("  ")),
            with(item("C"), "title", Value::Null),
            json!({ "description": "no title at all" }),
            with(item("E"), "title", json!("x".repeat(401))),
            with(item("F"), "description", json!("d".repeat(19_338))),
            with(item("G"), "description", json!("d".repeat(19_337))),
        ]);
        assert_eq!(titles(&set), ["A", "G"]);
        assert_eq!(
            reasons(&set),
            [
                (1, "the title is missing"),
                (2, "the title is missing"),
                (3, "the title is missing"),
                (4, "the title has more than 400 characters"),
                (5, "the description has more than 19337 characters"),
            ]
        );
    }

    #[test]
    fn a_field_of_the_wrong_type_drops_the_item() {
        let set = parse(&[
            with(item("A"), "title", json!(5)),
            with(item("B"), "description", json!(["x"])),
            json!("not an object"),
            item("kept"),
        ]);
        assert_eq!(titles(&set), ["kept"]);
        assert_eq!(
            reasons(&set),
            [
                (0, "the title is not text"),
                (1, "the description is not text"),
                (2, "the item is not an object"),
            ]
        );
    }

    #[test]
    fn a_source_that_breaks_a_rule_is_left_out_and_the_question_is_kept() {
        let place = |heading: Value, start: Value, end: Value| {
            with(
                item("Q"),
                "source",
                json!({ "heading": heading, "startLine": start, "endLine": end }),
            )
        };
        let set = parse(&[
            place(json!("H"), json!(0), json!(2)),
            place(json!("H"), json!(5), json!(4)),
            place(json!("H"), json!("3"), json!(4)),
            place(json!("H"), json!(-1), json!(4)),
            place(json!("H"), json!(1.5), json!(4)),
            place(json!(7), json!(1), json!(4)),
            place(json!("h".repeat(401)), json!(1), json!(4)),
            with(item("Q"), "source", json!("lines 3-4")),
            with(item("Q"), "source", json!({})),
            place(json!(null), json!(1), json!(1)),
            place(json!("h".repeat(400)), json!(1), json!(1)),
            with(item("Q"), "source", Value::Null),
        ]);
        assert_eq!(set.drafts.len(), 12);
        let kept: Vec<bool> = set
            .drafts
            .iter()
            .map(|draft| draft.source.is_some())
            .collect();
        assert_eq!(
            kept,
            [
                false, false, false, false, false, false, true, false, false, true, true, false
            ]
        );
        assert_eq!(
            reasons(&set),
            [
                (
                    0,
                    "source left out: the lines must start at 1 or more and not end before they start"
                ),
                (
                    1,
                    "source left out: the lines must start at 1 or more and not end before they start"
                ),
                (2, "source left out: the lines are not whole numbers"),
                (3, "source left out: the lines are not whole numbers"),
                (4, "source left out: the lines are not whole numbers"),
                (5, "source left out: the heading is not text"),
                (
                    6,
                    "source heading left out: it has more than 400 characters"
                ),
                (7, "source left out: the source is not an object"),
                (8, "source left out: the lines are not whole numbers"),
            ]
        );
        // a heading over the limit loses only itself, its lines stay
        let lines = |n: usize| {
            set.drafts[n]
                .source
                .as_ref()
                .map(|s| (s.heading.clone(), s.start_line))
        };
        assert_eq!(lines(6), Some((None, 1)));
        assert_eq!(set.drafts[9].source.as_ref().unwrap().heading, None);
    }

    #[test]
    fn deep_nesting_is_refused_without_overflowing_the_stack() {
        let depth = 100_000;
        let answer = format!("{}{}", "[".repeat(depth), "]".repeat(depth));
        assert!(answer.len() < QUESTION_ANSWER_MAX);
        assert_eq!(
            parse_answer(&answer),
            Err(QuestionDraftError::AnswerNotArray)
        );
    }
}
