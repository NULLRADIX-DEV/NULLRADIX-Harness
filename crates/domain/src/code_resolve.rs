//! Finds the symbol a reference points to, from the symbols of a repository alone.

use std::collections::HashMap;

use crate::{EdgeId, EdgeKind, Resolution, SymbolId, SymbolKind, SymbolRef};

/// A reference waiting for its target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdgeToResolve {
    pub id: EdgeId,
    pub kind: EdgeKind,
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

/// Matches references to the symbols of one repository.
#[derive(Debug)]
pub struct Resolver<'a> {
    by_path: HashMap<&'a str, Vec<&'a SymbolRef>>,
    by_name: HashMap<&'a str, Vec<&'a SymbolRef>>,
}

impl<'a> Resolver<'a> {
    #[must_use]
    pub fn new(symbols: &'a [SymbolRef]) -> Self {
        let mut by_path: HashMap<&str, Vec<&SymbolRef>> = HashMap::new();
        let mut by_name: HashMap<&str, Vec<&SymbolRef>> = HashMap::new();
        for symbol in symbols {
            by_path
                .entry(symbol.qualified_name.as_str())
                .or_default()
                .push(symbol);
            by_name
                .entry(symbol.name.as_str())
                .or_default()
                .push(symbol);
        }
        Self { by_path, by_name }
    }

    /// The target of a reference: the symbol at its path, else the only symbol of its name.
    #[must_use]
    pub fn resolve(
        &self,
        kind: EdgeKind,
        name: &str,
        path: Option<&str>,
    ) -> Option<(SymbolId, Resolution)> {
        if let Some(found) = path
            .and_then(|path| self.by_path.get(path))
            .and_then(|symbols| {
                symbols
                    .iter()
                    .filter(|symbol| accepts(kind, symbol.kind))
                    .map(|symbol| symbol.id)
                    .min()
            })
        {
            return Some((found, Resolution::Exact));
        }
        let named = self.by_name.get(name)?;
        let mut fitting = named.iter().filter(|symbol| accepts(kind, symbol.kind));
        let first = fitting.next()?;
        if fitting.next().is_none() {
            return Some((first.id, Resolution::ByName));
        }
        // an import names the thing a file brings in, not the file it lives in
        if kind == EdgeKind::Imports {
            let mut items = named
                .iter()
                .filter(|symbol| symbol.kind != SymbolKind::Module && accepts(kind, symbol.kind));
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
                target: self.resolve(edge.kind, &edge.target_name, edge.target_path.as_deref()),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn symbol(id: i64, kind: SymbolKind, qualified: &str) -> SymbolRef {
        SymbolRef {
            id: SymbolId::new(id),
            kind,
            name: qualified
                .rsplit([':', '/'])
                .next()
                .unwrap_or(qualified)
                .to_owned(),
            qualified_name: qualified.to_owned(),
        }
    }

    fn symbols() -> Vec<SymbolRef> {
        vec![
            symbol(1, SymbolKind::Module, "app::memory"),
            symbol(2, SymbolKind::Struct, "app::memory::Entry"),
            symbol(3, SymbolKind::Function, "app::memory::list"),
            symbol(4, SymbolKind::Function, "app::notes::list"),
            symbol(5, SymbolKind::Trait, "app::memory::Repository"),
            symbol(6, SymbolKind::Impl, "store::memory::<Store as Repository>"),
            symbol(7, SymbolKind::Function, "app::unique"),
            symbol(8, SymbolKind::Module, "web/Select"),
            symbol(9, SymbolKind::Function, "web/Select::Select"),
        ]
    }

    #[test]
    fn an_exact_path_wins_over_the_name() {
        let symbols = symbols();
        let resolver = Resolver::new(&symbols);
        assert_eq!(
            resolver.resolve(EdgeKind::Calls, "list", Some("app::notes::list")),
            Some((SymbolId::new(4), Resolution::Exact))
        );
    }

    #[test]
    fn a_name_matches_only_when_it_is_unique_among_fitting_symbols() {
        let symbols = symbols();
        let resolver = Resolver::new(&symbols);
        assert_eq!(
            resolver.resolve(EdgeKind::Calls, "unique", None),
            Some((SymbolId::new(7), Resolution::ByName))
        );
        assert_eq!(resolver.resolve(EdgeKind::Calls, "list", None), None);
        assert_eq!(
            resolver.resolve(EdgeKind::Calls, "list", Some("app::gone::list")),
            None
        );
        assert_eq!(resolver.resolve(EdgeKind::Calls, "missing", None), None);
    }

    #[test]
    fn a_path_nobody_has_falls_back_to_the_name() {
        let symbols = symbols();
        let resolver = Resolver::new(&symbols);
        assert_eq!(
            resolver.resolve(EdgeKind::Calls, "unique", Some("app::moved::unique")),
            Some((SymbolId::new(7), Resolution::ByName))
        );
    }

    #[test]
    fn kinds_keep_a_reference_from_hitting_the_wrong_symbol() {
        let symbols = symbols();
        let resolver = Resolver::new(&symbols);
        assert_eq!(
            resolver
                .resolve(EdgeKind::Calls, "Entry", None)
                .map(|found| found.0),
            Some(SymbolId::new(2))
        );
        assert_eq!(resolver.resolve(EdgeKind::Implements, "Entry", None), None);
        assert_eq!(
            resolver.resolve(EdgeKind::Implements, "Repository", None),
            Some((SymbolId::new(5), Resolution::ByName))
        );
        assert_eq!(resolver.resolve(EdgeKind::UsesType, "list", None), None);
        assert_eq!(
            resolver.resolve(EdgeKind::Calls, "<Store as Repository>", None),
            None
        );
    }

    #[test]
    fn an_import_prefers_the_item_over_the_file_of_the_same_name() {
        let symbols = symbols();
        let resolver = Resolver::new(&symbols);
        assert_eq!(
            resolver.resolve(EdgeKind::Imports, "Select", None),
            Some((SymbolId::new(9), Resolution::ByName))
        );
        assert_eq!(
            resolver.resolve(EdgeKind::Imports, "Select", Some("web/Select")),
            Some((SymbolId::new(8), Resolution::Exact))
        );
        assert_eq!(resolver.resolve(EdgeKind::Imports, "list", None), None);
        assert_eq!(
            resolver
                .resolve(EdgeKind::Calls, "Select", None)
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
                target_name: "unique".to_owned(),
                target_path: None,
            },
            EdgeToResolve {
                id: EdgeId::new(11),
                kind: EdgeKind::Calls,
                target_name: "nothing".to_owned(),
                target_path: None,
            },
        ];
        let targets = resolver.resolve_all(&edges);
        assert_eq!(targets[0].edge, EdgeId::new(10));
        assert_eq!(
            targets[0].target,
            Some((SymbolId::new(7), Resolution::ByName))
        );
        assert_eq!(targets[1].target, None);
    }
}
