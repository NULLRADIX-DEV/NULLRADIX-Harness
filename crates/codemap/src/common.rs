//! What the language extractors share: the collected symbols and references, and tree walking.

use std::collections::HashSet;
use std::time::Instant;

use nullradix_domain::{
    DOC_LINE_MAX, EDGES_PER_FILE_MAX, EdgeKind, PATH_ALTERNATIVES_SEPARATOR, PATH_CHAIN_LINKS_MAX,
    PATH_CHAIN_MARK, ParsedEdge, ParsedFile, ParsedSymbol, QUALIFIED_NAME_MAX, SIGNATURE_MAX,
    SYMBOL_NAME_MAX, SYMBOLS_PER_FILE_MAX, SymbolKind, clamp_chars, symbol_body_hash,
};
use tree_sitter::Node;

/// Bytes of a header looked at when a signature is cut out of the source.
const HEADER_SCAN: usize = 2000;
/// Most bytes of source hashed for the definitions of one file; nested ones count again.
const HASH_BUDGET: usize = 64 * 1024 * 1024;
/// Bytes a file may always hash, however short it is.
const HASH_FLOOR: usize = 4 * 1024 * 1024;
/// Times its own size a file may hash, so deep nesting stays linear past the floor.
const HASH_SCALE: usize = 16;
/// Bytes at each end of a definition hashed, with its length, once the budget is spent.
const HASH_ENDS: usize = 256;

/// The bytes one file may hash in full: 16 times its size, at least 4 MiB, at most 64 MiB.
fn hash_budget(source: usize) -> usize {
    source
        .saturating_mul(HASH_SCALE)
        .clamp(HASH_FLOOR, HASH_BUDGET)
}

type EdgeKey = (usize, EdgeKind, String, Option<String>);

/// What a definition is made of before it is added.
pub(crate) struct NewSymbol<'a, 't> {
    pub kind: SymbolKind,
    pub name: &'a str,
    pub qualified: String,
    pub parent: Option<usize>,
    pub node: Node<'t>,
    /// Where the signature ends, usually where the body starts.
    pub header_end: Option<usize>,
    pub doc: String,
}

/// The hash of a definition's source; one past the budget is hashed by its ends and length.
fn hash_span(span: &[u8], hashed: &mut usize, budget: usize) -> String {
    if hashed.saturating_add(span.len()) <= budget {
        *hashed += span.len();
        return symbol_body_hash(span);
    }
    let ends = span.len().min(HASH_ENDS);
    let mut cut = span[..ends].to_vec();
    cut.extend_from_slice(&u64::try_from(span.len()).unwrap_or(u64::MAX).to_be_bytes());
    cut.extend_from_slice(&span[span.len() - ends..]);
    symbol_body_hash(&cut)
}

/// Collects the symbols and references of one file within the limits of a file.
pub(crate) struct Sink<'s> {
    source: &'s str,
    symbols: Vec<ParsedSymbol>,
    edges: Vec<ParsedEdge>,
    seen: HashSet<EdgeKey>,
    truncated: bool,
    /// Bytes of source hashed so far.
    hashed: usize,
    /// Bytes this file may hash in full.
    budget: usize,
}

impl<'s> Sink<'s> {
    pub(crate) fn new(source: &'s str) -> Self {
        Self {
            source,
            symbols: Vec::new(),
            edges: Vec::new(),
            seen: HashSet::new(),
            truncated: false,
            hashed: 0,
            budget: hash_budget(source.len()),
        }
    }

    pub(crate) fn text(&self, node: Node<'_>) -> &'s str {
        self.source.get(node.byte_range()).unwrap_or("")
    }

    pub(crate) fn qualified(&self, symbol: usize) -> &str {
        self.symbols
            .get(symbol)
            .map_or("", |symbol| symbol.qualified_name.as_str())
    }

    /// The symbol, or none when the file holds as many as it may.
    pub(crate) fn add_symbol(&mut self, new: NewSymbol<'_, '_>) -> Option<usize> {
        if self.symbols.len() >= SYMBOLS_PER_FILE_MAX {
            self.truncated = true;
            return None;
        }
        let NewSymbol {
            kind,
            name,
            qualified,
            parent,
            node,
            header_end,
            doc,
        } = new;
        let start = node.start_byte();
        let end = header_end.unwrap_or_else(|| node.end_byte()).max(start);
        let signature = self.header(start, end);
        let span = self
            .source
            .as_bytes()
            .get(node.byte_range())
            .unwrap_or_default();
        let body_hash = hash_span(span, &mut self.hashed, self.budget);
        let start_line = line_of(node.start_position().row);
        let end_line = line_of(node.end_position().row).max(start_line);
        self.symbols.push(ParsedSymbol {
            kind,
            name: clamp_chars(name, SYMBOL_NAME_MAX),
            qualified_name: clamp_chars(&qualified, QUALIFIED_NAME_MAX),
            parent,
            start_line,
            end_line,
            signature,
            doc: clamp_chars(doc.trim(), DOC_LINE_MAX),
            body_hash,
        });
        Some(self.symbols.len() - 1)
    }

    /// The source from `start` to `end` on one line, cut to the longest signature.
    fn header(&self, start: usize, end: usize) -> String {
        let end = end
            .min(start.saturating_add(HEADER_SCAN))
            .min(self.source.len());
        let end = self.source.floor_char_boundary(end);
        let text = self.source.get(start..end).unwrap_or("");
        let mut line = String::new();
        for word in text.split_whitespace() {
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
            if line.chars().count() > SIGNATURE_MAX {
                break;
            }
        }
        clamp_chars(line.trim_end_matches(['{', ' ', '=']), SIGNATURE_MAX)
    }

    /// A reference; the same reference of the same symbol is kept once, at its first line.
    pub(crate) fn add_edge(
        &mut self,
        from: usize,
        kind: EdgeKind,
        name: &str,
        path: Option<String>,
        line: u32,
    ) {
        if name.is_empty() {
            return;
        }
        let name = clamp_chars(name, SYMBOL_NAME_MAX);
        let path = path.map(|path| clamp_chars(&path, QUALIFIED_NAME_MAX));
        if self.edges.len() >= EDGES_PER_FILE_MAX {
            self.truncated = true;
            return;
        }
        if self.seen.insert((from, kind, name.clone(), path.clone())) {
            self.edges.push(ParsedEdge {
                from,
                kind,
                target_name: name,
                target_path: path,
                line,
            });
        }
    }

    /// A reference to what an import names: the item of `module`, or the module itself.
    pub(crate) fn add_import(&mut self, from: usize, target: &ImportTarget<'_>, line: u32) {
        let (name, path) = target.stored();
        self.add_edge(from, EdgeKind::Imports, &name, path, line);
    }

    pub(crate) fn finish(self) -> ParsedFile {
        ParsedFile {
            symbols: self.symbols,
            edges: self.edges,
            truncated: self.truncated,
        }
    }
}

/// What an import brings in, and whether it lives in the repository.
pub(crate) struct ImportTarget<'a> {
    pub module: &'a str,
    /// A name inside the module; none when the import names the module itself.
    pub item: Option<&'a str>,
    pub local: bool,
    /// What ends the last segment of a module name.
    pub separators: &'a [char],
}

impl ImportTarget<'_> {
    /// The name and path of the reference: a path alone when it leaves the repository.
    pub(crate) fn stored(&self) -> (String, Option<String>) {
        let Self {
            module,
            item,
            local,
            separators,
        } = *self;
        match (item, local) {
            (Some(item), true) => (item.to_owned(), Some(format!("{module}::{item}"))),
            (Some(item), false) => (format!("{module}::{item}"), None),
            (None, true) => (
                module
                    .rsplit(separators)
                    .next()
                    .unwrap_or(module)
                    .to_owned(),
                Some(module.to_owned()),
            ),
            (None, false) => (module.to_owned(), None),
        }
    }
}

/// Alternatives one reference may stand for.
pub(crate) const ALTERNATIVES_MAX: usize = 12;

/// A chain of `links` below `module` ending in `name`, or none if it is too long for a path.
pub(crate) fn chain_path(module: &str, links: &[&str], name: &str) -> Option<String> {
    if links.len() > PATH_CHAIN_LINKS_MAX {
        return None;
    }
    let mut path = String::new();
    if !links.is_empty() {
        path.push(PATH_CHAIN_MARK);
    }
    path.push_str(module);
    for link in links {
        path.push_str("::");
        path.push_str(link);
    }
    path.push_str("::");
    path.push_str(name);
    (path.chars().count() < QUALIFIED_NAME_MAX).then_some(path)
}

/// The first of `paths` that fit a path of an edge next to `reserved` characters of another.
fn fitting(paths: impl IntoIterator<Item = String>, reserved: usize, slots: usize) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    // the mark in front of several paths
    let mut length = 1 + reserved;
    for (index, path) in paths.into_iter().enumerate() {
        // only the first ones are looked at, so a long chain costs no more than a short one
        if index >= slots {
            break;
        }
        if kept.contains(&path) {
            continue;
        }
        let added = path.chars().count() + 1;
        // a path too long for an edge is none of the alternatives
        if added > QUALIFIED_NAME_MAX {
            continue;
        }
        if (reserved > 0 || !kept.is_empty()) && length + added > QUALIFIED_NAME_MAX {
            break;
        }
        length += added;
        kept.push(path);
    }
    kept
}

/// Paths as the one path of an edge: alone, or behind the mark of several.
fn joined(mut kept: Vec<String>) -> Option<String> {
    match kept.len() {
        0 => None,
        1 if !kept[0].starts_with(PATH_CHAIN_MARK) => kept.pop(),
        _ => {
            let mut joined = String::from(PATH_ALTERNATIVES_SEPARATOR);
            joined.push_str(&kept.join(&PATH_ALTERNATIVES_SEPARATOR.to_string()));
            Some(joined)
        }
    }
}

/// The paths as one, most likely first; as many as fit a path of an edge, each once.
pub(crate) fn alternatives(paths: impl IntoIterator<Item = String>) -> Option<String> {
    joined(fitting(paths, 0, ALTERNATIVES_MAX))
}

/// The distinct paths that fit, cut from the end, and whether none was left out.
fn leading(paths: Vec<String>) -> (Vec<String>, bool) {
    let mut distinct: Vec<String> = Vec::new();
    for path in paths {
        if !distinct.contains(&path) {
            distinct.push(path);
        }
    }
    let mut kept = fitting(distinct.clone(), 0, ALTERNATIVES_MAX);
    // a path left out in the middle ends the list there
    let length = kept
        .iter()
        .zip(&distinct)
        .take_while(|(kept, path)| kept == path)
        .count();
    kept.truncate(length);
    (kept, length == distinct.len())
}

/// The paths as one, in their order, cut from the end where a path of an edge is full.
pub(crate) fn alternatives_in_order(paths: Vec<String>) -> Option<String> {
    joined(leading(paths).0)
}

/// The paths as one, or none at all when one of them would be left out.
pub(crate) fn alternatives_all(paths: Vec<String>) -> Option<String> {
    let (kept, complete) = leading(paths);
    if complete { joined(kept) } else { None }
}

/// Places of other files that may shadow, then guesses: guesses only where all doubts stay.
pub(crate) fn alternatives_after(doubts: Vec<String>, places: Vec<String>) -> Option<String> {
    let (kept, complete) = leading(doubts.clone());
    if !complete || places.is_empty() {
        return joined(kept);
    }
    alternatives_in_order(doubts.into_iter().chain(places).collect())
}

/// Every child of a node.
pub(crate) fn children(node: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = node.walk();
    node.children(&mut cursor).collect()
}

/// The children of a node that are more than punctuation and keywords.
pub(crate) fn named_children(node: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).collect()
}

pub(crate) fn line_of(row: usize) -> u32 {
    u32::try_from(row + 1).unwrap_or(u32::MAX)
}

pub(crate) fn line_at(node: Node<'_>) -> u32 {
    line_of(node.start_position().row)
}

/// What a visit decides for the nodes below it.
pub(crate) enum Next<'t, C> {
    Skip,
    /// Every child, with this context.
    Children(C),
    /// These nodes only.
    Nodes(Vec<(Node<'t>, C)>),
    /// Nodes from further down, each with the node it stands below.
    Within(Vec<(Node<'t>, C, Node<'t>)>),
}

pub(crate) trait Visit<'t> {
    type Ctx: Copy;

    /// `parent` is the node `node` was reached from, so no visit climbs the tree itself.
    fn visit(
        &mut self,
        node: Node<'t>,
        ctx: Self::Ctx,
        parent: Option<Node<'t>>,
    ) -> Next<'t, Self::Ctx>;
}

/// Nodes handled between two looks at the clock.
pub(crate) const CLOCK_EVERY: usize = 256;

/// Visits a tree in source order without recursion; false when the deadline passed first.
pub(crate) fn walk<'t, V: Visit<'t>>(
    visitor: &mut V,
    root: Node<'t>,
    ctx: V::Ctx,
    deadline: Instant,
) -> bool {
    let mut stack = vec![(root, ctx, None)];
    let mut handled = 0_usize;
    while let Some((node, ctx, parent)) = stack.pop() {
        handled += 1;
        if handled.is_multiple_of(CLOCK_EVERY) && Instant::now() >= deadline {
            return false;
        }
        match visitor.visit(node, ctx, parent) {
            Next::Skip => {}
            Next::Children(child_ctx) => {
                let mut cursor = node.walk();
                let children: Vec<Node<'t>> = node.children(&mut cursor).collect();
                stack.extend(
                    children
                        .into_iter()
                        .rev()
                        .map(|child| (child, child_ctx, Some(node))),
                );
            }
            Next::Within(nodes) => {
                stack.extend(
                    nodes
                        .into_iter()
                        .rev()
                        .map(|(child, ctx, parent)| (child, ctx, Some(parent))),
                );
            }
            Next::Nodes(nodes) => {
                stack.extend(
                    nodes
                        .into_iter()
                        .rev()
                        .map(|(child, ctx)| (child, ctx, Some(node))),
                );
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use nullradix_domain::is_hex_hash;
    use tree_sitter::Parser;

    use super::*;

    fn parsed(code: &str) -> tree_sitter::Tree {
        let mut parser = Parser::new();
        parser
            .set_language(&tree_sitter_rust::LANGUAGE.into())
            .unwrap();
        parser.parse(code, None).unwrap()
    }

    #[test]
    fn symbols_stop_at_the_limit_of_a_file_and_say_so() {
        let code = "fn a() {}";
        let tree = parsed(code);
        let node = tree.root_node().child(0).unwrap();
        let mut sink = Sink::new(code);
        for _ in 0..SYMBOLS_PER_FILE_MAX {
            let added = sink.add_symbol(NewSymbol {
                kind: SymbolKind::Function,
                name: "a",
                qualified: "a".to_owned(),
                parent: None,
                node,
                header_end: None,
                doc: String::new(),
            });
            assert!(added.is_some());
        }
        let refused = sink.add_symbol(NewSymbol {
            kind: SymbolKind::Function,
            name: "a",
            qualified: "a".to_owned(),
            parent: None,
            node,
            header_end: None,
            doc: String::new(),
        });
        assert!(refused.is_none());
        let file = sink.finish();
        assert!(file.truncated);
        assert_eq!(file.symbols.len(), SYMBOLS_PER_FILE_MAX);
        assert_eq!(file.validate(), Ok(()));
    }

    #[test]
    fn references_stop_at_the_limit_and_repeats_count_once() {
        let mut sink = Sink::new("");
        sink.add_edge(0, EdgeKind::Calls, "a", None, 1);
        sink.add_edge(0, EdgeKind::Calls, "a", None, 9);
        sink.add_edge(0, EdgeKind::Calls, "", None, 9);
        sink.add_edge(0, EdgeKind::Calls, "a", Some("m::a".to_owned()), 2);
        for number in 0..EDGES_PER_FILE_MAX {
            sink.add_edge(0, EdgeKind::UsesType, &format!("t{number}"), None, 1);
        }
        let file = sink.finish();
        assert!(file.truncated);
        assert_eq!(file.edges.len(), EDGES_PER_FILE_MAX);
        assert_eq!(file.edges[0].line, 1);
        assert_eq!(file.edges[1].target_path.as_deref(), Some("m::a"));
    }

    #[test]
    fn a_definition_is_hashed_by_its_bytes_until_the_budget_is_spent() {
        let mut hashed = 0;
        let first = hash_span(b"fn a() {}", &mut hashed, 20);
        assert_eq!(first, symbol_body_hash(b"fn a() {}"));
        assert_eq!(hashed, 9);
        // one more of that size passes the budget, so it is hashed by its ends and length
        let long = format!("{}x{}", "a".repeat(HASH_ENDS), "b".repeat(HASH_ENDS));
        let cut = hash_span(long.as_bytes(), &mut hashed, 20);
        assert_eq!(hashed, 9, "a cut hash spends nothing");
        assert_ne!(cut, symbol_body_hash(long.as_bytes()));
        assert!(is_hex_hash(&cut));
        // the same bytes give the same hash, and a change at an end or in the length shows
        let again = hash_span(long.as_bytes(), &mut hashed, 20);
        assert_eq!(cut, again);
        let ended = format!("{}x{}", "a".repeat(HASH_ENDS), "c".repeat(HASH_ENDS));
        assert_ne!(cut, hash_span(ended.as_bytes(), &mut hashed, 20));
        let longer = format!("{}xx{}", "a".repeat(HASH_ENDS), "b".repeat(HASH_ENDS));
        assert_ne!(cut, hash_span(longer.as_bytes(), &mut hashed, 20));
        // short text past the budget is still hashed whole through its ends
        assert!(is_hex_hash(&hash_span(b"ab", &mut hashed, 1)));
    }

    #[test]
    fn a_file_may_hash_a_multiple_of_its_size_within_floor_and_ceiling() {
        assert_eq!(hash_budget(0), HASH_FLOOR);
        assert_eq!(hash_budget(1024 * 1024), 16 * 1024 * 1024);
        assert_eq!(hash_budget(usize::MAX), HASH_BUDGET);
    }

    #[test]
    fn signatures_are_one_line_and_cut_to_their_bound() {
        let long = format!("fn a({}) {{}}", "x: u8, ".repeat(100));
        let tree = parsed(&long);
        let node = tree.root_node().child(0).unwrap();
        let body = node.child_by_field_name("body").unwrap().start_byte();
        let mut sink = Sink::new(&long);
        sink.add_symbol(NewSymbol {
            kind: SymbolKind::Function,
            name: "a",
            qualified: "a".to_owned(),
            parent: None,
            node,
            header_end: Some(body),
            doc: "  Does it.  ".to_owned(),
        });
        let file = sink.finish();
        let symbol = &file.symbols[0];
        assert_eq!(symbol.signature.chars().count(), 300);
        assert!(symbol.signature.starts_with("fn a(x: u8, x: u8"));
        assert_eq!(symbol.doc, "Does it.");
        assert_eq!(file.validate(), Ok(()));
    }

    #[test]
    fn a_deep_tree_is_walked_without_recursion() {
        struct Count(usize);

        impl<'t> Visit<'t> for Count {
            type Ctx = ();

            fn visit(&mut self, _: Node<'t>, (): (), _: Option<Node<'t>>) -> Next<'t, ()> {
                self.0 += 1;
                Next::Children(())
            }
        }

        let code = format!("fn a() {{ {}1{} }}", "(".repeat(2000), ")".repeat(2000));
        let tree = parsed(&code);
        let mut count = Count(0);
        let far = Instant::now() + std::time::Duration::from_secs(600);
        assert!(walk(&mut count, tree.root_node(), (), far));
        assert!(count.0 > 4000);
    }

    #[test]
    fn a_walk_past_its_deadline_stops_and_says_so() {
        struct Count(usize);

        impl<'t> Visit<'t> for Count {
            type Ctx = ();

            fn visit(&mut self, _: Node<'t>, (): (), _: Option<Node<'t>>) -> Next<'t, ()> {
                self.0 += 1;
                Next::Children(())
            }
        }

        let code = format!("fn a() {{ {}1{} }}", "(".repeat(5000), ")".repeat(5000));
        let tree = parsed(&code);
        let mut count = Count(0);
        assert!(!walk(&mut count, tree.root_node(), (), Instant::now()));
        assert!(
            count.0 <= CLOCK_EVERY,
            "stopped at the first look at the clock"
        );
    }

    #[test]
    fn nodes_from_further_down_are_told_the_node_they_stand_below() {
        struct Grandchildren(Vec<Option<String>>);

        impl<'t> Visit<'t> for Grandchildren {
            type Ctx = ();

            fn visit(&mut self, node: Node<'t>, (): (), parent: Option<Node<'t>>) -> Next<'t, ()> {
                if parent.is_none() {
                    let function = node.child(0).unwrap();
                    let name = function.child_by_field_name("name").unwrap();
                    return Next::Within(vec![(name, (), function)]);
                }
                self.0.push(parent.map(|parent| parent.kind().to_owned()));
                Next::Skip
            }
        }

        let tree = parsed("fn a() {}");
        let mut seen = Grandchildren(Vec::new());
        let far = Instant::now() + std::time::Duration::from_secs(600);
        walk(&mut seen, tree.root_node(), (), far);
        assert_eq!(seen.0, vec![Some("function_item".to_owned())]);
    }

    #[test]
    fn a_visit_is_told_the_node_it_came_from() {
        struct Parents(Vec<(String, Option<String>)>);

        impl<'t> Visit<'t> for Parents {
            type Ctx = ();

            fn visit(&mut self, node: Node<'t>, (): (), parent: Option<Node<'t>>) -> Next<'t, ()> {
                self.0.push((
                    node.kind().to_owned(),
                    parent.map(|parent| parent.kind().to_owned()),
                ));
                Next::Children(())
            }
        }

        let tree = parsed("fn a() {}");
        let mut seen = Parents(Vec::new());
        let far = Instant::now() + std::time::Duration::from_secs(600);
        walk(&mut seen, tree.root_node(), (), far);
        assert_eq!(seen.0[0], ("source_file".to_owned(), None));
        assert_eq!(
            seen.0[1],
            ("function_item".to_owned(), Some("source_file".to_owned()))
        );
    }

    #[test]
    fn an_import_is_stored_by_its_item_or_module_and_a_path_only_when_it_is_ours() {
        let stored = |module, item, local, separators: &[char]| {
            ImportTarget {
                module,
                item,
                local,
                separators,
            }
            .stored()
        };
        assert_eq!(
            stored("a/b", Some("x"), true, &['/']),
            ("x".to_owned(), Some("a/b::x".to_owned()))
        );
        assert_eq!(
            stored("a/b", Some("x"), false, &['/']),
            ("a/b::x".to_owned(), None)
        );
        assert_eq!(
            stored("a/b", None, true, &['/']),
            ("b".to_owned(), Some("a/b".to_owned()))
        );
        assert_eq!(
            stored("a.b", None, true, &['.']),
            ("b".to_owned(), Some("a.b".to_owned()))
        );
        assert_eq!(stored("a.b", None, false, &['.']), ("a.b".to_owned(), None));
        assert_eq!(
            stored("services/b/app", None, true, &['.', '/']),
            ("app".to_owned(), Some("services/b/app".to_owned()))
        );
    }
}
