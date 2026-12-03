//! Definitions and references of TypeScript and JavaScript files, JSX and TSX included.

use std::collections::{HashMap, HashSet};

use nullradix_domain::{EdgeKind, ParsedFile, SymbolKind, script_import, script_module};
use tree_sitter::{Node, Tree};

use std::time::Instant;

use crate::common::{NewSymbol, Next, Sink, Visit, line_at, walk};

/// What an import binds a local name to.
enum Imported {
    Named(String),
    Default,
    Namespace,
}

struct Binding {
    /// The module a relative specifier names, or the specifier of a package.
    module: String,
    local: bool,
    imported: Imported,
}

#[derive(Clone, Copy)]
struct Ctx {
    /// The symbol references are attributed to.
    owner: usize,
    /// The module, namespace, class or interface new definitions hang below.
    scope: usize,
    /// The class `this` stands for, as an index into the classes of the file.
    class: Option<usize>,
    /// Inside a function body or an initializer, whose declarations are not mapped.
    in_fn: bool,
}

/// One name an import statement brings in.
struct ImportItem {
    local: Option<String>,
    imported: Imported,
    specifier: String,
    line: u32,
}

struct Extractor<'s> {
    sink: Sink<'s>,
    path: &'s str,
    module: String,
    bindings: HashMap<String, Binding>,
    declared: HashSet<String>,
    classes: Vec<String>,
}

pub(crate) fn extract(
    source: &str,
    tree: &Tree,
    path: &str,
    deadline: Instant,
) -> Option<ParsedFile> {
    let module = script_module(path);
    let name = module.rsplit('/').next().unwrap_or(&module).to_owned();
    let mut extractor = Extractor {
        sink: Sink::new(source),
        path,
        module: module.clone(),
        bindings: HashMap::new(),
        declared: HashSet::new(),
        classes: Vec::new(),
    };
    let root = tree.root_node();
    let Some(file_module) = extractor.sink.add_symbol(NewSymbol {
        kind: SymbolKind::Module,
        name: &name,
        qualified: module,
        parent: None,
        node: root,
        header_end: Some(root.start_byte()),
        doc: String::new(),
    }) else {
        return Some(extractor.sink.finish());
    };
    extractor.scan(root);
    let ctx = Ctx {
        owner: file_module,
        scope: file_module,
        class: None,
        in_fn: false,
    };
    if !walk(&mut extractor, root, ctx, deadline) {
        return None;
    }
    Some(extractor.sink.finish())
}

/// The text of a string literal without its quotes.
fn unquoted(text: &str) -> &str {
    text.trim_matches(['"', '\'', '`'])
}

impl<'s> Extractor<'s> {
    fn text(&self, node: Node<'_>) -> &'s str {
        self.sink.text(node)
    }

    fn string_value(&self, node: Node<'_>) -> Option<&'s str> {
        (node.kind() == "string").then(|| unquoted(self.text(node)))
    }

    /// The names declared at the top of the file and the bindings its imports make.
    fn scan(&mut self, root: Node<'_>) {
        let mut cursor = root.walk();
        let statements: Vec<Node<'_>> = root.children(&mut cursor).collect();
        for statement in statements {
            let declaration = if statement.kind() == "export_statement" {
                statement.child_by_field_name("declaration")
            } else {
                Some(statement)
            };
            if statement.kind() == "import_statement" {
                for item in self.import_items(statement) {
                    let Some(local) = item.local else {
                        continue;
                    };
                    let (module, local_file) = self.module_of(&item.specifier);
                    self.bindings.insert(
                        local,
                        Binding {
                            module,
                            local: local_file,
                            imported: item.imported,
                        },
                    );
                }
                continue;
            }
            let Some(declaration) = declaration else {
                continue;
            };
            self.declare(declaration);
        }
    }

    fn declare(&mut self, declaration: Node<'_>) {
        match declaration.kind() {
            "class_declaration"
            | "abstract_class_declaration"
            | "function_declaration"
            | "generator_function_declaration"
            | "interface_declaration"
            | "type_alias_declaration"
            | "enum_declaration"
            | "internal_module"
            | "module" => {
                if let Some(name) = declaration.child_by_field_name("name") {
                    self.declared.insert(self.text(name).to_owned());
                }
            }
            "lexical_declaration" | "variable_declaration" => {
                let mut cursor = declaration.walk();
                for child in declaration.named_children(&mut cursor) {
                    if let Some(name) = child
                        .child_by_field_name("name")
                        .filter(|name| name.kind() == "identifier")
                    {
                        self.declared.insert(self.text(name).to_owned());
                    }
                }
            }
            "ambient_declaration" | "expression_statement" => {
                let mut cursor = declaration.walk();
                let inner: Vec<Node<'_>> = declaration.named_children(&mut cursor).collect();
                for child in inner {
                    self.declare(child);
                }
            }
            _ => {}
        }
    }

    /// The module a specifier leads to, and whether it is a file of the repository.
    fn module_of(&self, specifier: &str) -> (String, bool) {
        match script_import(self.path, specifier) {
            Some(module) => (module, true),
            None => (specifier.to_owned(), false),
        }
    }

    /// The names an `import` statement brings in.
    fn import_items(&self, statement: Node<'_>) -> Vec<ImportItem> {
        let Some(specifier) = statement
            .child_by_field_name("source")
            .and_then(|source| self.string_value(source))
        else {
            return Vec::new();
        };
        let line = line_at(statement);
        let mut items = Vec::new();
        let mut cursor = statement.walk();
        let clauses: Vec<Node<'_>> = statement
            .named_children(&mut cursor)
            .filter(|child| child.kind() == "import_clause")
            .collect();
        if clauses.is_empty() {
            items.push(ImportItem {
                local: None,
                imported: Imported::Namespace,
                specifier: specifier.to_owned(),
                line,
            });
        }
        for clause in clauses {
            let mut inner = clause.walk();
            for child in clause.named_children(&mut inner) {
                match child.kind() {
                    "identifier" => items.push(ImportItem {
                        local: Some(self.text(child).to_owned()),
                        imported: Imported::Default,
                        specifier: specifier.to_owned(),
                        line,
                    }),
                    "namespace_import" => {
                        let mut names = child.walk();
                        let local = child
                            .named_children(&mut names)
                            .find(|name| name.kind() == "identifier")
                            .map(|name| self.text(name).to_owned());
                        items.push(ImportItem {
                            local,
                            imported: Imported::Namespace,
                            specifier: specifier.to_owned(),
                            line,
                        });
                    }
                    "named_imports" => {
                        let mut specifiers = child.walk();
                        for named in child.named_children(&mut specifiers) {
                            let Some(name) = named.child_by_field_name("name") else {
                                continue;
                            };
                            let imported = self.text(name).to_owned();
                            let local = named.child_by_field_name("alias").map_or_else(
                                || imported.clone(),
                                |alias| self.text(alias).to_owned(),
                            );
                            items.push(ImportItem {
                                local: Some(local),
                                imported: Imported::Named(imported),
                                specifier: specifier.to_owned(),
                                line,
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
        items
    }

    /// The name and path of a reference to something the import brings in.
    fn imported_target(local: &str, binding: &Binding) -> (String, Option<String>) {
        let path = match &binding.imported {
            Imported::Named(name) => format!("{}::{name}", binding.module),
            Imported::Default if binding.local => format!("{}::{local}", binding.module),
            Imported::Default | Imported::Namespace => binding.module.clone(),
        };
        if binding.local {
            (
                path.rsplit("::").next().unwrap_or(&path).to_owned(),
                Some(path),
            )
        } else {
            (path, None)
        }
    }

    /// What a plain name leads to: an import, a declaration of the file, or nothing known.
    fn name_target(&self, name: &str) -> Option<(String, Option<String>)> {
        if let Some(binding) = self.bindings.get(name) {
            return Some(Self::imported_target(name, binding));
        }
        self.declared
            .contains(name)
            .then(|| (name.to_owned(), Some(format!("{}::{name}", self.module))))
    }

    /// What `object.property` leads to.
    fn member_target(
        &self,
        object: Node<'_>,
        property: &str,
        ctx: Ctx,
    ) -> (String, Option<String>) {
        match object.kind() {
            "this" => {
                let path = ctx
                    .class
                    .map(|class| format!("{}::{property}", self.classes[class]));
                (property.to_owned(), path)
            }
            "identifier" => {
                let local = self.text(object);
                if let Some(binding) = self.bindings.get(local) {
                    let (base_name, base_path) = Self::imported_target(local, binding);
                    return match base_path {
                        Some(base) => (property.to_owned(), Some(format!("{base}::{property}"))),
                        None => (format!("{base_name}::{property}"), None),
                    };
                }
                if self.declared.contains(local) {
                    let path = format!("{}::{local}::{property}", self.module);
                    return (property.to_owned(), Some(path));
                }
                (property.to_owned(), None)
            }
            _ => (property.to_owned(), None),
        }
    }

    /// What an expression or type node names, when it names something known.
    fn expression_target(&self, node: Node<'_>, ctx: Ctx) -> Option<(String, Option<String>)> {
        match node.kind() {
            "identifier" | "type_identifier" => self.name_target(self.text(node)),
            "member_expression" => {
                let property = self.text(node.child_by_field_name("property")?);
                Some(self.member_target(node.child_by_field_name("object")?, property, ctx))
            }
            "nested_type_identifier" => {
                let name = self.text(node.child_by_field_name("name")?);
                Some(self.member_target(node.child_by_field_name("module")?, name, ctx))
            }
            "generic_type" => self.expression_target(node.child_by_field_name("name")?, ctx),
            "call_expression" => self.expression_target(node.child_by_field_name("function")?, ctx),
            _ => None,
        }
    }

    fn doc_of(&self, node: Node<'_>) -> String {
        let outer = node
            .parent()
            .filter(|parent| parent.kind() == "export_statement")
            .unwrap_or(node);
        let Some(comment) = outer
            .prev_sibling()
            .filter(|comment| comment.kind() == "comment")
        else {
            return String::new();
        };
        let Some(body) = self.text(comment).strip_prefix("/**") else {
            return String::new();
        };
        body.trim_end_matches("*/")
            .lines()
            .map(|line| line.trim().trim_start_matches('*').trim())
            .find(|line| !line.is_empty())
            .unwrap_or("")
            .to_owned()
    }

    fn define(
        &mut self,
        node: Node<'_>,
        name: &str,
        ctx: Ctx,
        kind: SymbolKind,
        header_end: Option<usize>,
    ) -> Option<usize> {
        let qualified = format!("{}::{name}", self.sink.qualified(ctx.scope));
        let doc = self.doc_of(node);
        self.sink.add_symbol(NewSymbol {
            kind,
            name,
            qualified,
            parent: Some(ctx.scope),
            node,
            header_end,
            doc,
        })
    }

    fn import_edges(&mut self, statement: Node<'_>, ctx: Ctx) {
        for item in self.import_items(statement) {
            let (module, local) = self.module_of(&item.specifier);
            let (name, path) = match (&item.imported, local) {
                (Imported::Named(name), true) => (name.clone(), Some(format!("{module}::{name}"))),
                (Imported::Named(name), false) => (format!("{module}::{name}"), None),
                (Imported::Default, true) => {
                    let local_name = item.local.clone().unwrap_or_default();
                    (local_name.clone(), Some(format!("{module}::{local_name}")))
                }
                (Imported::Namespace, true) => (
                    module.rsplit('/').next().unwrap_or(&module).to_owned(),
                    Some(module),
                ),
                (Imported::Default | Imported::Namespace, false) => (module, None),
            };
            self.sink
                .add_edge(ctx.owner, EdgeKind::Imports, &name, path, item.line);
        }
    }

    /// `export ... from` and `require` and `import()` name modules too.
    fn module_edge(&mut self, specifier: &str, imported: Option<&str>, ctx: Ctx, line: u32) {
        let (module, local) = self.module_of(specifier);
        let (name, path) = match (imported, local) {
            (Some(item), true) => (item.to_owned(), Some(format!("{module}::{item}"))),
            (Some(item), false) => (format!("{module}::{item}"), None),
            (None, true) => (
                module.rsplit('/').next().unwrap_or(&module).to_owned(),
                Some(module),
            ),
            (None, false) => (module, None),
        };
        self.sink
            .add_edge(ctx.owner, EdgeKind::Imports, &name, path, line);
    }

    fn re_export(&mut self, statement: Node<'_>, ctx: Ctx) {
        let Some(specifier) = statement
            .child_by_field_name("source")
            .and_then(|source| self.string_value(source))
        else {
            return;
        };
        let line = line_at(statement);
        let mut cursor = statement.walk();
        let clauses: Vec<Node<'_>> = statement
            .named_children(&mut cursor)
            .filter(|child| child.kind() == "export_clause")
            .collect();
        if clauses.is_empty() {
            self.module_edge(specifier, None, ctx, line);
        }
        for clause in clauses {
            let mut inner = clause.walk();
            for named in clause.named_children(&mut inner) {
                if let Some(name) = named.child_by_field_name("name") {
                    self.module_edge(specifier, Some(self.text(name)), ctx, line);
                }
            }
        }
    }

    /// A call, a construction or an element: a reference to what it names.
    fn mention(&mut self, node: Node<'_>, target: Node<'_>, ctx: Ctx) {
        let line = line_at(node);
        match target.kind() {
            "identifier" => {
                if let Some((name, path)) = self.name_target(self.text(target)) {
                    self.sink
                        .add_edge(ctx.owner, EdgeKind::Calls, &name, path, line);
                }
            }
            "member_expression" | "jsx_namespace_name" => {
                let (Some(object), Some(property)) = (
                    target.child_by_field_name("object"),
                    target.child_by_field_name("property"),
                ) else {
                    return;
                };
                let (name, path) = self.member_target(object, self.text(property), ctx);
                self.sink
                    .add_edge(ctx.owner, EdgeKind::Calls, &name, path, line);
            }
            _ => {}
        }
    }

    fn call(&mut self, node: Node<'_>, ctx: Ctx) {
        let Some(function) = node.child_by_field_name("function") else {
            return;
        };
        let first_string = node
            .child_by_field_name("arguments")
            .and_then(|arguments| arguments.named_child(0))
            .and_then(|argument| self.string_value(argument));
        let loads = match function.kind() {
            "import" => true,
            "identifier" => {
                self.text(function) == "require" && !self.bindings.contains_key("require")
            }
            _ => false,
        };
        if loads {
            if let Some(specifier) = first_string {
                self.module_edge(specifier, None, ctx, line_at(node));
            }
            return;
        }
        self.mention(node, function, ctx);
    }

    fn element(&mut self, node: Node<'_>, ctx: Ctx) {
        let Some(name) = node.child_by_field_name("name") else {
            return;
        };
        let capitalized = match name.kind() {
            "identifier" => self.text(name).starts_with(char::is_uppercase),
            "member_expression" => true,
            _ => false,
        };
        if capitalized {
            self.mention(node, name, ctx);
        }
    }

    fn heritage(&mut self, class: Node<'_>, symbol: usize, ctx: Ctx) {
        let mut cursor = class.walk();
        let heritage: Vec<Node<'_>> = class
            .named_children(&mut cursor)
            .filter(|child| child.kind() == "class_heritage")
            .collect();
        for clause in heritage {
            let mut inner = clause.walk();
            let parts: Vec<Node<'_>> = clause.named_children(&mut inner).collect();
            for part in parts {
                match part.kind() {
                    "extends_clause" => {
                        if let Some(value) = part.child_by_field_name("value") {
                            self.related(value, symbol, ctx, EdgeKind::Extends);
                        }
                    }
                    "implements_clause" => {
                        let mut types = part.walk();
                        let named: Vec<Node<'_>> = part.named_children(&mut types).collect();
                        for named_type in named {
                            self.related(named_type, symbol, ctx, EdgeKind::Implements);
                        }
                    }
                    _ => self.related(part, symbol, ctx, EdgeKind::Extends),
                }
            }
        }
    }

    /// An edge from a class or interface to what it extends or implements.
    fn related(&mut self, node: Node<'_>, from: usize, ctx: Ctx, kind: EdgeKind) {
        let found = self.expression_target(node, ctx).or_else(|| {
            let name = self.text(node);
            (!name.is_empty() && !name.contains(char::is_whitespace))
                .then(|| (name.to_owned(), None))
        });
        if let Some((name, path)) = found {
            self.sink.add_edge(from, kind, &name, path, line_at(node));
        }
    }

    fn type_use(&mut self, node: Node<'_>, ctx: Ctx, parent: Option<Node<'_>>) {
        if parent.is_some_and(|parent| {
            parent
                .child_by_field_name("name")
                .is_some_and(|name| name.id() == node.id())
        }) {
            return;
        }
        if let Some((name, Some(path))) = self.expression_target(node, ctx) {
            self.sink.add_edge(
                ctx.owner,
                EdgeKind::UsesType,
                &name,
                Some(path),
                line_at(node),
            );
        }
    }
}

fn is_function_value(node: Node<'_>) -> bool {
    matches!(
        node.kind(),
        "arrow_function" | "function_expression" | "function" | "generator_function"
    )
}

impl Extractor<'_> {
    fn class_item<'t>(&mut self, node: Node<'t>, ctx: Ctx) -> Next<'t, Ctx> {
        let Some(name) = node.child_by_field_name("name") else {
            return Next::Children(ctx);
        };
        let header = node
            .child_by_field_name("body")
            .map(|body| body.start_byte());
        let Some(symbol) = self.define(node, self.text(name), ctx, SymbolKind::Class, header)
        else {
            return Next::Skip;
        };
        self.heritage(node, symbol, ctx);
        self.classes.push(self.sink.qualified(symbol).to_owned());
        let inner = Ctx {
            owner: symbol,
            scope: symbol,
            class: Some(self.classes.len() - 1),
            in_fn: false,
        };
        Next::Nodes(
            Self::children_except(node, "class_heritage")
                .into_iter()
                .map(|child| (child, inner))
                .collect(),
        )
    }

    fn children_except<'t>(node: Node<'t>, kind: &str) -> Vec<Node<'t>> {
        let mut cursor = node.walk();
        node.children(&mut cursor)
            .filter(|child| child.kind() != kind)
            .collect()
    }

    fn interface_item<'t>(&mut self, node: Node<'t>, ctx: Ctx) -> Next<'t, Ctx> {
        let Some(name) = node.child_by_field_name("name") else {
            return Next::Children(ctx);
        };
        let header = node
            .child_by_field_name("body")
            .map(|body| body.start_byte());
        let Some(symbol) = self.define(node, self.text(name), ctx, SymbolKind::Interface, header)
        else {
            return Next::Skip;
        };
        let mut cursor = node.walk();
        let clauses: Vec<Node<'t>> = node
            .named_children(&mut cursor)
            .filter(|child| child.kind() == "extends_type_clause")
            .collect();
        for clause in &clauses {
            let mut inner = clause.walk();
            let types: Vec<Node<'_>> = clause.named_children(&mut inner).collect();
            for named_type in types {
                self.related(named_type, symbol, ctx, EdgeKind::Extends);
            }
        }
        let inner = Ctx {
            owner: symbol,
            scope: symbol,
            class: None,
            in_fn: false,
        };
        Next::Nodes(
            Self::children_except(node, "extends_type_clause")
                .into_iter()
                .map(|child| (child, inner))
                .collect(),
        )
    }

    /// A member that has a body: a method, or a field holding a function.
    fn member<'t>(&mut self, node: Node<'t>, ctx: Ctx, needs_function: bool) -> Next<'t, Ctx> {
        if ctx.in_fn {
            return Next::Children(ctx);
        }
        let Some(name) = node.child_by_field_name("name") else {
            return Next::Children(ctx);
        };
        let value = node.child_by_field_name("value");
        if needs_function && !value.is_some_and(is_function_value) {
            return Next::Children(ctx);
        }
        let header = node
            .child_by_field_name("body")
            .or_else(|| value.and_then(|value| value.child_by_field_name("body")))
            .map(|body| body.start_byte());
        match self.define(node, self.text(name), ctx, SymbolKind::Method, header) {
            Some(symbol) => Next::Children(Ctx {
                owner: symbol,
                in_fn: true,
                ..ctx
            }),
            None => Next::Skip,
        }
    }

    fn variables<'t>(&mut self, node: Node<'t>, ctx: Ctx) -> Next<'t, Ctx> {
        if ctx.in_fn {
            return Next::Children(ctx);
        }
        let exported = node
            .parent()
            .is_some_and(|parent| parent.kind() == "export_statement");
        let mut cursor = node.walk();
        let declarators: Vec<Node<'t>> = node
            .named_children(&mut cursor)
            .filter(|child| child.kind() == "variable_declarator")
            .collect();
        let mut nodes = Vec::new();
        for declarator in declarators {
            let name = declarator
                .child_by_field_name("name")
                .filter(|name| name.kind() == "identifier");
            let value = declarator.child_by_field_name("value");
            let kind = match (name, value) {
                (Some(_), Some(value)) if is_function_value(value) => Some(SymbolKind::Function),
                (Some(_), _) if exported => Some(SymbolKind::Const),
                _ => None,
            };
            let header = value
                .and_then(|value| value.child_by_field_name("body").or(Some(value)))
                .map(|body| body.start_byte());
            let symbol = match (name, kind) {
                (Some(name), Some(kind)) => {
                    self.define(declarator, self.text(name), ctx, kind, header)
                }
                _ => None,
            };
            let inner = match symbol {
                Some(symbol) => Ctx {
                    owner: symbol,
                    in_fn: true,
                    ..ctx
                },
                None => ctx,
            };
            let mut parts = declarator.walk();
            nodes.extend(
                declarator
                    .children(&mut parts)
                    .filter(|part| Some(part.id()) != name.map(|name| name.id()))
                    .map(|part| (part, inner, declarator)),
            );
        }
        Next::Within(nodes)
    }

    fn named<'t>(&mut self, node: Node<'t>, ctx: Ctx, kind: SymbolKind) -> Next<'t, Ctx> {
        let Some(name) = node.child_by_field_name("name") else {
            return Next::Children(ctx);
        };
        let header = node
            .child_by_field_name("body")
            .map(|body| body.start_byte());
        match self.define(node, self.text(name), ctx, kind, header) {
            Some(symbol) => {
                let inner = match kind {
                    SymbolKind::Namespace => Ctx {
                        owner: symbol,
                        scope: symbol,
                        class: None,
                        in_fn: false,
                    },
                    SymbolKind::Function => Ctx {
                        owner: symbol,
                        in_fn: true,
                        ..ctx
                    },
                    _ => Ctx {
                        owner: symbol,
                        ..ctx
                    },
                };
                Next::Children(inner)
            }
            None => Next::Skip,
        }
    }
}

impl<'t> Visit<'t> for Extractor<'_> {
    type Ctx = Ctx;

    fn visit(&mut self, node: Node<'t>, ctx: Ctx, parent: Option<Node<'t>>) -> Next<'t, Ctx> {
        match node.kind() {
            "comment" | "string" | "template_string" | "regex" => Next::Skip,
            "import_statement" => {
                self.import_edges(node, ctx);
                Next::Skip
            }
            "export_statement" if node.child_by_field_name("source").is_some() => {
                self.re_export(node, ctx);
                Next::Skip
            }
            "call_expression" => {
                self.call(node, ctx);
                Next::Children(ctx)
            }
            "new_expression" => {
                if let Some(constructor) = node.child_by_field_name("constructor") {
                    self.mention(node, constructor, ctx);
                }
                Next::Children(ctx)
            }
            "jsx_opening_element" | "jsx_self_closing_element" => {
                self.element(node, ctx);
                Next::Children(ctx)
            }
            "type_identifier" | "nested_type_identifier" => {
                self.type_use(node, ctx, parent);
                Next::Skip
            }
            "class_declaration" | "abstract_class_declaration" if !ctx.in_fn => {
                self.class_item(node, ctx)
            }
            "interface_declaration" if !ctx.in_fn => self.interface_item(node, ctx),
            "method_definition" if ctx.class.is_some() => self.member(node, ctx, false),
            "method_signature"
                if parent.is_some_and(|parent| parent.kind() == "interface_body") =>
            {
                self.member(node, ctx, false)
            }
            "public_field_definition" | "field_definition" => self.member(node, ctx, true),
            "function_declaration" | "generator_function_declaration" if !ctx.in_fn => {
                self.named(node, ctx, SymbolKind::Function)
            }
            "type_alias_declaration" if !ctx.in_fn => self.named(node, ctx, SymbolKind::Type),
            "enum_declaration" if !ctx.in_fn => self.named(node, ctx, SymbolKind::Enum),
            "internal_module" | "module" if !ctx.in_fn => {
                self.named(node, ctx, SymbolKind::Namespace)
            }
            "lexical_declaration" | "variable_declaration" => self.variables(node, ctx),
            _ => Next::Children(ctx),
        }
    }
}
