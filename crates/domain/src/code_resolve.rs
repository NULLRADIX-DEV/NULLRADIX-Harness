//! Finds the symbol a reference points to, from the symbols of a repository alone.

use std::collections::{HashMap, HashSet};

use crate::{CodeLanguage, EdgeId, EdgeKind, Resolution, SymbolId, SymbolKind, SymbolRef};

/// A reference waiting for its target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdgeToResolve {
    pub id: EdgeId,
    pub kind: EdgeKind,
    /// Language of the file the reference stands in.
    pub language: CodeLanguage,
    pub target_name: String,
    pub target_path: Option<String>,
}

/// The target found for one reference, if any.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EdgeTarget {
    pub edge: EdgeId,
    pub target: Option<(SymbolId, Resolution)>,
}

/// Whether a reference of `edge` may point at a symbol of `symbol`.
#[must_use]
pub const fn accepts(edge: EdgeKind, symbol: SymbolKind) -> bool {
    use SymbolKind::{Class, Const, Enum, Function, Impl, Interface, Method, Struct, Trait, Type};
    if matches!(symbol, Impl) {
        return false;
    }
    match edge {
        EdgeKind::Imports => true,
        EdgeKind::Calls => matches!(symbol, Function | Method | Class | Struct | Const),
        EdgeKind::Extends => matches!(symbol, Class | Struct | Trait | Interface | Type),
        EdgeKind::Implements => matches!(symbol, Trait | Interface | Class | Type),
        EdgeKind::UsesType => matches!(symbol, Class | Struct | Enum | Trait | Interface | Type),
    }
}

/// The trait a method of `<Type as Trait>::name` belongs to.
fn impl_trait(qualified: &str) -> Option<&str> {
    let (_, rest) = qualified.split_once("::<")?;
    let (header, _) = rest.split_once(">::")?;
    Some(header.split_once(" as ")?.1)
}

/// Matches references to the symbols of one repository.
#[derive(Debug)]
pub struct Resolver<'a> {
    by_path: HashMap<&'a str, Vec<&'a SymbolRef>>,
    by_name: HashMap<&'a str, Vec<&'a SymbolRef>>,
    modules: HashSet<&'a str>,
}

impl<'a> Resolver<'a> {
    #[must_use]
    pub fn new(symbols: &'a [SymbolRef]) -> Self {
        let local_traits: HashSet<&str> = symbols
            .iter()
            .filter(|symbol| matches!(symbol.kind, SymbolKind::Trait | SymbolKind::Interface))
            .map(|symbol| symbol.name.as_str())
            .collect();
        let mut by_path: HashMap<&str, Vec<&SymbolRef>> = HashMap::new();
        let mut by_name: HashMap<&str, Vec<&SymbolRef>> = HashMap::new();
        let mut modules = HashSet::new();
        for symbol in symbols {
            by_path
                .entry(symbol.qualified_name.as_str())
                .or_default()
                .push(symbol);
            if matches!(symbol.kind, SymbolKind::Module | SymbolKind::Namespace) {
                modules.insert(symbol.qualified_name.as_str());
            }
            // what a foreign trait gives a type says nothing about a call that names no receiver
            let foreign =
                impl_trait(&symbol.qualified_name).is_some_and(|name| !local_traits.contains(name));
            if !foreign {
                by_name
                    .entry(symbol.name.as_str())
                    .or_default()
                    .push(symbol);
            }
        }
        Self {
            by_path,
            by_name,
            modules,
        }
    }

    /// The target of a reference: the symbol at its path, else the only symbol of its name.
    ///
    /// A path that names nothing falls back to the name only when its module exists, as with
    /// a re-export; a reference with no receiver or path names only methods.
    #[must_use]
    pub fn resolve(
        &self,
        language: CodeLanguage,
        kind: EdgeKind,
        name: &str,
        path: Option<&str>,
    ) -> Option<(SymbolId, Resolution)> {
        let script = language.is_script();
        let fits = |symbol: &SymbolRef| {
            symbol.language.is_script() == script && accepts(kind, symbol.kind)
        };
        if let Some(path) = path {
            if let Some(found) = self.by_path.get(path).and_then(|symbols| {
                symbols
                    .iter()
                    .filter(|symbol| fits(symbol))
                    .map(|symbol| symbol.id)
                    .min()
            }) {
                return Some((found, Resolution::Exact));
            }
            let reexport = path
                .rsplit_once("::")
                .is_some_and(|(module, _)| self.modules.contains(module));
            if !reexport {
                return None;
            }
        }
        let method_call = path.is_none() && kind == EdgeKind::Calls && !name.contains("::");
        let named = self.by_name.get(name)?;
        let mut fitting = named
            .iter()
            .filter(|symbol| fits(symbol))
            .filter(|symbol| !method_call || symbol.kind == SymbolKind::Method);
        let first = fitting.next()?;
        if fitting.next().is_none() {
            return Some((first.id, Resolution::ByName));
        }
        // an import names the thing a file brings in, not the file it lives in
        if kind == EdgeKind::Imports {
            let mut items = named
                .iter()
                .filter(|symbol| fits(symbol))
                .filter(|symbol| symbol.kind != SymbolKind::Module);
            let only = items.next()?;
            if items.next().is_none() {
                return Some((only.id, Resolution::ByName));
            }
        }
        None
    }

    /// The targets of `edges`, in order.
    #[must_use]
    pub fn resolve_all(&self, edges: &[EdgeToResolve]) -> Vec<EdgeTarget> {
        edges
            .iter()
            .map(|edge| EdgeTarget {
                edge: edge.id,
                target: self.resolve(
                    edge.language,
                    edge.kind,
                    &edge.target_name,
                    edge.target_path.as_deref(),
                ),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUST: CodeLanguage = CodeLanguage::Rust;

    fn symbol(id: i64, kind: SymbolKind, qualified: &str) -> SymbolRef {
        in_language(id, kind, qualified, RUST)
    }

    fn in_language(
        id: i64,
        kind: SymbolKind,
        qualified: &str,
        language: CodeLanguage,
    ) -> SymbolRef {
        SymbolRef {
            id: SymbolId::new(id),
            kind,
            language,
            name: qualified
                .rsplit([':', '/'])
                .next()
                .unwrap_or(qualified)
                .to_owned(),
            qualified_name: qualified.to_owned(),
        }
    }

    fn symbols() -> Vec<SymbolRef> {
        let script = CodeLanguage::Tsx;
        vec![
            symbol(1, SymbolKind::Module, "app::memory"),
            symbol(2, SymbolKind::Struct, "app::memory::Entry"),
            symbol(3, SymbolKind::Function, "app::memory::list"),
            symbol(4, SymbolKind::Function, "app::notes::list"),
            symbol(5, SymbolKind::Trait, "app::memory::Repository"),
            symbol(6, SymbolKind::Impl, "store::memory::<Store as Repository>"),
            symbol(7, SymbolKind::Function, "app::unique"),
            in_language(8, SymbolKind::Module, "web/Select", script),
            in_language(9, SymbolKind::Function, "web/Select::Select", script),
            symbol(10, SymbolKind::Method, "app::memory::Entry::describe"),
            symbol(11, SymbolKind::Module, "app"),
        ]
    }

    #[test]
    fn an_exact_path_wins_over_the_name() {
        let symbols = symbols();
        let resolver = Resolver::new(&symbols);
        assert_eq!(
            resolver.resolve(RUST, EdgeKind::Calls, "list", Some("app::notes::list")),
            Some((SymbolId::new(4), Resolution::Exact))
        );
    }

    #[test]
    fn a_name_matches_only_when_it_is_unique_among_fitting_symbols() {
        let symbols = symbols();
        let resolver = Resolver::new(&symbols);
        assert_eq!(
            resolver.resolve(RUST, EdgeKind::Calls, "describe", None),
            Some((SymbolId::new(10), Resolution::ByName))
        );
        assert_eq!(
            resolver.resolve(RUST, EdgeKind::Calls, "list", Some("app::memory::gone")),
            None,
            "two functions of the name"
        );
        assert_eq!(
            resolver.resolve(RUST, EdgeKind::Calls, "missing", None),
            None
        );
    }

    #[test]
    fn a_path_nobody_has_falls_back_to_the_name_only_inside_a_known_module() {
        let symbols = symbols();
        let resolver = Resolver::new(&symbols);
        assert_eq!(
            resolver.resolve(RUST, EdgeKind::Calls, "unique", Some("app::unique")),
            Some((SymbolId::new(7), Resolution::Exact))
        );
        assert_eq!(
            resolver.resolve(
                RUST,
                EdgeKind::Calls,
                "unique",
                Some("app::reexported::unique")
            ),
            None,
            "a module nobody has is no re-export"
        );
        assert_eq!(
            resolver.resolve(RUST, EdgeKind::Calls, "unique", Some("app::memory::unique")),
            Some((SymbolId::new(7), Resolution::ByName))
        );
    }

    #[test]
    fn kinds_keep_a_reference_from_hitting_the_wrong_symbol() {
        let symbols = symbols();
        let resolver = Resolver::new(&symbols);
        assert_eq!(
            resolver
                .resolve(RUST, EdgeKind::UsesType, "Entry", None)
                .map(|found| found.0),
            Some(SymbolId::new(2))
        );
        assert_eq!(
            resolver.resolve(RUST, EdgeKind::Implements, "Entry", None),
            None
        );
        assert_eq!(
            resolver.resolve(RUST, EdgeKind::Implements, "Repository", None),
            Some((SymbolId::new(5), Resolution::ByName))
        );
        assert_eq!(
            resolver.resolve(RUST, EdgeKind::UsesType, "list", None),
            None
        );
        assert_eq!(
            resolver.resolve(RUST, EdgeKind::Calls, "<Store as Repository>", None),
            None
        );
    }

    #[test]
    fn a_call_with_no_receiver_or_path_names_only_methods() {
        let symbols = symbols();
        let resolver = Resolver::new(&symbols);
        assert_eq!(
            resolver.resolve(RUST, EdgeKind::Calls, "unique", None),
            None
        );
        assert_eq!(resolver.resolve(RUST, EdgeKind::Calls, "Entry", None), None);
        assert_eq!(
            resolver.resolve(RUST, EdgeKind::Calls, "Entry", Some("app::memory::Entry")),
            Some((SymbolId::new(2), Resolution::Exact))
        );
    }

    #[test]
    fn methods_of_impls_of_foreign_traits_are_no_by_name_targets() {
        let mut symbols = symbols();
        symbols.push(symbol(
            20,
            SymbolKind::Method,
            "app::id::<Id as Clone>::clone",
        ));
        symbols.push(symbol(
            21,
            SymbolKind::Method,
            "app::id::<Id as Repository>::fetch",
        ));
        let resolver = Resolver::new(&symbols);
        assert_eq!(resolver.resolve(RUST, EdgeKind::Calls, "clone", None), None);
        assert_eq!(
            resolver.resolve(RUST, EdgeKind::Calls, "fetch", None),
            Some((SymbolId::new(21), Resolution::ByName)),
            "a local trait is no foreign one"
        );
        assert_eq!(
            resolver.resolve(
                RUST,
                EdgeKind::Calls,
                "clone",
                Some("app::id::<Id as Clone>::clone")
            ),
            Some((SymbolId::new(20), Resolution::Exact))
        );
    }

    #[test]
    fn names_match_within_one_language_family() {
        let mut symbols = symbols();
        symbols.push(symbol(30, SymbolKind::Struct, "app::Error"));
        symbols.push(in_language(
            31,
            SymbolKind::Class,
            "web/err::Failure",
            CodeLanguage::TypeScript,
        ));
        let resolver = Resolver::new(&symbols);
        let ts = CodeLanguage::TypeScript;
        assert_eq!(resolver.resolve(ts, EdgeKind::Extends, "Error", None), None);
        assert_eq!(
            resolver.resolve(RUST, EdgeKind::Extends, "Error", None),
            Some((SymbolId::new(30), Resolution::ByName))
        );
        assert_eq!(
            resolver.resolve(RUST, EdgeKind::Extends, "Failure", None),
            None
        );
        assert_eq!(
            resolver.resolve(CodeLanguage::Tsx, EdgeKind::Extends, "Failure", None),
            Some((SymbolId::new(31), Resolution::ByName)),
            "TypeScript and TSX share a family"
        );
    }

    #[test]
    fn an_import_prefers_the_item_over_the_file_of_the_same_name() {
        let symbols = symbols();
        let resolver = Resolver::new(&symbols);
        let tsx = CodeLanguage::Tsx;
        assert_eq!(
            resolver.resolve(tsx, EdgeKind::Imports, "Select", None),
            Some((SymbolId::new(9), Resolution::ByName))
        );
        assert_eq!(
            resolver.resolve(tsx, EdgeKind::Imports, "Select", Some("web/Select")),
            Some((SymbolId::new(8), Resolution::Exact))
        );
        assert_eq!(resolver.resolve(tsx, EdgeKind::Imports, "list", None), None);
        assert_eq!(
            resolver
                .resolve(tsx, EdgeKind::Calls, "Select", Some("web/Select::Select"))
                .map(|found| found.0),
            Some(SymbolId::new(9))
        );
    }

    #[test]
    fn many_references_resolve_in_order() {
        let symbols = symbols();
        let resolver = Resolver::new(&symbols);
        let edges = [
            EdgeToResolve {
                id: EdgeId::new(10),
                kind: EdgeKind::Calls,
                language: RUST,
                target_name: "describe".to_owned(),
                target_path: None,
            },
            EdgeToResolve {
                id: EdgeId::new(11),
                kind: EdgeKind::Calls,
                language: RUST,
                target_name: "nothing".to_owned(),
                target_path: None,
            },
        ];
        let targets = resolver.resolve_all(&edges);
        assert_eq!(targets[0].edge, EdgeId::new(10));
        assert_eq!(
            targets[0].target,
            Some((SymbolId::new(10), Resolution::ByName))
        );
        assert_eq!(targets[1].target, None);
    }
}
