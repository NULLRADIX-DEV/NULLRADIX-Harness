//! Reads the answer of a draft run: the JSON array of tickets, typed field by field.

use nullradix_domain::doc_draft::ReadSource;
use nullradix_domain::ticket_draft::{
    DRAFT_ANSWER_MAX, DRAFTS_MAX, DraftError, DraftFields, DraftSet, assemble, read_draft,
    read_source,
};
use serde_json::{Map, Value};

/// Reads the drafts from the text of the answer: the array from the first `[` to the last `]`.
pub fn parse_answer(answer: &str) -> Result<DraftSet, DraftError> {
    if answer.len() > DRAFT_ANSWER_MAX {
        return Err(DraftError::AnswerTooLarge);
    }
    let items = answer_items(answer)?;
    // the items beyond the cap are counted, not read
    let read = items
        .iter()
        .take(DRAFTS_MAX)
        .map(|item| fields(item).and_then(|fields| read_draft(&fields)))
        .collect();
    Ok(assemble(read, items.len()))
}

fn answer_items(answer: &str) -> Result<Vec<Value>, DraftError> {
    let start = answer.find('[').ok_or(DraftError::AnswerNotArray)?;
    let end = answer
        .rfind(']')
        .filter(|end| *end > start)
        .ok_or(DraftError::AnswerNotArray)?;
    serde_json::from_str(&answer[start..=end]).map_err(|_| DraftError::AnswerNotArray)
}

/// The fields of one item; a field of the wrong type is the reason to drop the item.
fn fields(item: &Value) -> Result<DraftFields<'_>, String> {
    let item = item.as_object().ok_or("the item is not an object")?;
    Ok(DraftFields {
        title: text(item, "title")?,
        description: text(item, "description")?,
        acceptance: text(item, "acceptance")?,
        steps: texts(item, "steps")?,
        labels: texts(item, "labels")?,
        depends_on: positions(item)?,
        source: source(item),
    })
}

/// The place of the item in a document; a wrong one never drops the item, only itself.
fn source(item: &Map<String, Value>) -> Option<Result<ReadSource, String>> {
    let value = match item.get("source") {
        None | Some(Value::Null) => return None,
        Some(value) => value,
    };
    let Some(place) = value.as_object() else {
        return Some(Err(String::from("it is not an object")));
    };
    let heading = match place.get("heading") {
        None | Some(Value::Null) => None,
        Some(Value::String(heading)) => Some(heading.as_str()),
        Some(_) => return Some(Err(String::from("the heading is not text"))),
    };
    let line = |name: &str| place.get(name).and_then(Value::as_u64);
    Some(read_source(heading, line("startLine"), line("endLine")))
}

fn text<'a>(item: &'a Map<String, Value>, name: &str) -> Result<Option<&'a str>, String> {
    match item.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        Some(_) => Err(format!("the {name} is not text")),
    }
}

fn texts<'a>(item: &'a Map<String, Value>, name: &str) -> Result<Vec<&'a str>, String> {
    match item.get(name) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(values)) => values
            .iter()
            .map(|value| {
                value
                    .as_str()
                    .ok_or_else(|| format!("the {name} are not a list of texts"))
            })
            .collect(),
        Some(_) => Err(format!("the {name} are not a list of texts")),
    }
}

/// A number that is no whole number from 0 is none; an entry that is no number drops the item.
fn positions(item: &Map<String, Value>) -> Result<Vec<Option<usize>>, String> {
    const WRONG: &str = "the dependencies are not a list of numbers";
    match item.get("dependsOn") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(values)) => values
            .iter()
            .map(|value| match value {
                Value::Number(number) => Ok(number
                    .as_u64()
                    .and_then(|index| usize::try_from(index).ok())),
                _ => Err(String::from(WRONG)),
            })
            .collect(),
        Some(_) => Err(String::from(WRONG)),
    }
}

#[cfg(test)]
mod tests {
    use nullradix_domain::ticket_draft::{DRAFTS_MAX, DroppedDraft};
    use serde_json::json;

    use super::*;

    fn item(title: &str) -> Value {
        json!({
            "title": title,
            "description": format!("About {title}"),
            "acceptance": format!("- {title} works"),
            "steps": ["First"],
            "labels": ["backend"],
            "dependsOn": [],
        })
    }

    fn with(mut item: Value, field: &str, value: Value) -> Value {
        item[field] = value;
        item
    }

    fn parse(items: &[Value]) -> DraftSet {
        parse_answer(&serde_json::to_string(items).unwrap()).unwrap()
    }

    fn titles(set: &DraftSet) -> Vec<&str> {
        set.drafts
            .iter()
            .map(|draft| draft.title.as_str())
            .collect()
    }

    fn reasons(set: &DraftSet) -> Vec<(usize, &str)> {
        set.dropped
            .iter()
            .map(|DroppedDraft { index, reason }| (*index, reason.as_str()))
            .collect()
    }

    #[test]
    fn a_clean_answer_becomes_drafts_without_drops() {
        let set = parse(&[item("A"), with(item("B"), "dependsOn", json!([0]))]);
        assert_eq!(set.dropped, Vec::new());
        assert_eq!(titles(&set), ["A", "B"]);
        assert_eq!(set.drafts[0].description.as_deref(), Some("About A"));
        assert_eq!(set.drafts[0].acceptance.as_deref(), Some("- A works"));
        assert_eq!(set.drafts[0].steps, ["First"]);
        assert_eq!(set.drafts[0].labels, ["backend"]);
        assert_eq!(set.drafts[1].depends_on, [0]);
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
            "no tickets today",
            "{\"title\":\"A\"}",
            "] before [",
            "[not json]",
            "[{\"title\":\"A\"}",
        ] {
            assert_eq!(
                parse_answer(answer),
                Err(DraftError::AnswerNotArray),
                "{answer}"
            );
        }
    }

    #[test]
    fn an_answer_one_byte_over_the_cap_is_refused_before_it_is_read() {
        let filler = " ".repeat(DRAFT_ANSWER_MAX - 2);
        let at_cap = format!("[]{filler}");
        assert_eq!(at_cap.len(), DRAFT_ANSWER_MAX);
        assert_eq!(parse_answer(&at_cap).unwrap().drafts, Vec::new());
        let over = format!("[]{filler} ");
        assert_eq!(parse_answer(&over), Err(DraftError::AnswerTooLarge));
    }

    #[test]
    fn the_cap_counts_bytes_not_characters() {
        let wide = "\u{e9}".repeat(DRAFT_ANSWER_MAX / 2);
        let answer = format!("[]{wide}");
        assert_eq!(parse_answer(&answer), Err(DraftError::AnswerTooLarge));
    }

    #[test]
    fn sixteen_items_keep_fifteen_and_report_the_last_one() {
        let items: Vec<Value> = (1..=16).map(|n| item(&format!("T{n}"))).collect();
        let set = parse(&items);
        assert_eq!(set.drafts.len(), DRAFTS_MAX);
        assert_eq!(titles(&set).last(), Some(&"T15"));
        assert_eq!(
            reasons(&set),
            [(15, "ticket #16 left out, at most 15 are kept")]
        );
        assert_eq!(parse(&items[..15]).dropped, Vec::new());
    }

    #[test]
    fn an_item_without_a_usable_title_is_dropped_with_its_position() {
        let set = parse(&[
            item("A"),
            with(item("B"), "title", json!("  ")),
            with(item("C"), "title", Value::Null),
            json!({ "description": "no title at all" }),
            with(item("E"), "title", json!("x".repeat(401))),
        ]);
        assert_eq!(titles(&set), ["A"]);
        assert_eq!(
            reasons(&set),
            [
                (1, "the title is missing"),
                (2, "the title is missing"),
                (3, "the title is missing"),
                (4, "the title has more than 400 characters"),
            ]
        );
    }

    #[test]
    fn a_field_of_the_wrong_type_drops_the_item() {
        let set = parse(&[
            with(item("A"), "title", json!(5)),
            with(item("B"), "description", json!(["x"])),
            with(item("C"), "acceptance", json!(1)),
            with(item("D"), "steps", json!("do it")),
            with(item("E"), "steps", json!(["ok", 2])),
            with(item("F"), "labels", json!({"a": 1})),
            with(item("G"), "labels", json!([true])),
            with(item("H"), "dependsOn", json!("0")),
            json!("not an object"),
            with(item("J"), "dependsOn", json!(["0"])),
            with(item("K"), "dependsOn", json!([null])),
            with(item("L"), "dependsOn", json!([0, true])),
            item("kept"),
        ]);
        assert_eq!(titles(&set), ["kept"]);
        assert_eq!(
            reasons(&set),
            [
                (0, "the title is not text"),
                (1, "the description is not text"),
                (2, "the acceptance is not text"),
                (3, "the steps are not a list of texts"),
                (4, "the steps are not a list of texts"),
                (5, "the labels are not a list of texts"),
                (6, "the labels are not a list of texts"),
                (7, "the dependencies are not a list of numbers"),
                (8, "the item is not an object"),
                (9, "the dependencies are not a list of numbers"),
                (10, "the dependencies are not a list of numbers"),
                (11, "the dependencies are not a list of numbers"),
            ]
        );
    }

    #[test]
    fn optional_fields_may_be_missing_null_or_blank() {
        let set = parse(&[json!({
            "title": "A",
            "description": null,
            "acceptance": "  ",
            "steps": null,
            "labels": [" ", ""],
        })]);
        assert_eq!(set.dropped, Vec::new());
        let draft = &set.drafts[0];
        assert_eq!(draft.description, None);
        assert_eq!(draft.acceptance, None);
        assert_eq!(draft.steps, Vec::<String>::new());
        assert_eq!(draft.labels, Vec::<String>::new());
        assert_eq!(draft.depends_on, Vec::<usize>::new());
    }

    #[test]
    fn numbers_that_are_no_position_count_as_unknown_dependencies() {
        let set = parse(&[
            item("A"),
            with(item("B"), "dependsOn", json!([0, -1, 0.5, 99])),
        ]);
        assert_eq!(set.drafts[1].depends_on, [0]);
        assert_eq!(
            reasons(&set),
            [(
                1,
                "dependencies on a ticket left out or not in the answer: 3"
            )]
        );
    }

    #[test]
    fn an_item_beyond_the_cap_is_not_read() {
        let mut items: Vec<Value> = (1..=15).map(|n| item(&format!("T{n}"))).collect();
        items.push(with(item("T16"), "title", json!(5)));
        let set = parse(&items);
        assert_eq!(set.drafts.len(), DRAFTS_MAX);
        assert_eq!(
            reasons(&set),
            [(15, "ticket #16 left out, at most 15 are kept")]
        );
    }

    #[test]
    fn deep_nesting_is_refused_without_overflowing_the_stack() {
        let depth = 100_000;
        let answer = format!("{}{}", "[".repeat(depth), "]".repeat(depth));
        assert!(answer.len() < DRAFT_ANSWER_MAX);
        assert_eq!(parse_answer(&answer), Err(DraftError::AnswerNotArray));
        let inside = format!(
            r#"[{{"title":"A","description":{}{}}}]"#,
            "[".repeat(depth),
            "]".repeat(depth)
        );
        assert_eq!(parse_answer(&inside), Err(DraftError::AnswerNotArray));
    }

    fn placed(source: Value) -> Value {
        with(item("A"), "source", source)
    }

    #[test]
    fn a_source_is_read_with_its_heading_and_lines() {
        let set = parse(&[
            placed(json!({ "heading": " Goal ", "startLine": 3, "endLine": 9 })),
            placed(json!({ "heading": null, "startLine": 1, "endLine": 1 })),
            placed(json!({ "startLine": 2, "endLine": 2 })),
            with(item("D"), "source", Value::Null),
            item("E"),
        ]);
        assert_eq!(set.dropped, Vec::new());
        let places: Vec<_> = set
            .drafts
            .iter()
            .map(|draft| {
                draft.source.as_ref().map(|source| {
                    (
                        source.heading.as_deref(),
                        source.start_line,
                        source.end_line,
                    )
                })
            })
            .collect();
        assert_eq!(
            places,
            [
                Some((Some("Goal"), 3, 9)),
                Some((None, 1, 1)),
                Some((None, 2, 2)),
                None,
                None
            ]
        );
    }

    #[test]
    fn a_wrong_source_is_left_out_with_a_reason_and_never_the_draft() {
        let set = parse(&[
            placed(json!({ "heading": "Goal", "startLine": 5, "endLine": 4 })),
            placed(json!({ "heading": "Goal", "startLine": 0, "endLine": 4 })),
            placed(json!({ "heading": "Goal", "startLine": 1.5, "endLine": 4 })),
            placed(json!({ "heading": "Goal", "startLine": -1, "endLine": 4 })),
            placed(json!({ "heading": "Goal", "startLine": "1", "endLine": 4 })),
            placed(json!({ "heading": "Goal", "startLine": 1 })),
            placed(json!({ "heading": 7, "startLine": 1, "endLine": 2 })),
            placed(json!("lines 1-2")),
        ]);
        assert_eq!(set.drafts.len(), 8);
        assert!(set.drafts.iter().all(|draft| draft.source.is_none()));
        let range =
            "source left out: the lines must start at 1 or more and not end before they start";
        let whole = "source left out: the lines are not whole numbers";
        assert_eq!(
            reasons(&set),
            [
                (0, range),
                (1, range),
                (2, whole),
                (3, whole),
                (4, whole),
                (5, whole),
                (6, "source left out: the heading is not text"),
                (7, "source left out: it is not an object"),
            ]
        );
    }

    #[test]
    fn a_heading_over_the_limit_loses_only_itself() {
        let set = parse(&[placed(
            json!({ "heading": "x".repeat(401), "startLine": 3, "endLine": 5 }),
        )]);
        let source = set.drafts[0].source.as_ref().unwrap();
        assert_eq!(
            (
                source.heading.as_deref(),
                source.start_line,
                source.end_line
            ),
            (None, 3, 5)
        );
        assert_eq!(
            reasons(&set),
            [(
                0,
                "source heading left out: it has more than 400 characters"
            )]
        );
    }

    #[test]
    fn the_last_of_two_equal_keys_wins() {
        let set = parse_answer(r#"[{"title":"First","title":"Second"}]"#).unwrap();
        assert_eq!(titles(&set), ["Second"]);
        let set = parse_answer(r#"[{"title":"A","title":null}]"#).unwrap();
        assert_eq!(reasons(&set), [(0, "the title is missing")]);
    }
}
