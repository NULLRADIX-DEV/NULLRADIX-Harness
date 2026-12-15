//! The result of a read-only Codex run: its final message is the plan or the research.

use nullradix_domain::OptionDraft;
use serde::Deserialize;

use crate::questions::NewResearch;
use crate::tickets::PlanInput;

/// The plan as the final message gives it; other fields are ignored, as in `plan import`.
#[derive(Debug, Default, Deserialize)]
struct PlanDocument {
    plan: Option<String>,
    handbook: Option<String>,
    diagram: Option<String>,
    acceptance: Option<String>,
    status: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OptionDocument {
    title: String,
    text: String,
    #[serde(default)]
    pros: Vec<String>,
    #[serde(default)]
    cons: Vec<String>,
    #[serde(default)]
    recommended: bool,
}

/// The research as the final message gives it, in the shape of `research submit`.
#[derive(Debug, Default, Deserialize)]
struct ResearchDocument {
    context: Option<String>,
    #[serde(default)]
    options: Vec<OptionDocument>,
}

/// The JSON object of a message; a Markdown fence or a sentence around it is dropped.
fn json_object(text: &str) -> Result<&str, String> {
    let (Some(start), Some(end)) = (text.find('{'), text.rfind('}')) else {
        return Err(String::from("the final message holds no JSON object"));
    };
    if start > end {
        return Err(String::from("the final message holds no JSON object"));
    }
    Ok(&text[start..=end])
}

/// The plan of a final message, ready for the same write `plan import` makes.
pub fn plan_of(text: &str) -> Result<PlanInput, String> {
    let document: PlanDocument = serde_json::from_str(json_object(text)?)
        .map_err(|error| format!("the final message is not a plan: {error}"))?;
    Ok(PlanInput {
        plan: document.plan,
        handbook: document.handbook,
        diagram: document.diagram,
        acceptance: document.acceptance,
        status: document.status,
    })
}

/// The research of a final message, ready for the same write `research submit` makes.
pub fn research_of(text: &str) -> Result<NewResearch, String> {
    let document: ResearchDocument = serde_json::from_str(json_object(text)?)
        .map_err(|error| format!("the final message is not a research: {error}"))?;
    Ok(NewResearch {
        context: document.context,
        options: document
            .options
            .into_iter()
            .map(|option| OptionDraft {
                title: option.title,
                text: option.text,
                pros: option.pros,
                cons: option.cons,
                recommended: option.recommended,
            })
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plan_comes_out_of_a_fenced_or_bare_json_message() {
        let bare =
            plan_of(r#"{"plan": "Do it.", "handbook": "cargo test", "diagram": "graph TD"}"#)
                .unwrap();
        assert_eq!(bare.plan.as_deref(), Some("Do it."));
        assert_eq!(bare.handbook.as_deref(), Some("cargo test"));
        let fenced = plan_of("Here it is:\n```json\n{\"plan\": \"Do it.\"}\n```").unwrap();
        assert_eq!(fenced.plan.as_deref(), Some("Do it."));
    }

    #[test]
    fn a_message_without_a_plan_object_says_why() {
        assert!(
            plan_of("no plan today")
                .unwrap_err()
                .contains("no JSON object")
        );
        assert!(plan_of("{\"plan\": 5}").unwrap_err().contains("not a plan"));
    }

    #[test]
    fn a_research_keeps_its_options() {
        let json = r#"{"context": "Today.", "options": [{"title": "A", "text": "x", "pros": ["p"], "recommended": true}]}"#;
        let research = research_of(json).unwrap();
        assert_eq!(research.context.as_deref(), Some("Today."));
        assert_eq!(research.options.len(), 1);
        assert!(research.options[0].recommended);
    }
}
