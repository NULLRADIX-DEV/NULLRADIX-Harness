#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "test support fails loudly"
)]

use nullradix_app::code_map::{CodeParser, ParseInput};
use nullradix_codemap::TreeSitterParser;
use nullradix_domain::{
    CodeLanguage, CodePackage, CodeWorkspace, EdgeKind, ParsedFile, ParsedSymbol, PythonRoots,
    Resolution, Resolver, SymbolId, SymbolRef,
};

pub(crate) fn packages() -> Vec<CodePackage> {
    vec![
        CodePackage {
            dir: "crates/store".to_owned(),
            name: "nullradix-store".to_owned(),
        },
        CodePackage {
            dir: "crates/app".to_owned(),
            name: "nullradix-app".to_owned(),
        },
    ]
}

/// The top-level Python packages the Python fixtures live in.
pub(crate) fn python_packages() -> Vec<CodePackage> {
    vec![
        CodePackage {
            dir: "src".to_owned(),
            name: "acme".to_owned(),
        },
        CodePackage {
            dir: String::new(),
            name: "tools".to_owned(),
        },
    ]
}

pub(crate) fn parse(path: &str, code: &str) -> ParsedFile {
    parse_in(&python_packages(), path, code)
}

/// A file parsed in a checkout whose top-level Python packages are `roots`.
pub(crate) fn parse_in(roots: &[CodePackage], path: &str, code: &str) -> ParsedFile {
    parse_with(roots, &CodeWorkspace::default(), path, code)
}

/// A file parsed in a checkout with the renamed dependencies and npm packages of `workspace`.
pub(crate) fn parse_with(
    roots: &[CodePackage],
    workspace: &CodeWorkspace,
    path: &str,
    code: &str,
) -> ParsedFile {
    let language = CodeLanguage::of_path(path).expect("a known language");
    let parsed = TreeSitterParser::default()
        .parse(&ParseInput {
            path,
            language,
            source: code.as_bytes(),
            packages: &packages(),
            python_roots: &PythonRoots::new(roots.to_vec()),
            workspace,
        })
        .expect("the file parses");
    assert_eq!(parsed.validate(), Ok(()));
    parsed
}

pub(crate) fn symbol<'a>(file: &'a ParsedFile, qualified: &str) -> &'a ParsedSymbol {
    file.symbols
        .iter()
        .find(|symbol| symbol.qualified_name == qualified)
        .unwrap_or_else(|| panic!("no symbol {qualified} in {:?}", names(file)))
}

pub(crate) fn position(file: &ParsedFile, qualified: &str) -> usize {
    file.symbols
        .iter()
        .position(|symbol| symbol.qualified_name == qualified)
        .unwrap_or_else(|| panic!("no symbol {qualified} in {:?}", names(file)))
}

pub(crate) fn names(file: &ParsedFile) -> Vec<String> {
    file.symbols
        .iter()
        .map(|symbol| format!("{} {}", symbol.kind.as_str(), symbol.qualified_name))
        .collect()
}

/// The references of one kind from one symbol as `(name, path)`.
pub(crate) fn edges(
    file: &ParsedFile,
    from: &str,
    kind: EdgeKind,
) -> Vec<(String, Option<String>)> {
    let at = position(file, from);
    file.edges
        .iter()
        .filter(|edge| edge.from == at && edge.kind == kind)
        .map(|edge| (edge.target_name.clone(), edge.target_path.clone()))
        .collect()
}

pub(crate) fn edge(name: &str, path: Option<&str>) -> (String, Option<String>) {
    (name.to_owned(), path.map(str::to_owned))
}

/// Several files parsed and their references resolved against each other.
pub(crate) struct Mapped {
    symbols: Vec<SymbolRef>,
    edges: Vec<(CodeLanguage, String, EdgeKind, String, Option<String>)>,
}

pub(crate) fn map(files: &[(&str, &str)]) -> Mapped {
    map_in(&python_packages(), files)
}

/// Several files of a checkout with the top-level Python packages `roots`, matched to each other.
pub(crate) fn map_in(roots: &[CodePackage], files: &[(&str, &str)]) -> Mapped {
    map_with(roots, &CodeWorkspace::default(), files)
}

/// Several files of a checkout with the renamed dependencies and npm packages of `workspace`.
pub(crate) fn map_with(
    roots: &[CodePackage],
    workspace: &CodeWorkspace,
    files: &[(&str, &str)],
) -> Mapped {
    let mut symbols = Vec::new();
    let mut edges = Vec::new();
    for (path, code) in files {
        let parsed = parse_with(roots, workspace, path, code);
        let language = CodeLanguage::of_path(path).unwrap();
        let first = symbols.len();
        for symbol in &parsed.symbols {
            symbols.push(SymbolRef {
                id: SymbolId::new(i64::try_from(symbols.len()).unwrap() + 1),
                kind: symbol.kind,
                language,
                name: symbol.name.clone(),
                qualified_name: symbol.qualified_name.clone(),
            });
        }
        for edge in &parsed.edges {
            edges.push((
                language,
                symbols[first + edge.from].qualified_name.clone(),
                edge.kind,
                edge.target_name.clone(),
                edge.target_path.clone(),
            ));
        }
    }
    Mapped { symbols, edges }
}

impl Mapped {
    /// Where the reference of `kind` to `name` from `from` leads, and how it was found.
    pub(crate) fn target(
        &self,
        from: &str,
        kind: EdgeKind,
        name: &str,
    ) -> Option<(String, Resolution)> {
        let resolver = Resolver::new(&self.symbols);
        let (language, _, _, name, path) = self
            .edges
            .iter()
            .find(|(_, owner, edge_kind, target, _)| {
                owner == from && *edge_kind == kind && target == name
            })
            .unwrap_or_else(|| panic!("no {kind:?} reference to {name} from {from}"));
        resolver
            .resolve(*language, kind, name, path.as_deref())
            .map(|(id, how)| {
                let found = self.symbols.iter().find(|symbol| symbol.id == id).unwrap();
                (found.qualified_name.clone(), how)
            })
    }
}
