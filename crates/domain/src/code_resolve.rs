//! Finds the symbol a reference points to, from the symbols of a repository alone.

use std::collections::{HashMap, HashSet};

use crate::{
    CodeFamily, CodeLanguage, EdgeId, EdgeKind, Resolution, SymbolId, SymbolKind, SymbolRef,
};

/// Starts and separates the paths a reference may stand for when its file cannot tell which.
pub const PATH_ALTERNATIVES_SEPARATOR: char = '|';

/// In front of an alternative that stands for every split of a chain.
pub const PATH_CHAIN_MARK: char = '~';

/// Names after the module in a chain, more than a path may carry.
pub const PATH_CHAIN_LINKS_MAX: usize = 64;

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

/// Matches references to the symbols of one repository.
#[derive(Debug)]
pub struct Resolver<'a> {
    by_path: HashMap<&'a str, Vec<&'a SymbolRef>>,
    by_name: HashMap<&'a str, Vec<&'a SymbolRef>>,
    /// Modules and namespaces by the family of their language, as a path names a module of one.
    modules: HashSet<(CodeFamily, &'a str)>,
}

impl<'a> Resolver<'a> {
    #[must_use]
    pub fn new(symbols: &'a [SymbolRef]) -> Self {
        let mut by_path: HashMap<&str, Vec<&SymbolRef>> = HashMap::new();
        let mut by_name: HashMap<&str, Vec<&SymbolRef>> = HashMap::new();
        let mut modules = HashSet::new();
        for symbol in symbols {
            by_path
                .entry(symbol.qualified_name.as_str())
                .or_default()
                .push(symbol);
            if matches!(symbol.kind, SymbolKind::Module | SymbolKind::Namespace) {
                modules.insert((symbol.language.family(), symbol.qualified_name.as_str()));
            }
            // a method is reached through its type, never by its bare name
            if symbol.kind != SymbolKind::Method {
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

    /// The first fitting symbol at `path`.
    fn at(&self, path: &str, fits: impl Fn(&SymbolRef) -> bool) -> Option<SymbolId> {
        self.by_path
            .get(path)?
            .iter()
            .filter(|symbol| fits(symbol))
            .map(|symbol| symbol.id)
            .min()
    }

    /// The first fitting symbol of a chain `module::link::...::name`, longest module first.
    fn in_chain(
        &self,
        family: CodeFamily,
        chain: &str,
        fits: impl Fn(&SymbolRef) -> bool,
    ) -> Option<SymbolId> {
        let parts: Vec<&str> = chain.split("::").collect();
        let (name, rest) = parts.split_last()?;
        let (module, links) = rest.split_first()?;
        if links.len() > PATH_CHAIN_LINKS_MAX {
            return None;
        }
        let mut candidate = String::with_capacity(chain.len());
        for modules in (0..=links.len()).rev() {
            candidate.clear();
            candidate.push_str(module);
            for link in &links[..modules] {
                candidate.push('.');
                candidate.push_str(link);
            }
            // a symbol lies in a module, so an owner that is none holds nothing
            if !self.modules.contains(&(family, candidate.as_str())) {
                continue;
            }
            for link in &links[modules..] {
                candidate.push_str("::");
                candidate.push_str(link);
            }
            candidate.push_str("::");
            candidate.push_str(name);
            if let Some(found) = self.at(&candidate, &fits) {
                return Some(found);
            }
        }
        None
    }

    /// The symbol at the path of a reference, else the only fitting one; no path on a call, none.
    #[must_use]
    pub fn resolve(
        &self,
        language: CodeLanguage,
        kind: EdgeKind,
        name: &str,
        path: Option<&str>,
    ) -> Option<(SymbolId, Resolution)> {
        let family = language.family();
        let fits =
            |symbol: &SymbolRef| symbol.language.family() == family && accepts(kind, symbol.kind);
        if let Some(path) = path {
            // only C# and Python mark several paths, so `|` in a file name is none for the rest
            let marked = matches!(family, CodeFamily::CSharp | CodeFamily::Python)
                .then(|| path.strip_prefix(PATH_ALTERNATIVES_SEPARATOR))
                .flatten();
            if let Some(marked) = marked {
                return marked
                    .split(PATH_ALTERNATIVES_SEPARATOR)
                    .find_map(
                        |alternative| match alternative.strip_prefix(PATH_CHAIN_MARK) {
                            Some(chain) => self.in_chain(family, chain, fits),
                            None => self.at(alternative, fits),
                        },
                    )
                    .map(|found| (found, Resolution::Exact));
            }
            if let Some(found) = self.at(path, fits) {
                return Some((found, Resolution::Exact));
            }
            // a module may hand on what another one defines, except in C#, where a path is final
            let reexport = family != CodeFamily::CSharp
                && path
                    .rsplit_once("::")
                    .is_some_and(|(module, _)| self.modules.contains(&(family, module)));
            if !reexport {
                return None;
            }
        } else if kind == EdgeKind::Calls {
            return None;
        }
        let named = self.by_name.get(name)?;
        let mut fitting = named.iter().filter(|symbol| fits(symbol));
        let first = fitting.next()?;
        if fitting.next().is_none() {
            return Some((first.id, Resolution::ByName));
        }
        // an import names the thing a file brings in, not the file it lives in
        if kind == EdgeKind::Imports {
            let mut items = named
                .iter()
                .filter(|symbol| fits(symbol) && symbol.kind != SymbolKind::Module);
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
        assert_eq!(
            resolver.resolve(
                RUST,
                EdgeKind::Calls,
                "describe",
                Some("app::memory::Entry::describe")
            ),
            Some((SymbolId::new(10), Resolution::Exact))
        );
    }

    #[test]
    fn a_name_matches_only_when_it_is_unique_among_fitting_symbols() {
        let symbols = symbols();
        let resolver = Resolver::new(&symbols);
        assert_eq!(
            resolver.resolve(RUST, EdgeKind::Calls, "list", Some("app::memory::gone")),
            None,
            "two functions of the name"
        );
        assert_eq!(
            resolver.resolve(RUST, EdgeKind::Calls, "missing", Some("app::missing")),
            None
        );
        assert_eq!(
            resolver.resolve(RUST, EdgeKind::UsesType, "Entry", None),
            Some((SymbolId::new(2), Resolution::ByName))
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
    }

    #[test]
    fn a_call_with_no_path_is_never_matched_and_a_method_never_by_its_bare_name() {
        let symbols = symbols();
        let resolver = Resolver::new(&symbols);
        for name in ["unique", "Entry", "describe", "list"] {
            assert_eq!(resolver.resolve(RUST, EdgeKind::Calls, name, None), None);
        }
        // a method behind the path of a re-export is not found by its name either
        assert_eq!(
            resolver.resolve(
                RUST,
                EdgeKind::Calls,
                "describe",
                Some("app::memory::other")
            ),
            None
        );
        assert_eq!(
            resolver.resolve(RUST, EdgeKind::Calls, "Entry", Some("app::memory::Entry")),
            Some((SymbolId::new(2), Resolution::Exact))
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
                kind: EdgeKind::UsesType,
                language: RUST,
                target_name: "Entry".to_owned(),
                target_path: None,
            },
            EdgeToResolve {
                id: EdgeId::new(11),
                kind: EdgeKind::UsesType,
                language: RUST,
                target_name: "nothing".to_owned(),
                target_path: None,
            },
        ];
        let targets = resolver.resolve_all(&edges);
        assert_eq!(targets[0].edge, EdgeId::new(10));
        assert_eq!(
            targets[0].target,
            Some((SymbolId::new(2), Resolution::ByName))
        );
        assert_eq!(targets[1].target, None);
    }

    #[test]
    fn csharp_and_python_match_within_their_own_family_only() {
        let symbols = vec![
            in_language(40, SymbolKind::Class, "Acme::Failure", CodeLanguage::CSharp),
            in_language(
                41,
                SymbolKind::Class,
                "acme.failure::Failure",
                CodeLanguage::Python,
            ),
            symbol(42, SymbolKind::Struct, "app::Failure"),
        ];
        let resolver = Resolver::new(&symbols);
        let find = |language| resolver.resolve(language, EdgeKind::Extends, "Failure", None);
        let by_name = |id| Some((SymbolId::new(id), Resolution::ByName));
        assert_eq!(find(CodeLanguage::CSharp), by_name(40));
        assert_eq!(find(CodeLanguage::Python), by_name(41));
        assert_eq!(find(RUST), by_name(42));
        assert_eq!(find(CodeLanguage::Tsx), None);
    }

    #[test]
    fn alternative_paths_are_tried_in_order_and_never_fall_back_to_a_name() {
        let csharp = CodeLanguage::CSharp;
        let symbols = vec![
            in_language(50, SymbolKind::Namespace, "Acme.Billing", csharp),
            in_language(51, SymbolKind::Class, "Acme.Core::Base", csharp),
            in_language(52, SymbolKind::Class, "Acme.Domain::Task", csharp),
            in_language(53, SymbolKind::Class, "Acme::Base", csharp),
        ];
        let resolver = Resolver::new(&symbols);
        let find = |path: &str| resolver.resolve(csharp, EdgeKind::Extends, "Base", Some(path));
        let exact = |id| Some((SymbolId::new(id), Resolution::Exact));
        assert_eq!(
            find("|Acme.Billing::Base|Acme::Base|Acme.Core::Base"),
            exact(53)
        );
        assert_eq!(
            find("|Acme.Billing::Base|Acme.Core::Base|Acme::Base"),
            exact(51)
        );
        assert_eq!(find("Acme.Billing::Base"), None, "a path in C# is final");
        let task = |path: &str| resolver.resolve(csharp, EdgeKind::UsesType, "Task", Some(path));
        assert_eq!(
            task("|Acme.Billing::Task|Acme::Task"),
            None,
            "a class of the name in another namespace is not one of the alternatives"
        );
        assert_eq!(task("|Acme.Domain::Task|Acme::Task"), exact(52));
    }

    #[test]
    fn a_chain_is_split_into_a_module_and_members_the_longest_module_first() {
        let python = CodeLanguage::Python;
        let symbols = vec![
            in_language(80, SymbolKind::Module, "acme", python),
            in_language(81, SymbolKind::Class, "acme::a::b::C", python),
            in_language(82, SymbolKind::Module, "acme.a", python),
            in_language(83, SymbolKind::Class, "acme.a::b::C", python),
            in_language(84, SymbolKind::Module, "acme.a.b", python),
            in_language(85, SymbolKind::Class, "acme.a.b::C", python),
            in_language(86, SymbolKind::Module, "other", python),
            in_language(87, SymbolKind::Class, "other::x::y::C", python),
        ];
        let find = |symbols: &[SymbolRef], path: &str| {
            Resolver::new(symbols).resolve(python, EdgeKind::Calls, "C", Some(path))
        };
        let exact = |id| Some((SymbolId::new(id), Resolution::Exact));
        assert_eq!(find(&symbols, "|~acme::a::b::C"), exact(85));
        assert_eq!(find(&symbols[..4], "|~acme::a::b::C"), exact(83));
        assert_eq!(find(&symbols[..2], "|~acme::a::b::C"), exact(81));
        assert_eq!(find(&symbols[..1], "|~acme::a::b::C"), None);
        assert_eq!(
            find(&symbols, "|~other::x::y::C"),
            exact(87),
            "no module in between leaves the members of the first"
        );
        assert_eq!(
            find(&symbols, "|acme::nothing::C|~acme::a::b::C"),
            exact(85),
            "a chain is one alternative among others"
        );
        assert_eq!(find(&symbols, "|~acme::C"), None);
        assert_eq!(find(&symbols, "|~acme"), None);
    }

    #[test]
    fn a_chain_beyond_the_limit_matches_nothing() {
        let python = CodeLanguage::Python;
        let symbols = vec![
            in_language(90, SymbolKind::Module, "acme", python),
            in_language(91, SymbolKind::Class, "acme::C", python),
        ];
        let resolver = Resolver::new(&symbols);
        let chain = |links: usize| format!("|~acme{}::C", "::l".repeat(links));
        let find = |path: &str| resolver.resolve(python, EdgeKind::Calls, "C", Some(path));
        assert_eq!(find(&chain(PATH_CHAIN_LINKS_MAX)), None);
        assert_eq!(find(&chain(PATH_CHAIN_LINKS_MAX + 1)), None);
        let deep = vec![
            in_language(92, SymbolKind::Module, "acme", python),
            in_language(
                93,
                SymbolKind::Class,
                &format!("acme{}::C", "::l".repeat(PATH_CHAIN_LINKS_MAX)),
                python,
            ),
            in_language(
                94,
                SymbolKind::Class,
                &format!("acme{}::C", "::l".repeat(PATH_CHAIN_LINKS_MAX + 1)),
                python,
            ),
        ];
        let resolver = Resolver::new(&deep);
        let find = |path: &str| resolver.resolve(python, EdgeKind::Calls, "C", Some(path));
        assert_eq!(
            find(&chain(PATH_CHAIN_LINKS_MAX)),
            Some((SymbolId::new(93), Resolution::Exact))
        );
        assert_eq!(find(&chain(PATH_CHAIN_LINKS_MAX + 1)), None);
    }

    #[test]
    fn a_module_hands_on_names_only_within_the_family_of_its_language() {
        let python = CodeLanguage::Python;
        let symbols = vec![
            symbol(60, SymbolKind::Module, "app::notes"),
            in_language(61, SymbolKind::Class, "web/entry::Entry", CodeLanguage::Tsx),
            in_language(62, SymbolKind::Class, "app.models::Entry", python),
        ];
        let resolver = Resolver::new(&symbols);
        // `app::notes` is a module of Rust, so it does not open a Python path
        assert_eq!(
            resolver.resolve(
                python,
                EdgeKind::UsesType,
                "Entry",
                Some("app::notes::Entry")
            ),
            None
        );
        assert_eq!(
            resolver.resolve(RUST, EdgeKind::UsesType, "Entry", Some("app::notes::Entry")),
            None,
            "nothing of Rust is called Entry"
        );
    }

    #[test]
    fn a_pipe_in_the_name_of_a_file_is_no_list_of_alternatives() {
        let symbols = vec![
            in_language(70, SymbolKind::Class, "web/a|b::Thing", CodeLanguage::Tsx),
            in_language(71, SymbolKind::Class, "a|b::Thing", CodeLanguage::Rust),
            in_language(
                72,
                SymbolKind::Class,
                "tools.a|b::Thing",
                CodeLanguage::Python,
            ),
        ];
        let resolver = Resolver::new(&symbols);
        let exact = |id| Some((SymbolId::new(id), Resolution::Exact));
        let find = |language, path: &str| {
            resolver.resolve(language, EdgeKind::UsesType, "Thing", Some(path))
        };
        assert_eq!(find(CodeLanguage::Tsx, "web/a|b::Thing"), exact(70));
        assert_eq!(find(RUST, "a|b::Thing"), exact(71));
        assert_eq!(find(CodeLanguage::Python, "tools.a|b::Thing"), exact(72));
        // a leading mark says several, and only C# and Python write it
        assert_eq!(find(CodeLanguage::Tsx, "|web/a|b::Thing"), None);
    }
}
