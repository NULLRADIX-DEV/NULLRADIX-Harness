//! Definitions and references of Rust files.

use std::collections::{HashMap, HashSet};

use nullradix_domain::{
    CodePackage, CodeWorkspace, EdgeKind, ParsedFile, SymbolKind, crate_ident, rust_module,
    rust_package,
};
use tree_sitter::{Node, Tree};

use std::time::Instant;

use crate::common::{CLOCK_EVERY, NewSymbol, Next, Sink, Visit, children, line_at, walk};

/// Segments a `use` path may have; longer ones are not followed.
const USE_DEPTH_MAX: usize = 64;
/// Names one `use` declaration may bring in.
const USE_ITEMS_MAX: usize = 10_000;
/// Blocks with a `use` that may nest; deeper ones share the names of the last scope.
const SCOPE_DEPTH_MAX: usize = 16;

/// What names resolve against inside a container such as an impl block or a trait.
struct Container {
    /// Qualified name the members are named after.
    prefix: String,
    /// Symbol the members hang below.
    parent: usize,
    /// Path of the type `self` stands for.
    self_type: String,
}

#[derive(Clone, Copy)]
struct Ctx {
    /// The symbol references are attributed to.
    owner: usize,
    /// The module symbol names are declared in.
    module: usize,
    container: Option<usize>,
    /// Inside a function body, whose items are not mapped.
    in_fn: bool,
    /// The innermost block that brought names in with `use`.
    scope: Option<usize>,
}

/// Where a path is written: its module and the innermost block that imported names.
#[derive(Clone, Copy)]
struct Place<'a> {
    module: &'a str,
    scope: Option<usize>,
}

/// The names a block brings in with `use`, seen inside that block only.
struct Scope {
    parent: Option<usize>,
    depth: usize,
    bindings: HashMap<String, String>,
    glob: bool,
}

/// Names a block that shares the scope of an outer block put there, to take back at its end.
struct Undo {
    /// Byte offset at which the block ends.
    end: usize,
    scope: usize,
    previous: Vec<(String, Option<String>)>,
    glob: bool,
}

struct Extractor<'s> {
    sink: Sink<'s>,
    crate_name: String,
    local_crates: HashSet<String>,
    /// The names each module brings in, by the module's path.
    bindings: HashMap<String, HashMap<String, String>>,
    declared: HashMap<String, HashSet<String>>,
    /// Modules with a glob import.
    globs: HashSet<String>,
    containers: Vec<Container>,
    types: HashMap<String, usize>,
    scopes: Vec<Scope>,
    undo: Vec<Undo>,
    /// Crates the code of this package writes under another name, by that name.
    renames: HashMap<String, String>,
    deadline: Instant,
    /// A walk inside a macro body ran past the deadline.
    timed_out: bool,
}

/// One name a `use` brings in.
struct UseItem {
    path: Vec<String>,
    alias: Option<String>,
    glob: bool,
}

pub(crate) fn extract(
    source: &str,
    tree: &Tree,
    path: &str,
    packages: &[CodePackage],
    workspace: &CodeWorkspace,
    deadline: Instant,
) -> Option<ParsedFile> {
    let module = rust_module(path, packages);
    let crate_name = module.crate_name.clone();
    let mut local_crates: HashSet<String> = packages
        .iter()
        .map(|package| crate_ident(&package.name))
        .collect();
    local_crates.insert(crate_name.clone());
    // a rename of a crate outside the repository changes nothing
    let renames = rust_package(path, packages)
        .map_or_default(|package| workspace.renames_of(&package.dir))
        .iter()
        .filter(|rename| local_crates.contains(&rename.package))
        .map(|rename| (rename.alias.clone(), rename.package.clone()))
        .collect();
    let mut extractor = Extractor {
        sink: Sink::new(source),
        crate_name,
        local_crates,
        bindings: HashMap::new(),
        declared: HashMap::new(),
        globs: HashSet::new(),
        containers: Vec::new(),
        types: HashMap::new(),
        scopes: Vec::new(),
        undo: Vec::new(),
        renames,
        deadline,
        timed_out: false,
    };
    let root = tree.root_node();
    let qualified = module.qualified();
    let qualified_root = qualified.clone();
    let name = module
        .path
        .last()
        .map_or_else(|| module.crate_name.clone(), Clone::clone);
    let doc = inner_doc(&extractor.sink, root);
    let Some(file_module) = extractor.sink.add_symbol(NewSymbol {
        kind: SymbolKind::Module,
        name: &name,
        qualified: qualified.clone(),
        parent: None,
        node: root,
        header_end: Some(root.start_byte()),
        doc,
    }) else {
        return Some(extractor.sink.finish());
    };
    extractor.types.insert(qualified, file_module);
    if !extractor.scan(root, &qualified_root, deadline) {
        return None;
    }
    let ctx = Ctx {
        owner: file_module,
        module: file_module,
        container: None,
        in_fn: false,
        scope: None,
    };
    if !walk(&mut extractor, root, ctx, deadline) || extractor.timed_out {
        return None;
    }
    Some(extractor.sink.finish())
}

/// The first line of the `//!` comment a file starts with.
fn inner_doc(sink: &Sink<'_>, root: Node<'_>) -> String {
    let mut cursor = root.walk();
    for child in root.children(&mut cursor) {
        if child.kind() != "line_comment" {
            break;
        }
        if let Some(rest) = sink.text(child).strip_prefix("//!") {
            if !rest.trim().is_empty() {
                return rest.trim().to_owned();
            }
        } else {
            break;
        }
    }
    String::new()
}

fn join(prefix: &str, segments: &[String]) -> String {
    let mut text = prefix.to_owned();
    for segment in segments {
        if !text.is_empty() {
            text.push_str("::");
        }
        text.push_str(segment);
    }
    text
}

/// `a::b::self` names `a::b`.
fn without_self(mut path: Vec<String>) -> Vec<String> {
    if path.len() > 1 && path.last().is_some_and(|last| last == "self") {
        path.pop();
    }
    path
}

/// The name a `use` item is known by.
fn local_name(item: &UseItem) -> Option<String> {
    let local = item.alias.clone().or_else(|| item.path.last().cloned());
    local.filter(|local| local != "_")
}

fn parent_path(path: &str) -> &str {
    path.rsplit_once("::").map_or(path, |(parent, _)| parent)
}

impl<'s> Extractor<'s> {
    fn text(&self, node: Node<'_>) -> &'s str {
        self.sink.text(node)
    }

    /// The names of a path node, outermost first.
    fn segments(&self, mut node: Node<'_>) -> Option<Vec<String>> {
        let mut reversed = Vec::new();
        loop {
            match node.kind() {
                "identifier" | "type_identifier" | "field_identifier" | "crate" | "self"
                | "super" => {
                    reversed.push(self.text(node).to_owned());
                    break;
                }
                "scoped_identifier" | "scoped_type_identifier" => {
                    reversed.push(self.text(node.child_by_field_name("name")?).to_owned());
                    match node.child_by_field_name("path") {
                        Some(path) => node = path,
                        None => break,
                    }
                }
                "generic_type" | "reference_type" | "pointer_type" => {
                    node = node.child_by_field_name("type")?;
                }
                "generic_function" => node = node.child_by_field_name("function")?,
                _ => return None,
            }
        }
        reversed.reverse();
        Some(reversed)
    }

    /// Reads what each module declares and imports; false when the deadline passed first.
    fn scan(&mut self, root: Node<'_>, module: &str, deadline: Instant) -> bool {
        // the module of a node is the index of its path in `modules`
        let mut modules = vec![module.to_owned()];
        let mut stack = vec![(root, 0_usize)];
        let mut handled = 0_usize;
        while let Some((node, current)) = stack.pop() {
            handled += 1;
            if handled.is_multiple_of(CLOCK_EVERY) && Instant::now() >= deadline {
                return false;
            }
            let mut inner = current;
            match node.kind() {
                "struct_item" | "union_item" | "enum_item" | "trait_item" | "type_item"
                | "function_item" | "const_item" | "static_item" | "mod_item"
                | "macro_definition" => {
                    if let Some(name) = node.child_by_field_name("name") {
                        let name = self.text(name).to_owned();
                        if node.kind() == "mod_item" && node.child_by_field_name("body").is_some() {
                            modules.push(format!("{}::{name}", modules[current]));
                            inner = modules.len() - 1;
                        }
                        self.declared
                            .entry(modules[current].clone())
                            .or_default()
                            .insert(name);
                    }
                    // what a function body declares or imports is its own, not the module's
                    if node.kind() == "function_item" {
                        continue;
                    }
                }
                // a block imports for itself, whether in a function or a constant
                "block" => continue,
                "use_declaration" => {
                    let module = modules[current].clone();
                    let (names, glob) = self.use_bindings(node, &module);
                    if glob {
                        self.globs.insert(module.clone());
                    }
                    self.bindings.entry(module).or_default().extend(names);
                    continue;
                }
                _ => {}
            }
            let mut cursor = node.walk();
            stack.extend(node.children(&mut cursor).map(|child| (child, inner)));
        }
        true
    }

    /// What a `use` declaration binds in `module`, and whether it has a glob.
    fn use_bindings(&self, declaration: Node<'_>, module: &str) -> (Vec<(String, String)>, bool) {
        let mut names = Vec::new();
        let mut glob = false;
        for item in self.use_items(declaration) {
            if item.glob {
                glob = true;
                continue;
            }
            let Some(path) = self.absolute(&item.path, module) else {
                continue;
            };
            if let Some(local) = local_name(&item) {
                names.push((local, path));
            }
        }
        (names, glob)
    }

    /// The path of a `use` in a block; its first name may come from another import.
    fn expand(
        &self,
        path: &[String],
        place: Place<'_>,
        local: Option<&HashMap<String, String>>,
        own: Option<&str>,
    ) -> Option<String> {
        let first = path.first()?;
        if !matches!(first.as_str(), "crate" | "self" | "super") && own != Some(first.as_str()) {
            let bound = local
                .and_then(|names| names.get(first))
                .or_else(|| self.visible(place.module, place.scope, first));
            if let Some(bound) = bound {
                return Some(join(bound, &path[1..]));
            }
        }
        self.absolute(path, place.module)
    }

    /// The path a name of `module` was brought in as.
    fn bound(&self, module: &str, name: &str) -> Option<&String> {
        self.bindings.get(module)?.get(name)
    }

    /// The path a name stands for at a place: a block import first, else the module.
    fn visible(&self, module: &str, scope: Option<usize>, name: &str) -> Option<&String> {
        let mut at = scope;
        while let Some(current) = at {
            let scope = &self.scopes[current];
            if let Some(path) = scope.bindings.get(name) {
                return Some(path);
            }
            at = scope.parent;
        }
        self.bound(module, name)
    }

    /// Whether a block around the place has a glob import.
    fn scope_globbed(&self, scope: Option<usize>) -> bool {
        let mut at = scope;
        while let Some(current) = at {
            let scope = &self.scopes[current];
            if scope.glob {
                return true;
            }
            at = scope.parent;
        }
        false
    }

    /// A path that leaves the module as written, but for a renamed crate at its head.
    fn external(&self, path: &[String]) -> String {
        match path.first().and_then(|first| self.renames.get(first)) {
            Some(package) => join(package, &path[1..]),
            None => join("", path),
        }
    }

    fn declares(&self, module: &str, name: &str) -> bool {
        self.declared
            .get(module)
            .is_some_and(|names| names.contains(name))
    }

    /// The names a `use` declaration brings in, braces unfolded.
    fn use_items(&self, declaration: Node<'_>) -> Vec<UseItem> {
        let mut items = Vec::new();
        let Some(argument) = declaration.child_by_field_name("argument") else {
            return items;
        };
        let mut stack = vec![(argument, Vec::<String>::new())];
        while let Some((node, prefix)) = stack.pop() {
            if prefix.len() > USE_DEPTH_MAX || items.len() >= USE_ITEMS_MAX {
                continue;
            }
            match node.kind() {
                "scoped_use_list" => {
                    let mut prefix = prefix;
                    if let Some(path) = node.child_by_field_name("path")
                        && let Some(segments) = self.segments(path)
                    {
                        prefix.extend(segments);
                    }
                    if let Some(list) = node.child_by_field_name("list") {
                        stack.push((list, prefix));
                    }
                }
                "use_list" => {
                    let mut cursor = node.walk();
                    for child in node.named_children(&mut cursor) {
                        stack.push((child, prefix.clone()));
                    }
                }
                "use_as_clause" => {
                    if let Some(path) = node.child_by_field_name("path")
                        && let Some(segments) = self.segments(path)
                    {
                        let mut full = prefix;
                        full.extend(segments);
                        let alias = node
                            .child_by_field_name("alias")
                            .map(|alias| self.text(alias).to_owned());
                        items.push(UseItem {
                            path: without_self(full),
                            alias,
                            glob: false,
                        });
                    }
                }
                "use_wildcard" => {
                    let mut full = prefix;
                    let mut cursor = node.walk();
                    if let Some(path) = node.named_children(&mut cursor).next()
                        && let Some(segments) = self.segments(path)
                    {
                        full.extend(segments);
                    }
                    items.push(UseItem {
                        path: full,
                        alias: None,
                        glob: true,
                    });
                }
                _ => {
                    if let Some(segments) = self.segments(node) {
                        let mut full = prefix;
                        full.extend(segments);
                        items.push(UseItem {
                            path: without_self(full),
                            alias: None,
                            glob: false,
                        });
                    }
                }
            }
        }
        items.reverse();
        items
    }

    /// The path of a `use` as seen from the crate root, or as written when it leaves the crate.
    fn absolute(&self, path: &[String], module: &str) -> Option<String> {
        let first = path.first()?;
        Some(match first.as_str() {
            "crate" => join(&self.crate_name, &path[1..]),
            "self" => join(module, &path[1..]),
            "super" => {
                let mut base = module;
                let mut at = 0;
                while path.get(at).is_some_and(|segment| segment == "super") {
                    base = parent_path(base);
                    at += 1;
                }
                join(base, &path[at..])
            }
            _ if self.declares(module, first) && self.bound(module, first).is_none() => {
                join(module, path)
            }
            _ => self.external(path),
        })
    }

    /// Where a path used in code leads, seen from a place; none for a name nothing explains.
    fn qualify(
        &self,
        segments: &[String],
        place: Place<'_>,
        self_type: Option<&str>,
        globbed: bool,
    ) -> Option<String> {
        let Place { module, scope } = place;
        let first = segments.first()?;
        let rest = &segments[1..];
        match first.as_str() {
            "crate" | "self" | "super" => self.absolute(segments, module),
            "Self" => self_type.map(|own| join(own, rest)),
            _ => {
                if let Some(bound) = self.visible(module, scope, first) {
                    return Some(join(bound, rest));
                }
                if self.declares(module, first)
                    || (globbed
                        && segments.len() == 1
                        && (self.globs.contains(module) || self.scope_globbed(scope)))
                {
                    return Some(join(module, segments));
                }
                // an unknown capitalized head is a prelude type, a lowercase one a crate
                (segments.len() > 1 && !first.starts_with(char::is_uppercase))
                    .then(|| self.external(segments))
            }
        }
    }

    fn is_local(&self, path: &str) -> bool {
        path.split("::")
            .next()
            .is_some_and(|first| self.local_crates.contains(first))
    }

    /// The name and path a reference is stored with: a path alone when it leaves the repository.
    fn target(&self, path: &str) -> (String, Option<String>) {
        if self.is_local(path) {
            let name = path.rsplit("::").next().unwrap_or(path).to_owned();
            (name, Some(path.to_owned()))
        } else {
            (path.to_owned(), None)
        }
    }

    fn module_path(&self, ctx: Ctx) -> String {
        self.sink.qualified(ctx.module).to_owned()
    }

    fn self_type(&self, ctx: Ctx) -> Option<&str> {
        ctx.container
            .map(|container| self.containers[container].self_type.as_str())
    }

    fn doc_of(&self, node: Node<'_>) -> String {
        let mut lines = Vec::new();
        let mut cursor = node.prev_sibling();
        while let Some(sibling) = cursor {
            match sibling.kind() {
                "line_comment" => match self.text(sibling).strip_prefix("///") {
                    Some(rest) => lines.push(rest.trim()),
                    None => break,
                },
                "block_comment" => {
                    let text = self.text(sibling);
                    let Some(body) = text.strip_prefix("/**") else {
                        break;
                    };
                    let first = body
                        .trim_end_matches("*/")
                        .lines()
                        .map(|line| line.trim().trim_start_matches('*').trim())
                        .find(|line| !line.is_empty())
                        .unwrap_or("");
                    lines.push(first);
                }
                "attribute_item" => {}
                _ => break,
            }
            cursor = sibling.prev_sibling();
        }
        lines
            .iter()
            .rev()
            .find(|line| !line.is_empty())
            .map_or_else(String::new, |line| (*line).to_owned())
    }

    /// A definition below the current module or container.
    fn define(&mut self, node: Node<'_>, ctx: Ctx, kind: SymbolKind) -> Option<usize> {
        let name = self.text(node.child_by_field_name("name")?);
        let (prefix, parent, kind) = match ctx.container {
            Some(container) => {
                let container = &self.containers[container];
                let kind = if kind == SymbolKind::Function {
                    SymbolKind::Method
                } else {
                    kind
                };
                (container.prefix.clone(), container.parent, kind)
            }
            None => (self.module_path(ctx), ctx.module, kind),
        };
        let header_end = node
            .child_by_field_name("body")
            .or_else(|| node.child_by_field_name("value"))
            .map(|body| body.start_byte());
        let doc = self.doc_of(node);
        let symbol = self.sink.add_symbol(NewSymbol {
            kind,
            name,
            qualified: format!("{prefix}::{name}"),
            parent: Some(parent),
            node,
            header_end,
            doc,
        })?;
        if matches!(
            kind,
            SymbolKind::Struct | SymbolKind::Enum | SymbolKind::Trait | SymbolKind::Type
        ) {
            let qualified = self.sink.qualified(symbol).to_owned();
            self.types.insert(qualified, symbol);
        }
        Some(symbol)
    }

    fn use_declaration(&mut self, node: Node<'_>, ctx: Ctx) {
        let module = self.module_path(ctx);
        for item in self.use_items(node) {
            let Some(path) = self.absolute(&item.path, &module) else {
                continue;
            };
            let (name, target) = self.target(&path);
            self.sink
                .add_edge(ctx.module, EdgeKind::Imports, &name, target, line_at(node));
        }
    }

    fn mod_item<'t>(&mut self, node: Node<'_>, ctx: Ctx) -> Next<'t, Ctx> {
        let Some(name_node) = node.child_by_field_name("name") else {
            return Next::Skip;
        };
        let name = self.text(name_node);
        if node.child_by_field_name("body").is_none() {
            let path = format!("{}::{name}", self.module_path(ctx));
            self.sink.add_edge(
                ctx.module,
                EdgeKind::Imports,
                name,
                Some(path),
                line_at(node),
            );
            return Next::Skip;
        }
        let Some(module) = self.define(node, ctx, SymbolKind::Module) else {
            return Next::Skip;
        };
        Next::Children(Ctx {
            owner: module,
            module,
            container: None,
            in_fn: false,
            scope: None,
        })
    }

    fn trait_item<'t>(&mut self, node: Node<'t>, ctx: Ctx) -> Next<'t, Ctx> {
        let Some(symbol) = self.define(node, ctx, SymbolKind::Trait) else {
            return Next::Skip;
        };
        if let Some(bounds) = node.child_by_field_name("bounds") {
            let mut cursor = bounds.walk();
            for bound in bounds.named_children(&mut cursor) {
                self.reference(bound, symbol, ctx, EdgeKind::Extends);
            }
        }
        let qualified = self.sink.qualified(symbol).to_owned();
        self.containers.push(Container {
            prefix: qualified.clone(),
            parent: symbol,
            self_type: qualified,
        });
        let inner = Ctx {
            owner: symbol,
            container: Some(self.containers.len() - 1),
            ..ctx
        };
        let bounds = node.child_by_field_name("bounds").map(|bounds| bounds.id());
        let mut cursor = node.walk();
        let rest = node
            .children(&mut cursor)
            .filter(|child| Some(child.id()) != bounds)
            .map(|child| (child, inner))
            .collect();
        Next::Nodes(rest)
    }

    fn impl_item<'t>(&mut self, node: Node<'t>, ctx: Ctx) -> Next<'t, Ctx> {
        let Some(body) = node.child_by_field_name("body") else {
            return Next::Skip;
        };
        let Some(type_segments) = node
            .child_by_field_name("type")
            .and_then(|own| self.segments(own))
        else {
            return Next::Nodes(vec![(body, ctx)]);
        };
        let module = self.module_path(ctx);
        let place = Place {
            module: &module,
            scope: ctx.scope,
        };
        let type_path = self
            .qualify(&type_segments, place, None, false)
            .unwrap_or_else(|| join(&module, &type_segments));
        let type_name = type_segments.last().cloned().unwrap_or_default();
        let trait_node = node.child_by_field_name("trait");
        let container = if let Some(trait_node) = trait_node {
            let trait_name = self
                .segments(trait_node)
                .and_then(|segments| segments.last().cloned())
                .unwrap_or_default();
            let doc = self.doc_of(node);
            let Some(symbol) = self.sink.add_symbol(NewSymbol {
                kind: SymbolKind::Impl,
                name: &type_name,
                qualified: format!("{module}::<{type_name} as {trait_name}>"),
                parent: Some(ctx.module),
                node,
                header_end: Some(body.start_byte()),
                doc,
            }) else {
                return Next::Skip;
            };
            self.reference(trait_node, symbol, ctx, EdgeKind::Implements);
            Container {
                prefix: self.sink.qualified(symbol).to_owned(),
                parent: symbol,
                self_type: type_path,
            }
        } else {
            let parent = self.types.get(&type_path).copied().unwrap_or(ctx.module);
            Container {
                prefix: type_path.clone(),
                parent,
                self_type: type_path,
            }
        };
        let owner = if trait_node.is_some() {
            container.parent
        } else {
            ctx.owner
        };
        self.containers.push(container);
        Next::Nodes(vec![(
            body,
            Ctx {
                owner,
                container: Some(self.containers.len() - 1),
                ..ctx
            },
        )])
    }

    /// A reference to the type or trait a node names.
    fn reference(&mut self, node: Node<'_>, from: usize, ctx: Ctx, kind: EdgeKind) {
        let Some(segments) = self.segments(node) else {
            return;
        };
        let module = self.module_path(ctx);
        let place = Place {
            module: &module,
            scope: ctx.scope,
        };
        let Some(path) = self.qualify(&segments, place, self.self_type(ctx), true) else {
            return;
        };
        let (name, target) = self.target(&path);
        self.sink.add_edge(from, kind, &name, target, line_at(node));
    }

    fn call(&mut self, node: Node<'_>, ctx: Ctx) {
        let Some(function) = node.child_by_field_name("function") else {
            return;
        };
        let function = if function.kind() == "generic_function" {
            function.child_by_field_name("function").unwrap_or(function)
        } else {
            function
        };
        let line = line_at(node);
        match function.kind() {
            "identifier" | "scoped_identifier" => {
                if let Some(segments) = self.segments(function) {
                    self.path_call(&segments, ctx, line);
                }
            }
            "field_expression" => {
                let Some(field) = function.child_by_field_name("field") else {
                    return;
                };
                let on_self = function
                    .child_by_field_name("value")
                    .is_some_and(|value| value.kind() == "self");
                self.method_call(self.text(field), on_self, ctx, line);
            }
            _ => {}
        }
    }

    /// A call of a function or constructor named by a path.
    fn path_call(&mut self, segments: &[String], ctx: Ctx, line: u32) {
        let module = self.module_path(ctx);
        let place = Place {
            module: &module,
            scope: ctx.scope,
        };
        // a capitalized name nobody declared is a variant or tuple struct of a prelude
        let unknown_constructor = segments.len() == 1
            && segments[0].starts_with(char::is_uppercase)
            && self.visible(&module, ctx.scope, &segments[0]).is_none()
            && !self.declares(&module, &segments[0]);
        if unknown_constructor {
            return;
        }
        if let Some(path) = self.qualify(segments, place, self.self_type(ctx), true) {
            let (name, target) = self.target(&path);
            self.sink
                .add_edge(ctx.owner, EdgeKind::Calls, &name, target, line);
        }
    }

    /// A method call; only a receiver that is `self` says where the method lives.
    fn method_call(&mut self, name: &str, on_self: bool, ctx: Ctx, line: u32) {
        let path = if on_self {
            self.self_type(ctx).map(|own| format!("{own}::{name}"))
        } else {
            None
        };
        self.sink
            .add_edge(ctx.owner, EdgeKind::Calls, name, path, line);
    }

    fn type_use(&mut self, node: Node<'_>, ctx: Ctx, parent: Option<Node<'_>>) {
        if let Some(parent) = parent
            && parent
                .child_by_field_name("name")
                .is_some_and(|name| name.id() == node.id())
        {
            return;
        }
        let Some(segments) = self.segments(node) else {
            return;
        };
        if segments.len() == 1 && segments[0] == "Self" {
            return;
        }
        let module = self.module_path(ctx);
        let place = Place {
            module: &module,
            scope: ctx.scope,
        };
        if let Some(path) = self
            .qualify(&segments, place, self.self_type(ctx), false)
            .filter(|path| self.is_local(path))
        {
            let (name, target) = self.target(&path);
            self.sink
                .add_edge(ctx.owner, EdgeKind::UsesType, &name, target, line_at(node));
        }
    }
}

impl<'t> Visit<'t> for Extractor<'_> {
    type Ctx = Ctx;

    fn visit(&mut self, node: Node<'t>, ctx: Ctx, parent: Option<Node<'t>>) -> Next<'t, Ctx> {
        self.close_blocks(node.start_byte());
        match node.kind() {
            "use_declaration" => {
                self.use_declaration(node, ctx);
                Next::Skip
            }
            "attribute_item"
            | "inner_attribute_item"
            | "line_comment"
            | "block_comment"
            | "macro_definition" => Next::Skip,
            "macro_invocation" => {
                self.macro_calls(node, ctx);
                Next::Skip
            }
            "call_expression" => {
                self.call(node, ctx);
                Next::Children(ctx)
            }
            "type_identifier" | "scoped_type_identifier" => {
                self.type_use(node, ctx, parent);
                Next::Skip
            }
            "block" => self.block(node, ctx),
            _ if ctx.in_fn => Next::Children(ctx),
            "mod_item" => self.mod_item(node, ctx),
            "struct_item" | "union_item" => self.owned(node, ctx, SymbolKind::Struct),
            "enum_item" => self.owned(node, ctx, SymbolKind::Enum),
            "type_item" => self.owned(node, ctx, SymbolKind::Type),
            "const_item" | "static_item" => self.owned(node, ctx, SymbolKind::Const),
            "trait_item" => self.trait_item(node, ctx),
            "impl_item" => self.impl_item(node, ctx),
            "function_item" | "function_signature_item" => {
                match self.define(node, ctx, SymbolKind::Function) {
                    Some(symbol) => Next::Children(Ctx {
                        owner: symbol,
                        in_fn: true,
                        ..ctx
                    }),
                    None => Next::Skip,
                }
            }
            _ => Next::Children(ctx),
        }
    }
}

/// The token of a macro body read last, as far as it matters to a call.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Last {
    #[default]
    Other,
    Dot,
    /// A dot right after a bare `self`.
    DotOnSelf,
    Separator,
    /// An item keyword; the name next to it is declared.
    Keyword,
}

/// How the path read last began.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Head {
    #[default]
    Plain,
    /// Right after a dot: a method name.
    Method,
    /// Right after `self` and a dot.
    SelfMethod,
}

/// Whether the tokens of a macro body are a pattern; patterns hold no calls.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Stage {
    #[default]
    Code,
    /// The first argument of `matches!` and its kin.
    Subject,
    /// The pattern of `matches!` and its kin, up to a guard or the next argument.
    Pattern,
}

impl Stage {
    /// The stage a token of kind `kind` starts, if it changes it.
    fn after(stage: Self, kind: &str) -> Option<Self> {
        match stage {
            Self::Code => None,
            Self::Subject => (kind == ",").then_some(Self::Pattern),
            Self::Pattern if matches!(kind, "," | "if") => Some(Self::Code),
            Self::Pattern => Some(Self::Pattern),
        }
    }
}

/// What was read just before a token.
#[derive(Clone, Copy)]
struct Before {
    last: Last,
    attribute: u8,
    matching: bool,
}

/// Macros whose second argument is a pattern.
const PATTERN_MACROS: [&str; 3] = ["matches", "assert_matches", "debug_assert_matches"];

/// What the tokens of a macro body read so far say about a call.
#[derive(Default)]
struct Reading<'t> {
    stage: Stage,
    /// The `!` read last follows the name of a macro with a pattern.
    matching: bool,
    /// The names of the path read last, outermost first.
    path: Vec<Node<'t>>,
    last: Last,
    head: Head,
    /// The path names something declared or interpolated, not called.
    declares: bool,
    /// Depth of the generic arguments after `::<`.
    generics: usize,
    /// How much of `#` and `!` an attribute has shown: 1 after `#`, 2 after `#!`.
    attribute: u8,
    /// The body of a `macro_rules!` definition comes next; no edges come from it.
    definition: bool,
}

impl Extractor<'_> {
    /// The calls in a macro body; its tokens show a name followed by parentheses.
    fn macro_calls(&mut self, invocation: Node<'_>, ctx: Ctx) {
        let Some(body) = children(invocation)
            .into_iter()
            .find(|child| child.kind() == "token_tree")
        else {
            return;
        };
        let stage = match invocation
            .child_by_field_name("macro")
            .and_then(|name| self.segments(name))
            .and_then(|mut segments| segments.pop())
        {
            Some(name) if PATTERN_MACROS.contains(&name.as_str()) => Stage::Subject,
            _ => Stage::Code,
        };
        // a stack of open token trees: the tokens, how many were read and what they said
        let first = Reading {
            stage,
            ..Reading::default()
        };
        let mut open = vec![(children(body), 0_usize, first)];
        let mut handled = 0_usize;
        while let Some((tokens, read, reading)) = open.last_mut() {
            let Some(&token) = tokens.get(*read) else {
                open.pop();
                continue;
            };
            let following = tokens.get(*read + 1).copied();
            *read += 1;
            handled += 1;
            if handled.is_multiple_of(CLOCK_EVERY) && Instant::now() >= self.deadline {
                self.timed_out = true;
                return;
            }
            if let Some((inner, stage)) = self.read_token(token, following, reading, ctx) {
                let inside = Reading {
                    stage,
                    ..Reading::default()
                };
                open.push((children(inner), 0, inside));
            }
        }
    }

    /// Takes one token of a macro body in; gives the token tree to read next and its stage.
    fn read_token<'t>(
        &mut self,
        token: Node<'t>,
        following: Option<Node<'t>>,
        reading: &mut Reading<'t>,
        ctx: Ctx,
    ) -> Option<(Node<'t>, Stage)> {
        let kind = token.kind();
        if reading.generics > 0 {
            reading.generics = match kind {
                "<" => reading.generics + 1,
                "<<" => reading.generics + 2,
                ">" => reading.generics - 1,
                ">>" => reading.generics.saturating_sub(2),
                _ => reading.generics,
            };
            return None;
        }
        if let Some(stage) = Stage::after(reading.stage, kind) {
            // a pattern holds no calls, and neither does a group inside it
            *reading = Reading {
                stage,
                ..Reading::default()
            };
            return None;
        }
        let before = Before {
            last: std::mem::take(&mut reading.last),
            attribute: std::mem::take(&mut reading.attribute),
            matching: std::mem::take(&mut reading.matching),
        };
        let (last, attribute) = (before.last, before.attribute);
        if !matches!(kind, "identifier" | "!" | "token_tree") {
            reading.definition = false;
        }
        match kind {
            "identifier" | "self" | "super" | "crate" | "primitive_type" => {
                reading.definition |= self.text(token) == "macro_rules";
                if last == Last::Separator && !reading.path.is_empty() {
                    reading.path.push(token);
                } else {
                    reading.path.clear();
                    reading.path.push(token);
                    reading.head = match last {
                        Last::Dot => Head::Method,
                        Last::DotOnSelf => Head::SelfMethod,
                        _ => Head::Plain,
                    };
                    // `#name` in a quote is a value to put in
                    reading.declares = last == Last::Keyword || attribute == 1;
                }
            }
            "::" if !reading.path.is_empty() => reading.last = Last::Separator,
            "<" if last == Last::Separator => reading.generics = 1,
            "." => {
                let on_self = reading.path.len() == 1
                    && reading.path[0].kind() == "self"
                    && reading.head == Head::Plain;
                reading.last = if on_self { Last::DotOnSelf } else { Last::Dot };
                reading.path.clear();
            }
            "!" => {
                reading.matching = attribute == 0
                    && reading
                        .path
                        .last()
                        .is_some_and(|name| PATTERN_MACROS.contains(&self.text(*name)));
                reading.path.clear();
                if attribute == 1 {
                    reading.attribute = 2;
                }
            }
            "#" => {
                reading.path.clear();
                reading.attribute = 1;
            }
            "token_tree" => return self.read_group(token, following, reading, before, ctx),
            _ => {
                reading.path.clear();
                if matches!(kind, "fn" | "struct" | "enum" | "trait" | "type" | "mod") {
                    reading.last = Last::Keyword;
                }
            }
        }
        None
    }

    /// Takes a group of a macro body in; the group to read next and its stage, if it holds calls.
    fn read_group<'t>(
        &mut self,
        group: Node<'t>,
        following: Option<Node<'t>>,
        reading: &mut Reading<'t>,
        before: Before,
        ctx: Ctx,
    ) -> Option<(Node<'t>, Stage)> {
        let opens = group.child(0).map_or("", |opening| opening.kind());
        let path = std::mem::take(&mut reading.path);
        let definition = std::mem::take(&mut reading.definition);
        let declares = std::mem::take(&mut reading.declares);
        let named = !path.is_empty() && before.last != Last::Separator && !declares;
        // `Name(x) =>`, `Name(x) =`, `Name(x) |` and `(a, b) =>` are patterns
        let capitalized = path
            .last()
            .is_some_and(|last| self.text(*last).starts_with(char::is_uppercase));
        let pattern = following.is_some_and(|next| match next.kind() {
            "=>" => path.is_empty() || capitalized,
            "=" | "|" | "if" => capitalized,
            _ => false,
        });
        if pattern {
            return None;
        }
        if opens == "(" && named && !definition {
            self.macro_call(&path, reading.head, ctx);
        }
        let skipped = definition || (before.attribute > 0 && opens == "[");
        let inside = if before.matching {
            Stage::Subject
        } else {
            Stage::Code
        };
        (!skipped).then_some((group, inside))
    }

    /// A call found among the tokens of a macro body, by the rules of a call in code.
    fn macro_call(&mut self, path: &[Node<'_>], head: Head, ctx: Ctx) {
        let Some(first) = path.first() else {
            return;
        };
        let line = line_at(*first);
        if head != Head::Plain {
            if let [name] = path {
                self.method_call(self.text(*name), head == Head::SelfMethod, ctx, line);
            }
            return;
        }
        let segments: Vec<String> = path
            .iter()
            .map(|name| self.text(*name).to_owned())
            .collect();
        self.path_call(&segments, ctx, line);
    }

    /// A block that imports names with `use` gets a scope of its own.
    fn block<'t>(&mut self, node: Node<'t>, ctx: Ctx) -> Next<'t, Ctx> {
        let uses: Vec<Node<'t>> = children(node)
            .into_iter()
            .filter(|child| child.kind() == "use_declaration")
            .collect();
        if uses.is_empty() {
            return Next::Children(ctx);
        }
        let module = self.module_path(ctx);
        let place = Place {
            module: &module,
            scope: ctx.scope,
        };
        let (bindings, glob) = self.block_bindings(&uses, place);
        let parent = ctx.scope;
        let depth = parent.map_or(0, |parent| self.scopes[parent].depth + 1);
        if let Some(parent) = parent.filter(|_| depth >= SCOPE_DEPTH_MAX) {
            let shared = &mut self.scopes[parent];
            let mut previous = Vec::with_capacity(bindings.len());
            for (name, path) in bindings {
                let before = shared.bindings.insert(name.clone(), path);
                previous.push((name, before));
            }
            let was_globbed = shared.glob;
            shared.glob |= glob;
            self.undo.push(Undo {
                end: node.end_byte(),
                scope: parent,
                previous,
                glob: was_globbed,
            });
            return Next::Children(ctx);
        }
        self.scopes.push(Scope {
            parent,
            depth,
            bindings,
            glob,
        });
        Next::Children(Ctx {
            scope: Some(self.scopes.len() - 1),
            ..ctx
        })
    }

    /// The names the `use` declarations of one block bring in, and whether one is a glob.
    fn block_bindings(
        &self,
        declarations: &[Node<'_>],
        place: Place<'_>,
    ) -> (HashMap<String, String>, bool) {
        let mut items = Vec::new();
        let mut glob = false;
        for declaration in declarations {
            for item in self.use_items(*declaration) {
                if item.glob {
                    glob = true;
                } else {
                    items.push(item);
                }
            }
        }
        // a path may start at a name another `use` brought in, so look again until nothing moves
        let mut bindings = self.resolve_items(&items, place, None);
        for _ in 0..items.len().min(USE_DEPTH_MAX) {
            let next = self.resolve_items(&items, place, Some(&bindings));
            if next == bindings {
                break;
            }
            bindings = next;
        }
        (bindings, glob)
    }

    /// The names the items of a block bring in, seen from a place and from names found so far.
    fn resolve_items(
        &self,
        items: &[UseItem],
        place: Place<'_>,
        found: Option<&HashMap<String, String>>,
    ) -> HashMap<String, String> {
        let mut bindings = HashMap::new();
        for item in items {
            let Some(local) = local_name(item) else {
                continue;
            };
            if let Some(path) = self.expand(&item.path, place, found, Some(&local)) {
                bindings.insert(local, path);
            }
        }
        bindings
    }

    /// Takes back what blocks past the scope limit put into a shared scope, once they ended.
    fn close_blocks(&mut self, at: usize) {
        while self.undo.last().is_some_and(|open| open.end <= at) {
            let Some(open) = self.undo.pop() else {
                break;
            };
            let scope = &mut self.scopes[open.scope];
            for (name, before) in open.previous.into_iter().rev() {
                match before {
                    Some(path) => scope.bindings.insert(name, path),
                    None => scope.bindings.remove(&name),
                };
            }
            scope.glob = open.glob;
        }
    }

    /// A definition whose references belong to it.
    fn owned<'t>(&mut self, node: Node<'t>, ctx: Ctx, kind: SymbolKind) -> Next<'t, Ctx> {
        match self.define(node, ctx, kind) {
            Some(symbol) => Next::Children(Ctx {
                owner: symbol,
                ..ctx
            }),
            None => Next::Skip,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tree_sitter::Parser;

    use super::*;

    #[test]
    fn a_macro_body_read_past_the_deadline_gives_the_file_up() {
        let calls = "a(), ".repeat(2 * CLOCK_EVERY);
        let code = format!("fn f() {{ m!({calls}); }}\n");
        let mut parser = Parser::new();
        parser
            .set_language(&tree_sitter_rust::LANGUAGE.into())
            .unwrap();
        let tree = parser.parse(&code, None).unwrap();
        let workspace = CodeWorkspace::default();
        let far = Instant::now() + Duration::from_secs(600);
        assert!(extract(&code, &tree, "a.rs", &[], &workspace, far).is_some());
        assert!(extract(&code, &tree, "a.rs", &[], &workspace, Instant::now()).is_none());
    }
}
