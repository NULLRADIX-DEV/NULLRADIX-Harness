//! Definitions and references of C# files.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Instant;

use nullradix_domain::{
    EdgeKind, PATH_ALTERNATIVES_SEPARATOR, ParsedFile, SymbolKind, csharp_module,
};
use tree_sitter::{Node, Tree};

use crate::common::{
    ALTERNATIVES_MAX, ImportTarget, NewSymbol, Next, Sink, Visit, alternatives, children, line_at,
    named_children, walk,
};

/// Scopes, namespace levels and base types one lookup of a type goes through before it stops.
const LOOKUP_STEPS_MAX: usize = 64;
/// Base types of one type that are looked through for a nested type; the rest are left out.
const BASES_PER_TYPE_MAX: usize = 16;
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
    /// The type parameters of a type.
    type_parameters: HashSet<String>,
    /// The namespaces of ours that a plain `using` of this block or file brings in.
    usings: Vec<String>,
    /// What each alias of this block or file stands for, segment by segment.
    aliases: HashMap<String, Vec<String>>,
}

/// The type parameters of a method, a local function or a delegate.
struct Generic {
    names: HashSet<String>,
    /// The generic declaration around it.
    parent: Option<usize>,
}

/// A base type as a declaration writes it, before the types of the file are all known.
struct BaseDeclared {
    /// The scope of the type that lists it.
    owner: usize,
    /// The scope around the declaration, where the base is looked up.
    scope: usize,
    segments: Vec<String>,
}

/// Where a name is used. This decides what it can stand for.
#[derive(Clone, Copy)]
struct Site {
    scope: usize,
    generic: Option<usize>,
    /// A type whose members are not in view, as in its own list of base types.
    hide: Option<usize>,
}

/// What a name used as a type stands for.
enum Looked {
    /// A type parameter. It is no type of ours.
    Parameter,
    /// A type the file declares, by its qualified name.
    Declared(String),
    /// A declared type that a part of a partial type elsewhere may shadow, declared one last.
    Doubtful(Vec<String>),
    /// An alias, with the segments it stands for.
    Alias(Vec<String>),
    /// Nothing the file knows: where the type may live, the likeliest first.
    Guess(Vec<String>),
}

/// What a file declares; read before any reference, as a type may be used above its definition.
#[derive(Default)]
struct Declarations {
    scopes: Vec<Scope>,
    /// The scope a namespace or type declaration opens, by the id of its node.
    opened: HashMap<usize, usize>,
    types: HashMap<String, SymbolKind>,
    /// The methods each type declares in all its parts, by the qualified name of the type.
    methods: HashMap<String, HashSet<String>>,
    /// Types that may have more members in another file, by qualified name.
    partial: HashSet<String>,
    generics: Vec<Generic>,
    /// The generic a method, local function or delegate declares, by the id of its node.
    generic_of: HashMap<usize, usize>,
    /// The local functions of each member, by the id of its node.
    local_functions: HashMap<usize, HashSet<String>>,
    /// The base types of each type that the file declares as well, by qualified name.
    bases: HashMap<String, Vec<String>>,
    pending_bases: Vec<BaseDeclared>,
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
            type_parameters: HashSet::new(),
            usings: Vec::new(),
            aliases: HashMap::new(),
        });
        self.scopes.len() - 1
    }

    /// Hands out what needs every declaration: the usings of ours and the bases of the file.
    fn settle(&mut self) {
        let mut taken = 0;
        for (scope, namespace) in std::mem::take(&mut self.usings) {
            let ours = namespace
                .split('.')
                .next()
                .is_some_and(|first| self.roots.contains(first));
            if ours && taken < ALTERNATIVES_FROM_USINGS_MAX {
                self.scopes[scope].usings.push(namespace);
                taken += 1;
            }
        }
        // outer types come first, so the base of a nested one is found through theirs
        for base in std::mem::take(&mut self.pending_bases) {
            let owner = self.scopes[base.owner].qualified.as_str();
            let full = self
                .bases
                .get(owner)
                .is_some_and(|known| known.len() >= BASES_PER_TYPE_MAX);
            if full {
                continue;
            }
            let Some(path) = self.declared_path(&base.segments, base.scope) else {
                continue;
            };
            match self.bases.get_mut(owner) {
                Some(known) => {
                    if !known.contains(&path) {
                        known.push(path);
                    }
                }
                None => {
                    self.bases.insert(owner.to_owned(), vec![path]);
                }
            }
        }
    }

    /// The type named by `rest` below the declared type `declared`, when the file declares it.
    fn below_declared(&self, declared: &str, rest: &[String]) -> Option<String> {
        let full = std::iter::once(declared)
            .chain(rest.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join("::");
        self.types.contains_key(&full).then_some(full)
    }

    /// What the file declares at `path`, or at the first of several alternative paths that it does.
    fn kind_of(&self, path: &str) -> Option<SymbolKind> {
        match path.strip_prefix(PATH_ALTERNATIVES_SEPARATOR) {
            Some(list) => list
                .split(PATH_ALTERNATIVES_SEPARATOR)
                .find_map(|alternative| self.types.get(alternative).copied()),
            None => self.types.get(path).copied(),
        }
    }

    /// The type a dotted name stands for when the file declares it.
    fn declared_path(&self, segments: &[String], scope: usize) -> Option<String> {
        let (first, rest) = segments.split_first()?;
        let site = Site {
            scope,
            generic: None,
            hide: None,
        };
        let namespaced = |parts: Vec<&str>| {
            let (last, namespace) = parts.split_last()?;
            let path = format!("{}::{last}", namespace.join("."));
            (!namespace.is_empty() && self.types.contains_key(&path)).then_some(path)
        };
        match self.lookup(first, site) {
            Looked::Declared(path) => self.below_declared(&path, rest),
            Looked::Doubtful(mut paths) => paths
                .pop()
                .and_then(|path| self.below_declared(&path, rest)),
            Looked::Alias(target) => namespaced(
                target
                    .iter()
                    .chain(rest)
                    .map(String::as_str)
                    .collect::<Vec<_>>(),
            ),
            Looked::Parameter | Looked::Guess(_) => {
                namespaced(segments.iter().map(String::as_str).collect())
            }
        }
    }

    /// The nested type `name` of `owner`, or of a base type of it that the file declares.
    fn nested_type<'a>(&'a self, owner: &'a str, name: &str, visits: &mut usize) -> Option<String> {
        let mut queue = VecDeque::from([owner]);
        let mut seen = HashSet::new();
        while let Some(current) = queue.pop_front() {
            if !seen.insert(current) {
                continue;
            }
            *visits += 1;
            if *visits > LOOKUP_STEPS_MAX {
                return None;
            }
            let candidate = format!("{current}::{name}");
            if self.types.contains_key(&candidate) {
                return Some(candidate);
            }
            if let Some(bases) = self.bases.get(current) {
                queue.extend(bases.iter().map(String::as_str));
            }
        }
        None
    }

    /// A declared type, put behind the places a part of a partial type elsewhere may hold it.
    fn found(mut doubts: Vec<String>, path: String) -> Looked {
        if doubts.is_empty() {
            return Looked::Declared(path);
        }
        doubts.push(path);
        Looked::Doubtful(doubts)
    }

    /// What a name used as a type stands for, looking where C# looks and in that order.
    fn lookup(&self, name: &str, site: Site) -> Looked {
        let mut steps = 0;
        // types looked through for a nested one, on top of the steps
        let mut visits = 0;
        let mut generic = site.generic;
        while let Some(index) = generic {
            steps += 1;
            if steps > LOOKUP_STEPS_MAX {
                return Looked::Guess(Vec::new());
            }
            if self.generics[index].names.contains(name) {
                return Looked::Parameter;
            }
            generic = self.generics[index].parent;
        }
        let mut guesses: Vec<String> = Vec::new();
        // nested types a part of a partial type in another file may declare
        let mut doubts: Vec<String> = Vec::new();
        let mut at = Some(site.scope);
        while let Some(index) = at {
            let scope = &self.scopes[index];
            match scope.kind {
                ScopeKind::Type => {
                    steps += 1;
                    if steps > LOOKUP_STEPS_MAX {
                        break;
                    }
                    if scope.type_parameters.contains(name) {
                        return Looked::Parameter;
                    }
                    if site.hide != Some(index) {
                        if let Some(found) = self.nested_type(&scope.qualified, name, &mut visits) {
                            return Self::found(doubts, found);
                        }
                        if self.partial.contains(&scope.qualified) {
                            let candidate = format!("{}::{name}", scope.qualified);
                            if doubts.len() + 1 < ALTERNATIVES_MAX {
                                doubts.push(candidate.clone());
                            }
                            push_guess(&mut guesses, candidate);
                        }
                    }
                }
                ScopeKind::Namespace => {
                    // a block named `A.B` is the levels `A.B` and `A`, its usings in `A.B`
                    let parent = scope
                        .parent
                        .map(|parent| &self.scopes[parent])
                        .filter(|parent| parent.kind == ScopeKind::Namespace)
                        .map_or("", |parent| parent.qualified.as_str());
                    let mut level = scope.qualified.as_str();
                    let mut innermost = true;
                    loop {
                        steps += 1;
                        if steps > LOOKUP_STEPS_MAX {
                            return Looked::Guess(guesses);
                        }
                        let candidate = format!("{level}::{name}");
                        if self.types.contains_key(&candidate) {
                            return Self::found(doubts, candidate);
                        }
                        if innermost && let Some(target) = scope.aliases.get(name) {
                            return Looked::Alias(target.clone());
                        }
                        push_guess(&mut guesses, candidate);
                        if innermost {
                            for using in &scope.usings {
                                push_guess(&mut guesses, format!("{using}::{name}"));
                            }
                        }
                        innermost = false;
                        match level.rsplit_once('.') {
                            Some((above, _)) if above.len() > parent.len() => level = above,
                            _ => break,
                        }
                    }
                }
                ScopeKind::File => {
                    steps += 1;
                    if steps > LOOKUP_STEPS_MAX {
                        break;
                    }
                    // the types of the file outside every namespace are named after the file
                    let global = format!("{}::{name}", scope.qualified);
                    if self.types.contains_key(&global) {
                        return Self::found(doubts, global);
                    }
                    if let Some(target) = scope.aliases.get(name) {
                        return Looked::Alias(target.clone());
                    }
                    for using in &scope.usings {
                        push_guess(&mut guesses, format!("{using}::{name}"));
                    }
                }
            }
            at = scope.parent;
        }
        Looked::Guess(guesses)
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

/// A place a type may live, as long as an edge keeps that many.
fn push_guess(guesses: &mut Vec<String>, path: String) {
    if guesses.len() < ALTERNATIVES_MAX {
        guesses.push(path);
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
    /// The generic declaration the code is in.
    generic: Option<usize>,
}

impl Collector<'_> {
    fn namespace(&mut self, node: Node<'_>, scope: usize) -> Option<usize> {
        let name = text_of(self.source, node.child_by_field_name("name")?);
        Some(self.found.open_namespace(node, name, scope))
    }

    /// The names a declaration lists as its type parameters.
    fn type_parameters(&self, node: Node<'_>) -> HashSet<String> {
        children(node)
            .into_iter()
            .find(|child| child.kind() == "type_parameter_list")
            .map_or_else(HashSet::new, |list| {
                named_children(list)
                    .into_iter()
                    .filter_map(|parameter| parameter.child_by_field_name("name"))
                    .map(|name| text_of(self.source, name).to_owned())
                    .collect()
            })
    }

    /// Notes the name of a method for the type that holds it.
    fn method(&mut self, node: Node<'_>, scope: usize) {
        if let Some(name) = node.child_by_field_name("name") {
            let owner = self.found.qualified(scope).to_owned();
            self.found
                .methods
                .entry(owner)
                .or_default()
                .insert(text_of(self.source, name).to_owned());
        }
    }

    /// The generic a method, local function or delegate declares, else the one around it.
    fn generic(&mut self, node: Node<'_>, around: Option<usize>) -> Option<usize> {
        let names = self.type_parameters(node);
        if names.is_empty() {
            return around;
        }
        self.found.generics.push(Generic {
            names,
            parent: around,
        });
        let index = self.found.generics.len() - 1;
        self.found.generic_of.insert(node.id(), index);
        Some(index)
    }

    /// The first type of each entry in the base list of a type, for the file to look up later.
    fn bases(&mut self, node: Node<'_>, owner: usize, scope: usize) {
        let Some(list) = children(node)
            .into_iter()
            .find(|child| child.kind() == "base_list")
        else {
            return;
        };
        for entry in named_children(list) {
            let entry = match entry.kind() {
                "primary_constructor_base_type" => entry.child_by_field_name("type"),
                "argument_list" => None,
                _ => Some(entry),
            };
            let Some(segments) = entry.and_then(|entry| chain(self.source, entry)) else {
                continue;
            };
            self.found.pending_bases.push(BaseDeclared {
                owner,
                scope,
                segments: segments.into_iter().map(str::to_owned).collect(),
            });
        }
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
            self.found.scopes[scope].aliases.insert(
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
        let Place {
            scope,
            member,
            generic,
        } = place;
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
                                ..place
                            },
                        ));
                    }
                }
                Next::Nodes(nodes)
            }
            "namespace_declaration" => Next::Children(Place {
                scope: self.namespace(node, scope).unwrap_or(scope),
                ..place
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
                    return Next::Children(Place {
                        generic: self.generic(node, generic),
                        ..place
                    });
                }
                if has_modifier(self.source, node, "partial") {
                    self.found.partial.insert(qualified.clone());
                }
                let opened = self
                    .found
                    .open(qualified.clone(), ScopeKind::Type, Some(scope));
                self.found.scopes[opened].type_parameters = self.type_parameters(node);
                self.found.opened.insert(node.id(), opened);
                self.bases(node, opened, scope);
                Next::Children(Place {
                    scope: opened,
                    ..place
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
                Next::Children(Place {
                    generic: self.generic(node, generic),
                    ..place
                })
            }
            "using_directive" => {
                self.using(node, scope);
                Next::Skip
            }
            "comment" => Next::Skip,
            _ if is_member(node) => {
                let mut generic = generic;
                if node.kind() == "method_declaration" {
                    self.method(node, scope);
                    generic = self.generic(node, generic);
                }
                Next::Children(Place {
                    member: node.id(),
                    generic,
                    ..place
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
    /// The generic declaration the code is in.
    generic: Option<usize>,
}

impl Ctx {
    fn site(self) -> Site {
        Site {
            scope: self.scope,
            generic: self.generic,
            hide: None,
        }
    }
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
        generic: None,
    };
    if !walk(&mut collector, root, start, deadline) {
        return None;
    }
    collector.found.settle();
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
    let mut extractor = Extractor {
        sink,
        source,
        file_module,
        declared: collector.found,
    };
    let ctx = Ctx {
        owner: file_module,
        parent: file_module,
        scope: file_scope,
        member: root.id(),
        generic: None,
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

    /// The type an alias stands for.
    fn aliased(&self, target: &[String]) -> Typed {
        self.namespaced(&target.iter().map(String::as_str).collect::<Vec<_>>())
    }

    /// A name used as a type: what the file declares, an alias, else a guess where C# looks.
    fn simple_type(&self, name: &str, site: Site) -> Option<Typed> {
        Some(match self.declared.lookup(name, site) {
            Looked::Parameter => return None,
            Looked::Declared(path) => Typed {
                name: name.to_owned(),
                path: Some(path),
            },
            Looked::Alias(target) => self.aliased(&target),
            Looked::Doubtful(paths) | Looked::Guess(paths) => Typed {
                name: name.to_owned(),
                path: alternatives(paths),
            },
        })
    }

    /// A dotted name used as a type: a nested type of the file, an alias or a namespace path.
    fn qualified_type(&self, segments: &[&str], site: Site) -> Option<Typed> {
        let (first, rest) = segments.split_first()?;
        if rest.is_empty() {
            return self.simple_type(first, site);
        }
        let last = (*segments.last()?).to_owned();
        let declared = match self.declared.lookup(first, site) {
            Looked::Parameter => return None,
            Looked::Alias(target) => {
                let mut full: Vec<&str> = target.iter().map(String::as_str).collect();
                full.extend(rest);
                return Some(self.namespaced(&full));
            }
            Looked::Declared(declared) => declared,
            Looked::Doubtful(mut paths) => paths.pop()?,
            Looked::Guess(_) => return Some(self.namespaced(segments)),
        };
        Some(Typed {
            name: last,
            path: Some(format!("{declared}::{}", rest.join("::"))),
        })
    }

    fn resolve_type(&self, node: Node<'_>, site: Site) -> Option<Typed> {
        match node.kind() {
            "identifier" | "generic_name" => {
                self.simple_type(simple_name(self.source, node)?, site)
            }
            "qualified_name" => self.qualified_type(&chain(self.source, node)?, site),
            _ => None,
        }
    }

    /// The path of the type a call is made on, when it is known.
    fn receiver_type(&self, receiver: Node<'_>, site: Site) -> Option<String> {
        if receiver.kind() == "this" {
            let own = self.declared.enclosing(site.scope, ScopeKind::Type)?;
            return Some(self.declared.qualified(own).to_owned());
        }
        let segments = chain(self.source, receiver)?;
        let (first, rest) = segments.split_first()?;
        if rest.is_empty() {
            return match self.declared.lookup(first, site) {
                Looked::Declared(path) => Some(path),
                Looked::Doubtful(mut paths) => paths.pop(),
                Looked::Alias(target) => self.aliased(&target).path,
                Looked::Parameter | Looked::Guess(_) => None,
            };
        }
        self.qualified_type(&segments, site)?.path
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
            if let Some(typed) = self.resolve_type(head, ctx.site()) {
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
    fn heritage(&mut self, node: Node<'_>, symbol: usize, ctx: Ctx, own: usize) {
        let Some(list) = children(node)
            .into_iter()
            .find(|child| child.kind() == "base_list")
        else {
            return;
        };
        // its type parameters are in view, its nested types are not
        let site = Site {
            scope: own,
            generic: ctx.generic,
            hide: Some(own),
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
                let Some(typed) = self.resolve_type(*head, site) else {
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
            .and_then(|path| self.declared.kind_of(path));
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

    /// Where the method an unqualified call may stand for is, in the types around it.
    fn own_method(&self, name: &str, scope: usize) -> Option<String> {
        let mut paths = Vec::new();
        let mut at = self.declared.enclosing(scope, ScopeKind::Type);
        for _ in 0..LOOKUP_STEPS_MAX {
            let Some(index) = at else {
                break;
            };
            let owner = self.declared.qualified(index);
            let path = format!("{owner}::{name}");
            // the parts of a type in this file are taken together
            if self
                .declared
                .methods
                .get(owner)
                .is_some_and(|methods| methods.contains(name))
            {
                paths.push(path);
                break;
            }
            // another file may hold a part that declares it, so the types around stay in play
            if self.declared.partial.contains(owner) {
                paths.push(path);
            }
            at = self.declared.scopes[index]
                .parent
                .and_then(|parent| self.declared.enclosing(parent, ScopeKind::Type));
        }
        alternatives(paths)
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
                    .receiver_type(receiver, ctx.site())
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
            let Some(typed) = self.resolve_type(head, ctx.site()) else {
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
        self.heritage(node, symbol, ctx, scope);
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
        let ctx = match self.declared.generic_of.get(&node.id()) {
            Some(&generic) => Ctx {
                generic: Some(generic),
                ..ctx
            },
            None => ctx,
        };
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
