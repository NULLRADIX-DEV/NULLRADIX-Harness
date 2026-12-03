//! Definitions and references of C# files.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use nullradix_domain::{EdgeKind, ParsedFile, SymbolKind, csharp_module};
use tree_sitter::{Node, Tree};

use crate::common::{
    ALTERNATIVES_MAX, ImportTarget, NewSymbol, Next, Sink, Visit, alternatives, children, line_at,
    named_children, walk,
};

/// Parts of a dotted namespace whose outer namespaces are searched for a type.
const NAMESPACE_PARTS_MAX: usize = 64;
/// Namespaces brought in with a `using` that a type not declared in the file is looked for in.
const ALTERNATIVES_FROM_USINGS_MAX: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScopeKind {
    File,
    Namespace,
    Type,
}

/// A file, namespace or type: names are looked up in it, then in the scope around it.
struct Scope {
    qualified: String,
    kind: ScopeKind,
    parent: Option<usize>,
}

/// What a file declares; read before any reference, as a type may be used above its definition.
#[derive(Default)]
struct Declarations {
    scopes: Vec<Scope>,
    /// The scope a namespace or type declaration opens, by the id of its node.
    opened: HashMap<usize, usize>,
    types: HashMap<String, SymbolKind>,
    /// The methods each type scope declares.
    methods: HashMap<usize, HashSet<String>>,
    /// Type scopes that may have more members in another file.
    partial: HashSet<usize>,
    type_parameters: HashSet<String>,
    /// The local functions of each member, by the id of its node.
    local_functions: HashMap<usize, HashSet<String>>,
    aliases: HashMap<String, Vec<String>>,
    /// The namespaces the file brings in with a plain `using`.
    usings: Vec<(usize, String)>,
    /// The first names of the file's namespaces, which those of the solution start with.
    roots: HashSet<String>,
}

impl Declarations {
    fn open(&mut self, qualified: String, kind: ScopeKind, parent: Option<usize>) -> usize {
        self.scopes.push(Scope {
            qualified,
            kind,
            parent,
        });
        self.scopes.len() - 1
    }

    fn open_namespace(&mut self, node: Node<'_>, name: &str, parent: usize) -> usize {
        let qualified = match self.scopes[parent].kind {
            ScopeKind::Namespace => format!("{}.{name}", self.scopes[parent].qualified),
            ScopeKind::File | ScopeKind::Type => name.to_owned(),
        };
        if let Some(first) = qualified.split('.').next() {
            self.roots.insert(first.to_owned());
        }
        let scope = self.open(qualified, ScopeKind::Namespace, Some(parent));
        self.opened.insert(node.id(), scope);
        scope
    }

    /// The qualified name of the type `name` stands for when the file declares it.
    fn declared_type(&self, name: &str, scope: usize) -> Option<String> {
        let mut at = Some(scope);
        while let Some(index) = at {
            let current = &self.scopes[index];
            let candidate = format!("{}::{name}", current.qualified);
            if self.types.contains_key(&candidate) {
                return Some(candidate);
            }
            if current.kind == ScopeKind::Namespace {
                // the name of a namespace holds those around it, so nothing above is searched
                let mut outer = current.qualified.as_str();
                for _ in 0..NAMESPACE_PARTS_MAX {
                    let Some((above, _)) = outer.rsplit_once('.') else {
                        break;
                    };
                    let candidate = format!("{above}::{name}");
                    if self.types.contains_key(&candidate) {
                        return Some(candidate);
                    }
                    outer = above;
                }
                let global = format!("{}::{name}", self.scopes[0].qualified);
                return self.types.contains_key(&global).then_some(global);
            }
            at = current.parent;
        }
        None
    }

    /// The innermost scope of `kind` at or around `scope`.
    fn enclosing(&self, scope: usize, kind: ScopeKind) -> Option<usize> {
        let mut at = Some(scope);
        while let Some(index) = at {
            if self.scopes[index].kind == kind {
                return Some(index);
            }
            at = self.scopes[index].parent;
        }
        None
    }

    fn qualified(&self, scope: usize) -> &str {
        &self.scopes[scope].qualified
    }
}

fn text_of<'s>(source: &'s str, node: Node<'_>) -> &'s str {
    source.get(node.byte_range()).unwrap_or("")
}

/// The name of an identifier or of a generic name without its type arguments.
fn simple_name<'s>(source: &'s str, node: Node<'_>) -> Option<&'s str> {
    match node.kind() {
        "identifier" => Some(text_of(source, node)),
        "generic_name" => node.named_child(0).map(|name| text_of(source, name)),
        _ => None,
    }
}

/// The names of a dotted chain such as `A.B.C`, outermost first.
fn chain<'s>(source: &'s str, mut node: Node<'_>) -> Option<Vec<&'s str>> {
    let mut reversed = Vec::new();
    loop {
        match node.kind() {
            "identifier" | "generic_name" => {
                reversed.push(simple_name(source, node)?);
                break;
            }
            "qualified_name" => {
                reversed.push(simple_name(source, node.child_by_field_name("name")?)?);
                node = node.child_by_field_name("qualifier")?;
            }
            "member_access_expression" => {
                reversed.push(simple_name(source, node.child_by_field_name("name")?)?);
                node = node.child_by_field_name("expression")?;
            }
            _ => return None,
        }
    }
    reversed.reverse();
    Some(reversed)
}

fn type_kind(node: Node<'_>) -> Option<SymbolKind> {
    match node.kind() {
        "class_declaration" => Some(SymbolKind::Class),
        "struct_declaration" => Some(SymbolKind::Struct),
        "interface_declaration" => Some(SymbolKind::Interface),
        "enum_declaration" => Some(SymbolKind::Enum),
        "record_declaration" => {
            let mut cursor = node.walk();
            let is_struct = node
                .children(&mut cursor)
                .any(|child| child.kind() == "struct");
            Some(if is_struct {
                SymbolKind::Struct
            } else {
                SymbolKind::Class
            })
        }
        "delegate_declaration" => Some(SymbolKind::Type),
        _ => None,
    }
}

fn has_modifier(source: &str, node: Node<'_>, modifier: &str) -> bool {
    let mut cursor = node.walk();
    node.children(&mut cursor)
        .any(|child| child.kind() == "modifier" && text_of(source, child) == modifier)
}

struct Collector<'s> {
    source: &'s str,
    found: Declarations,
}

#[derive(Clone, Copy)]
struct Place {
    scope: usize,
    /// The node of the member the code is in.
    member: usize,
}

impl Collector<'_> {
    fn namespace(&mut self, node: Node<'_>, scope: usize) -> Option<usize> {
        let name = text_of(self.source, node.child_by_field_name("name")?);
        Some(self.found.open_namespace(node, name, scope))
    }

    /// A plain `using` of a namespace, or an alias.
    fn using(&mut self, node: Node<'_>, scope: usize) {
        let alias = node.child_by_field_name("name");
        let Some(target) = named_children(node)
            .into_iter()
            .find(|child| Some(child.id()) != alias.map(|alias| alias.id()))
        else {
            return;
        };
        let Some(segments) = chain(self.source, target) else {
            return;
        };
        if let Some(alias) = alias {
            self.found.aliases.insert(
                text_of(self.source, alias).to_owned(),
                segments.into_iter().map(str::to_owned).collect(),
            );
        } else if !children(node).iter().any(|child| child.kind() == "static") {
            self.found.usings.push((scope, segments.join(".")));
        }
    }
}

/// Whether a node holds code of its own, where local functions may be declared.
fn is_member(node: Node<'_>) -> bool {
    matches!(
        node.kind(),
        "method_declaration"
            | "constructor_declaration"
            | "destructor_declaration"
            | "operator_declaration"
            | "conversion_operator_declaration"
            | "accessor_declaration"
    )
}

impl<'t> Visit<'t> for Collector<'_> {
    type Ctx = Place;

    fn visit(&mut self, node: Node<'t>, place: Place, _: Option<Node<'t>>) -> Next<'t, Place> {
        let Place { scope, member } = place;
        match node.kind() {
            "compilation_unit" => {
                let mut current = scope;
                let mut nodes = Vec::new();
                for child in children(node) {
                    if child.kind() == "file_scoped_namespace_declaration" {
                        current = self.namespace(child, current).unwrap_or(current);
                    } else {
                        nodes.push((
                            child,
                            Place {
                                scope: current,
                                member,
                            },
                        ));
                    }
                }
                Next::Nodes(nodes)
            }
            "namespace_declaration" => Next::Children(Place {
                scope: self.namespace(node, scope).unwrap_or(scope),
                member,
            }),
            "class_declaration"
            | "struct_declaration"
            | "interface_declaration"
            | "enum_declaration"
            | "record_declaration"
            | "delegate_declaration" => {
                let (Some(name), Some(kind)) = (node.child_by_field_name("name"), type_kind(node))
                else {
                    return Next::Children(place);
                };
                let qualified = format!(
                    "{}::{}",
                    self.found.qualified(scope),
                    text_of(self.source, name)
                );
                self.found.types.insert(qualified.clone(), kind);
                if kind == SymbolKind::Type {
                    return Next::Children(place);
                }
                let opened = self.found.open(qualified, ScopeKind::Type, Some(scope));
                self.found.opened.insert(node.id(), opened);
                if has_modifier(self.source, node, "partial") {
                    self.found.partial.insert(opened);
                }
                Next::Children(Place {
                    scope: opened,
                    member,
                })
            }
            "local_function_statement" => {
                if let Some(name) = node.child_by_field_name("name") {
                    self.found
                        .local_functions
                        .entry(member)
                        .or_default()
                        .insert(text_of(self.source, name).to_owned());
                }
                Next::Children(place)
            }
            "type_parameter" => {
                if let Some(name) = node.child_by_field_name("name") {
                    self.found
                        .type_parameters
                        .insert(text_of(self.source, name).to_owned());
                }
                Next::Skip
            }
            "using_directive" => {
                self.using(node, scope);
                Next::Skip
            }
            "comment" => Next::Skip,
            _ if is_member(node) => {
                if node.kind() == "method_declaration"
                    && let Some(name) = node.child_by_field_name("name")
                {
                    self.found
                        .methods
                        .entry(scope)
                        .or_default()
                        .insert(text_of(self.source, name).to_owned());
                }
                Next::Children(Place {
                    scope,
                    member: node.id(),
                })
            }
            _ => Next::Children(place),
        }
    }
}

#[derive(Clone, Copy)]
struct Ctx {
    /// The symbol references are attributed to.
    owner: usize,
    /// The namespace or type new definitions hang below.
    parent: usize,
    /// Where names are looked up from.
    scope: usize,
    /// The node of the member the code is in.
    member: usize,
}

/// A type as a reference names it.
struct Typed {
    name: String,
    /// Where the type lives: certain for what the file declares, a guess for the rest.
    path: Option<String>,
}

struct Extractor<'s> {
    sink: Sink<'s>,
    source: &'s str,
    file_module: usize,
    declared: Declarations,
    /// The namespaces of the solution that the file brings in with a `using`.
    locals: Vec<(usize, String)>,
}

pub(crate) fn extract(
    source: &str,
    tree: &Tree,
    path: &str,
    deadline: Instant,
) -> Option<ParsedFile> {
    let module = csharp_module(path);
    let name = module.rsplit('/').next().unwrap_or(&module).to_owned();
    let mut declared = Declarations::default();
    let file_scope = declared.open(module.clone(), ScopeKind::File, None);
    let mut collector = Collector {
        source,
        found: declared,
    };
    let root = tree.root_node();
    let start = Place {
        scope: file_scope,
        member: root.id(),
    };
    if !walk(&mut collector, root, start, deadline) {
        return None;
    }
    let mut sink = Sink::new(source);
    let Some(file_module) = sink.add_symbol(NewSymbol {
        kind: SymbolKind::Module,
        name: &name,
        qualified: module,
        parent: None,
        node: root,
        header_end: Some(root.start_byte()),
        doc: String::new(),
    }) else {
        return Some(sink.finish());
    };
    let declared = collector.found;
    let locals = declared
        .usings
        .iter()
        .filter(|(_, namespace)| {
            namespace
                .split('.')
                .next()
                .is_some_and(|first| declared.roots.contains(first))
        })
        .take(ALTERNATIVES_FROM_USINGS_MAX)
        .cloned()
        .collect();
    let mut extractor = Extractor {
        sink,
        source,
        file_module,
        declared,
        locals,
    };
    let ctx = Ctx {
        owner: file_module,
        parent: file_module,
        scope: file_scope,
        member: root.id(),
    };
    if !walk(&mut extractor, root, ctx, deadline) {
        return None;
    }
    Some(extractor.sink.finish())
}

/// Where a signature ends: at the body, or at the semicolon of a declaration without one.
fn header_end(node: Node<'_>) -> Option<usize> {
    if let Some(body) = node.child_by_field_name("body") {
        return Some(body.start_byte());
    }
    let last = node.child(node.child_count().checked_sub(1)?)?;
    (last.kind() == ";").then(|| last.start_byte())
}

/// A doc comment line without the tags of its XML.
fn plain(line: &str) -> String {
    let mut text = String::new();
    let mut in_tag = false;
    for character in line.chars() {
        match character {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => text.push(character),
            _ => {}
        }
    }
    text.trim().to_owned()
}

/// The nodes of a type that name types, the outermost first.
fn type_nodes(node: Node<'_>) -> Vec<Node<'_>> {
    let mut found = Vec::new();
    let mut stack = vec![node];
    while let Some(current) = stack.pop() {
        match current.kind() {
            "identifier" | "qualified_name" => found.push(current),
            "generic_name" => {
                found.push(current);
                // the name is the head just pushed; only the type arguments hold more types
                stack.extend(
                    named_children(current)
                        .into_iter()
                        .filter(|part| part.kind() == "type_argument_list")
                        .rev(),
                );
            }
            "type_argument_list" | "nullable_type" | "array_type" | "pointer_type" | "ref_type"
            | "scoped_type" | "tuple_type" | "tuple_element" => {
                stack.extend(named_children(current).into_iter().rev());
            }
            _ => {}
        }
    }
    found
}

/// Whether a name follows the convention of interfaces: `IFoo`.
fn looks_like_interface(name: &str) -> bool {
    let mut characters = name.chars();
    characters.next() == Some('I') && characters.next().is_some_and(char::is_uppercase)
}

impl<'s> Extractor<'s> {
    fn text(&self, node: Node<'_>) -> &'s str {
        text_of(self.source, node)
    }

    fn is_local(&self, first: &str) -> bool {
        self.declared.roots.contains(first)
    }

    /// The type at the end of a path that names a namespace and then a type.
    fn namespaced(&self, segments: &[&str]) -> Typed {
        let Some((last, namespace)) = segments.split_last() else {
            return Typed {
                name: String::new(),
                path: None,
            };
        };
        let prefix = namespace.join(".");
        match namespace.first() {
            Some(first) if self.is_local(first) => Typed {
                name: (*last).to_owned(),
                path: Some(format!("{prefix}::{last}")),
            },
            Some(_) => Typed {
                name: format!("{prefix}::{last}"),
                path: None,
            },
            None => Typed {
                name: (*last).to_owned(),
                path: None,
            },
        }
    }

    fn alias_target(&self, name: &str) -> Option<Vec<&str>> {
        self.declared
            .aliases
            .get(name)
            .map(|segments| segments.iter().map(String::as_str).collect())
    }

    /// A name used as a type: what the file declares, an alias, else a guess in the namespace.
    fn simple_type(&self, name: &str, scope: usize) -> Option<Typed> {
        if self.declared.type_parameters.contains(name) {
            return None;
        }
        if let Some(path) = self.declared.declared_type(name, scope) {
            return Some(Typed {
                name: name.to_owned(),
                path: Some(path),
            });
        }
        if let Some(target) = self.alias_target(name) {
            return Some(self.namespaced(&target));
        }
        Some(Typed {
            name: name.to_owned(),
            path: self.candidates(name, scope),
        })
    }

    /// Where an undeclared type may live: the namespaces around the use, then local `using`s.
    fn candidates(&self, name: &str, scope: usize) -> Option<String> {
        let mut paths = Vec::new();
        if let Some(namespace) = self.declared.enclosing(scope, ScopeKind::Namespace) {
            let qualified = self.declared.qualified(namespace);
            paths.push(format!("{qualified}::{name}"));
            // a `using` inside the namespace comes before the namespaces around it
            paths.extend(
                self.locals
                    .iter()
                    .filter(|(owner, _)| *owner == namespace)
                    .map(|(_, using)| format!("{using}::{name}")),
            );
            // the name of a namespace holds those around it, so nothing above is searched
            let mut outer = qualified;
            for _ in 0..NAMESPACE_PARTS_MAX {
                let Some((above, _)) = outer.rsplit_once('.') else {
                    break;
                };
                if paths.len() >= ALTERNATIVES_MAX {
                    break;
                }
                paths.push(format!("{above}::{name}"));
                outer = above;
            }
        }
        paths.extend(
            self.locals
                .iter()
                .take(ALTERNATIVES_MAX)
                .map(|(_, using)| format!("{using}::{name}")),
        );
        alternatives(paths)
    }

    /// A dotted name used as a type: a nested type of the file, an alias or a namespace path.
    fn qualified_type(&self, segments: &[&str], scope: usize) -> Option<Typed> {
        let (first, rest) = segments.split_first()?;
        if rest.is_empty() {
            return self.simple_type(first, scope);
        }
        let last = (*segments.last()?).to_owned();
        if let Some(target) = self.alias_target(first) {
            let full: Vec<&str> = target.into_iter().chain(rest.iter().copied()).collect();
            return Some(self.namespaced(&full));
        }
        if let Some(declared) = self.declared.declared_type(first, scope) {
            return Some(Typed {
                name: last,
                path: Some(format!("{declared}::{}", rest.join("::"))),
            });
        }
        Some(self.namespaced(segments))
    }

    fn resolve_type(&self, node: Node<'_>, scope: usize) -> Option<Typed> {
        match node.kind() {
            "identifier" | "generic_name" => {
                self.simple_type(simple_name(self.source, node)?, scope)
            }
            "qualified_name" => self.qualified_type(&chain(self.source, node)?, scope),
            _ => None,
        }
    }

    /// The path of the type a call is made on, when it is known.
    fn receiver_type(&self, receiver: Node<'_>, scope: usize) -> Option<String> {
        if receiver.kind() == "this" {
            let own = self.declared.enclosing(scope, ScopeKind::Type)?;
            return Some(self.declared.qualified(own).to_owned());
        }
        let segments = chain(self.source, receiver)?;
        let (first, rest) = segments.split_first()?;
        if rest.is_empty() {
            if let Some(path) = self.declared.declared_type(first, scope) {
                return Some(path);
            }
            return self
                .alias_target(first)
                .and_then(|target| self.namespaced(&target).path);
        }
        self.qualified_type(&segments, scope)?.path
    }

    fn doc_of(&self, node: Node<'_>) -> String {
        let mut lines = Vec::new();
        let mut cursor = node.prev_sibling();
        while let Some(sibling) = cursor {
            let line = if sibling.kind() == "comment" {
                self.text(sibling).strip_prefix("///")
            } else {
                None
            };
            let Some(line) = line else {
                break;
            };
            lines.push(line);
            cursor = sibling.prev_sibling();
        }
        lines
            .iter()
            .rev()
            .map(|line| plain(line))
            .find(|line| !line.is_empty())
            .unwrap_or_default()
    }

    fn define(
        &mut self,
        node: Node<'_>,
        name: &str,
        qualified: String,
        kind: SymbolKind,
        ctx: Ctx,
    ) -> Option<usize> {
        let doc = self.doc_of(node);
        self.sink.add_symbol(NewSymbol {
            kind,
            name,
            qualified,
            parent: Some(ctx.parent),
            node,
            header_end: header_end(node),
            doc,
        })
    }

    fn type_edge(&mut self, from: usize, kind: EdgeKind, typed: Typed, line: u32) {
        // a type that is not known to be ours is no use of one of ours
        if kind == EdgeKind::UsesType && typed.path.is_none() {
            return;
        }
        self.sink
            .add_edge(from, kind, &typed.name, typed.path, line);
    }

    /// The types a type node mentions, as uses of types.
    fn type_uses(&mut self, node: Node<'_>, ctx: Ctx) {
        for head in type_nodes(node) {
            if let Some(typed) = self.resolve_type(head, ctx.scope) {
                self.type_edge(ctx.owner, EdgeKind::UsesType, typed, line_at(head));
            }
        }
    }

    fn using(&mut self, node: Node<'_>) {
        let alias = node.child_by_field_name("name");
        let Some(target) = named_children(node)
            .into_iter()
            .find(|child| Some(child.id()) != alias.map(|alias| alias.id()))
        else {
            return;
        };
        let Some(segments) = chain(self.source, target) else {
            return;
        };
        let Some(first) = segments.first() else {
            return;
        };
        let local = self.is_local(first);
        let is_static = children(node).iter().any(|child| child.kind() == "static");
        let line = line_at(node);
        // an alias or a static import names a type, any other `using` a namespace
        let (module, item) = match segments.split_last() {
            Some((last, namespace)) if alias.is_some() || is_static => {
                (namespace.join("."), Some(*last))
            }
            _ => (segments.join("."), None),
        };
        let import = ImportTarget {
            module: &module,
            item,
            local,
            separators: &['.'],
        };
        self.sink.add_import(self.file_module, &import, line);
    }

    /// The edges from a type to what it extends and implements.
    fn heritage(&mut self, node: Node<'_>, symbol: usize, ctx: Ctx) {
        let Some(list) = children(node)
            .into_iter()
            .find(|child| child.kind() == "base_list")
        else {
            return;
        };
        let owner = type_kind(node);
        for (index, entry) in named_children(list).into_iter().enumerate() {
            let entry = match entry.kind() {
                "primary_constructor_base_type" => entry.child_by_field_name("type"),
                "argument_list" => None,
                _ => Some(entry),
            };
            let Some(entry) = entry else {
                continue;
            };
            let heads = type_nodes(entry);
            for (position, head) in heads.iter().enumerate() {
                let Some(typed) = self.resolve_type(*head, ctx.scope) else {
                    continue;
                };
                let kind = if position == 0 {
                    self.relation(owner, index, &typed)
                } else {
                    EdgeKind::UsesType
                };
                self.type_edge(symbol, kind, typed, line_at(*head));
            }
        }
    }

    /// Whether a base type is extended or implemented, which only the declaration tells for sure.
    fn relation(&self, owner: Option<SymbolKind>, index: usize, base: &Typed) -> EdgeKind {
        let known = base
            .path
            .as_ref()
            .and_then(|path| self.declared.types.get(path));
        if owner == Some(SymbolKind::Interface) {
            return EdgeKind::Extends;
        }
        match known {
            Some(SymbolKind::Interface) => EdgeKind::Implements,
            Some(_) => EdgeKind::Extends,
            None if owner == Some(SymbolKind::Struct) || looks_like_interface(&base.name) => {
                EdgeKind::Implements
            }
            None if index == 0 => EdgeKind::Extends,
            None => EdgeKind::Implements,
        }
    }

    /// The path of the method an unqualified call may stand for, in the types around it.
    fn own_method(&self, name: &str, scope: usize) -> Option<String> {
        let mut at = self.declared.enclosing(scope, ScopeKind::Type);
        while let Some(index) = at {
            let declares = self
                .declared
                .methods
                .get(&index)
                .is_some_and(|methods| methods.contains(name));
            // another part of a partial type may declare it
            if declares || self.declared.partial.contains(&index) {
                return Some(format!("{}::{name}", self.declared.qualified(index)));
            }
            at = self.declared.scopes[index]
                .parent
                .and_then(|parent| self.declared.enclosing(parent, ScopeKind::Type));
        }
        None
    }

    fn invocation(&mut self, node: Node<'_>, ctx: Ctx) {
        let Some(function) = node.child_by_field_name("function") else {
            return;
        };
        let line = line_at(node);
        match function.kind() {
            "identifier" | "generic_name" => {
                let Some(name) = simple_name(self.source, function) else {
                    return;
                };
                if name == "nameof" {
                    return;
                }
                let path = self.own_method(name, ctx.scope);
                let local = self
                    .declared
                    .local_functions
                    .get(&ctx.member)
                    .is_some_and(|names| names.contains(name));
                if path.is_none() && local {
                    return;
                }
                self.sink
                    .add_edge(ctx.owner, EdgeKind::Calls, name, path, line);
            }
            "member_access_expression" => {
                let (Some(name), Some(receiver)) = (
                    function
                        .child_by_field_name("name")
                        .and_then(|name| simple_name(self.source, name)),
                    function.child_by_field_name("expression"),
                ) else {
                    return;
                };
                let path = self
                    .receiver_type(receiver, ctx.scope)
                    .map(|base| format!("{base}::{name}"));
                self.sink
                    .add_edge(ctx.owner, EdgeKind::Calls, name, path, line);
            }
            "conditional_access_expression" => {
                let binding = children(function)
                    .into_iter()
                    .find(|child| child.kind() == "member_binding_expression");
                if let Some(name) = binding
                    .and_then(|binding| binding.child_by_field_name("name"))
                    .and_then(|name| simple_name(self.source, name))
                {
                    self.sink
                        .add_edge(ctx.owner, EdgeKind::Calls, name, None, line);
                }
            }
            _ => {}
        }
    }

    /// Constructing a type calls it; what its type arguments name is used.
    fn creation(&mut self, node: Node<'_>, ctx: Ctx) {
        let Some(created) = node.child_by_field_name("type") else {
            return;
        };
        for (position, head) in type_nodes(created).into_iter().enumerate() {
            let Some(typed) = self.resolve_type(head, ctx.scope) else {
                continue;
            };
            if position == 0 {
                self.sink.add_edge(
                    ctx.owner,
                    EdgeKind::Calls,
                    &typed.name,
                    typed.path,
                    line_at(node),
                );
            } else {
                self.type_edge(ctx.owner, EdgeKind::UsesType, typed, line_at(head));
            }
        }
    }

    fn namespace(&mut self, node: Node<'_>, ctx: Ctx) -> Option<Ctx> {
        let scope = *self.declared.opened.get(&node.id())?;
        let name = self.text(node.child_by_field_name("name")?);
        let qualified = self.declared.qualified(scope).to_owned();
        let symbol = self.define(node, name, qualified, SymbolKind::Namespace, ctx)?;
        Some(Ctx {
            owner: ctx.owner,
            parent: symbol,
            scope,
            ..ctx
        })
    }

    fn type_item<'t>(&mut self, node: Node<'t>, ctx: Ctx) -> Next<'t, Ctx> {
        let (Some(name), Some(kind), Some(&scope)) = (
            node.child_by_field_name("name"),
            type_kind(node),
            self.declared.opened.get(&node.id()),
        ) else {
            return Next::Children(ctx);
        };
        let qualified = self.declared.qualified(scope).to_owned();
        let Some(symbol) = self.define(node, self.text(name), qualified, kind, ctx) else {
            return Next::Skip;
        };
        self.heritage(node, symbol, ctx);
        let inner = Ctx {
            owner: symbol,
            parent: symbol,
            scope,
            ..ctx
        };
        Next::Nodes(
            children(node)
                .into_iter()
                .filter(|child| child.kind() != "base_list")
                .map(|child| (child, inner))
                .collect(),
        )
    }

    /// A definition whose references belong to it, and whose own type is used by it.
    fn owned<'t>(&mut self, node: Node<'t>, symbol: usize, ctx: Ctx) -> Next<'t, Ctx> {
        let inner = Ctx {
            owner: symbol,
            member: node.id(),
            ..ctx
        };
        if let Some(declared) = type_field(node) {
            self.type_uses(declared, inner);
        }
        Next::Children(inner)
    }

    fn delegate<'t>(&mut self, node: Node<'t>, ctx: Ctx) -> Next<'t, Ctx> {
        let Some(name) = node.child_by_field_name("name") else {
            return Next::Children(ctx);
        };
        let name = self.text(name);
        let qualified = format!("{}::{name}", self.declared.qualified(ctx.scope));
        match self.define(node, name, qualified, SymbolKind::Type, ctx) {
            Some(symbol) => self.owned(node, symbol, ctx),
            None => Next::Skip,
        }
    }

    /// The name of a member that has a body: methods, constructors and operators.
    fn member_name(&self, node: Node<'_>) -> Option<String> {
        let named = |field: &str| node.child_by_field_name(field).map(|name| self.text(name));
        match node.kind() {
            "destructor_declaration" => named("name").map(|name| format!("~{name}")),
            "operator_declaration" => named("operator").map(|token| format!("operator {token}")),
            "conversion_operator_declaration" => {
                named("type").map(|target| format!("operator {target}"))
            }
            _ => named("name").map(str::to_owned),
        }
    }

    fn method<'t>(&mut self, node: Node<'t>, ctx: Ctx) -> Next<'t, Ctx> {
        let Some(name) = self.member_name(node) else {
            return Next::Children(ctx);
        };
        let qualified = format!("{}::{name}", self.declared.qualified(ctx.scope));
        match self.define(node, &name, qualified, SymbolKind::Method, ctx) {
            Some(symbol) => self.owned(node, symbol, ctx),
            None => Next::Skip,
        }
    }

    /// A constant, or a static read-only field, of a type.
    fn constant<'t>(&mut self, node: Node<'t>, ctx: Ctx) -> Next<'t, Ctx> {
        let field = node
            .parent()
            .and_then(|declaration| declaration.parent())
            .filter(|field| field.kind() == "field_declaration");
        let constant = field.is_some_and(|field| {
            has_modifier(self.source, field, "const")
                || (has_modifier(self.source, field, "static")
                    && has_modifier(self.source, field, "readonly"))
        });
        let Some(name) = node.child_by_field_name("name").filter(|_| constant) else {
            return Next::Children(ctx);
        };
        let name = self.text(name);
        let qualified = format!("{}::{name}", self.declared.qualified(ctx.scope));
        match self.define(node, name, qualified, SymbolKind::Const, ctx) {
            Some(symbol) => Next::Children(Ctx {
                owner: symbol,
                ..ctx
            }),
            None => Next::Skip,
        }
    }
}

/// The node that holds the type a node declares or converts to, if it has one.
fn type_field(node: Node<'_>) -> Option<Node<'_>> {
    match node.kind() {
        "as_expression" | "is_expression" => node.child_by_field_name("right"),
        // the type around them names what is inside, and is read as a whole
        "object_creation_expression"
        | "base_list"
        | "array_type"
        | "nullable_type"
        | "pointer_type"
        | "ref_type"
        | "scoped_type"
        | "tuple_element" => None,
        _ => node
            .child_by_field_name("type")
            .or_else(|| node.child_by_field_name("returns")),
    }
}

impl<'t> Visit<'t> for Extractor<'_> {
    type Ctx = Ctx;

    fn visit(&mut self, node: Node<'t>, ctx: Ctx, _: Option<Node<'t>>) -> Next<'t, Ctx> {
        match node.kind() {
            "comment" => Next::Skip,
            "using_directive" => {
                self.using(node);
                Next::Skip
            }
            "compilation_unit" => {
                let mut current = ctx;
                let mut nodes = Vec::new();
                for child in children(node) {
                    if child.kind() == "file_scoped_namespace_declaration" {
                        match self.namespace(child, current) {
                            Some(inner) => current = inner,
                            None => return Next::Skip,
                        }
                    } else {
                        nodes.push((child, current));
                    }
                }
                Next::Nodes(nodes)
            }
            "namespace_declaration" => match self.namespace(node, ctx) {
                Some(inner) => Next::Children(inner),
                None => Next::Skip,
            },
            "class_declaration"
            | "struct_declaration"
            | "interface_declaration"
            | "enum_declaration"
            | "record_declaration" => self.type_item(node, ctx),
            "delegate_declaration" => self.delegate(node, ctx),
            "method_declaration"
            | "constructor_declaration"
            | "destructor_declaration"
            | "operator_declaration"
            | "conversion_operator_declaration" => self.method(node, ctx),
            "accessor_declaration" => Next::Children(Ctx {
                member: node.id(),
                ..ctx
            }),
            "variable_declarator" => self.constant(node, ctx),
            "invocation_expression" => {
                self.invocation(node, ctx);
                Next::Children(ctx)
            }
            "object_creation_expression" => {
                self.creation(node, ctx);
                Next::Children(ctx)
            }
            _ => {
                if let Some(declared) = type_field(node) {
                    self.type_uses(declared, ctx);
                }
                Next::Children(ctx)
            }
        }
    }
}
