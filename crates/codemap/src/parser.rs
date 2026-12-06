//! Reads definitions and references out of source files with tree-sitter.

use std::cell::RefCell;
use std::ops::ControlFlow;
use std::time::{Duration, Instant};

use nullradix_app::code_map::{CodeParser, ParseError, ParseInput};
use nullradix_domain::{CodeLanguage, ParsedFile};
use tree_sitter::{Language, ParseOptions, ParseState, Parser};

use crate::{csharp, python, rust, script};

/// How long one file may take before it is given up on.
const PARSE_TIMEOUT: Duration = Duration::from_secs(5);

thread_local! {
    static PARSER: RefCell<Parser> = RefCell::new(Parser::new());
}

fn grammar(language: CodeLanguage) -> Language {
    match language {
        CodeLanguage::Rust => tree_sitter_rust::LANGUAGE.into(),
        CodeLanguage::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        CodeLanguage::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
        CodeLanguage::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
        CodeLanguage::CSharp => tree_sitter_c_sharp::LANGUAGE.into(),
        CodeLanguage::Python => tree_sitter_python::LANGUAGE.into(),
    }
}

/// The tree-sitter parser of the code map.
#[derive(Debug, Clone, Copy)]
pub struct TreeSitterParser {
    timeout: Duration,
}

impl Default for TreeSitterParser {
    fn default() -> Self {
        Self {
            timeout: PARSE_TIMEOUT,
        }
    }
}

impl TreeSitterParser {
    /// A parser that gives up on a file after `timeout`.
    #[must_use]
    pub const fn with_timeout(timeout: Duration) -> Self {
        Self { timeout }
    }
}

impl CodeParser for TreeSitterParser {
    fn parse(&self, input: &ParseInput<'_>) -> Result<ParsedFile, ParseError> {
        let text = String::from_utf8_lossy(input.source);
        let bytes = text.as_bytes();
        let deadline = Instant::now() + self.timeout;
        let mut progress = |_: &ParseState| {
            if Instant::now() >= deadline {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        };
        let tree = PARSER.with(|parser| {
            let mut parser = parser.borrow_mut();
            parser
                .set_language(&grammar(input.language))
                .map_err(|error| ParseError(format!("cannot load the grammar: {error}")))?;
            let options = ParseOptions::new().progress_callback(&mut progress);
            let tree = parser.parse_with_options(
                &mut |offset, _| bytes.get(offset..).unwrap_or_default(),
                None,
                Some(options),
            );
            // a parser that gave up midway must start from scratch next time
            parser.reset();
            tree.ok_or_else(|| ParseError("parsing took too long".to_owned()))
        })?;
        // the walk over the tree answers to the same deadline as the parse
        let parsed = match input.language {
            CodeLanguage::Rust => rust::extract(
                &text,
                &tree,
                input.path,
                input.packages,
                input.workspace,
                deadline,
            ),
            CodeLanguage::TypeScript | CodeLanguage::Tsx | CodeLanguage::JavaScript => {
                script::extract(&text, &tree, input.path, input.workspace, deadline)
            }
            CodeLanguage::CSharp => csharp::extract(&text, &tree, input.path, deadline),
            CodeLanguage::Python => {
                python::extract(&text, &tree, input.path, input.python_roots, deadline)
            }
        };
        parsed.ok_or_else(|| ParseError("reading the tree took too long".to_owned()))
    }
}
