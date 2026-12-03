//! Definitions and references of Rust files.

use std::collections::{HashMap, HashSet};

use nullradix_domain::{CodePackage, EdgeKind, ParsedFile, SymbolKind, crate_ident, rust_module};
use tree_sitter::{Node, Tree};

use std::time::Instant;

use crate::common::{CLOCK_EVERY, NewSymbol, Next, Sink, Visit, line_at, walk};

/// Segments a `use` path may have; longer ones are not followed.
const USE_DEPTH_MAX: usize = 64;
/// Names one `use` declaration may bring in.
const USE_ITEMS_MAX: usize = 10_000;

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
    deadline: Instant,
) -> Option<ParsedFile> {
    let module = rust_module(path, packages);
    let crate_name = module.crate_name.clone();
    let mut local_crates: HashSet<String> = packages
        .iter()
        .map(|package| crate_ident(&package.name))
        .collect();
    local_crates.insert(crate_name.clone());
    let mut extractor = Extractor {
        sink: Sink::new(source),
        crate_name,
        local_crates,
        bindings: HashMap::new(),
        declared: HashMap::new(),
        globs: HashSet::new(),
        containers: Vec::new(),
        types: HashMap::new(),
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
    };
    if !walk(&mut extractor, root, ctx, deadline) {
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
                "use_declaration" => {
                    let module = modules[current].clone();
                    for item in self.use_items(node) {
                        if item.glob {
                            self.globs.insert(module.clone());
                            continue;
                        }
                        let Some(path) = self.absolute(&item.path, &module) else {
                            continue;
                        };
                        let local = item.alias.clone().or_else(|| item.path.last().cloned());
                        if let Some(local) = local.filter(|local| local != "_") {
                            self.bindings
                                .entry(module.clone())
                                .or_default()
                                .insert(local, path);
                        }
                    }
                    continue;
                }
                _ => {}
            }
            let mut cursor = node.walk();
            stack.extend(node.children(&mut cursor).map(|child| (child, inner)));
        }
        true
    }

    /// The path a name of `module` was brought in as.
    fn bound(&self, module: &str, name: &str) -> Option<&String> {
        self.bindings.get(module)?.get(name)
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
            _ => join("", path),
        })
    }

    /// Where a path used in code leads, seen from `module`; none for a name nothing explains.
    fn qualify(
        &self,
        segments: &[String],
        module: &str,
        self_type: Option<&str>,
        globbed: bool,
    ) -> Option<String> {
        let first = segments.first()?;
        let rest = &segments[1..];
        match first.as_str() {
            "crate" | "self" | "super" => self.absolute(segments, module),
            "Self" => self_type.map(|own| join(own, rest)),
            _ => {
                if let Some(bound) = self.bound(module, first) {
                    return Some(join(bound, rest));
                }
                if self.declares(module, first)
                    || (globbed && self.globs.contains(module) && segments.len() == 1)
                {
                    return Some(join(module, segments));
                }
                // an unknown capitalized head is a prelude type, a lowercase one a crate
                (segments.len() > 1 && !first.starts_with(char::is_uppercase))
                    .then(|| join("", segments))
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
        let type_path = self
            .qualify(&type_segments, &module, None, false)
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
        let Some(path) = self.qualify(&segments, &module, self.self_type(ctx), true) else {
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
                let Some(segments) = self.segments(function) else {
                    return;
                };
                let module = self.module_path(ctx);
                // a capitalized name nobody declared is a variant or tuple struct of a prelude
                let unknown_constructor = segments.len() == 1
                    && segments[0].starts_with(char::is_uppercase)
                    && self.bound(&module, &segments[0]).is_none()
                    && !self.declares(&module, &segments[0]);
                if unknown_constructor {
                    return;
                }
                if let Some(path) = self.qualify(&segments, &module, self.self_type(ctx), true) {
                    let (name, target) = self.target(&path);
                    self.sink
                        .add_edge(ctx.owner, EdgeKind::Calls, &name, target, line);
                }
            }
            "field_expression" => {
                let Some(field) = function.child_by_field_name("field") else {
                    return;
                };
                let name = self.text(field);
                let on_self = function
                    .child_by_field_name("value")
                    .is_some_and(|value| value.kind() == "self");
                let path = if on_self {
                    self.self_type(ctx).map(|own| format!("{own}::{name}"))
                } else {
                    None
                };
                self.sink
                    .add_edge(ctx.owner, EdgeKind::Calls, name, path, line);
            }
            _ => {}
        }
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
        if let Some(path) = self
            .qualify(&segments, &module, self.self_type(ctx), false)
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
        match node.kind() {
            "use_declaration" => {
                self.use_declaration(node, ctx);
                Next::Skip
            }
            "attribute_item"
            | "inner_attribute_item"
            | "line_comment"
            | "block_comment"
            | "macro_invocation"
            | "macro_definition" => Next::Skip,
            "call_expression" => {
                self.call(node, ctx);
                Next::Children(ctx)
            }
            "type_identifier" | "scoped_type_identifier" => {
                self.type_use(node, ctx, parent);
                Next::Skip
            }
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

impl Extractor<'_> {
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
