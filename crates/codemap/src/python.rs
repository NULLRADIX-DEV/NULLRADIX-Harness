//! Definitions and references of Python files.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use nullradix_domain::{
    EdgeKind, PATH_CHAIN_LINKS_MAX, ParsedFile, PythonRoots, SymbolKind, python_absolute,
    python_import, python_module,
};
use tree_sitter::{Node, Tree};

use crate::common::{
    CLOCK_EVERY, ImportTarget, NewSymbol, Next, Sink, Visit, alternatives, chain_path, children,
    line_at, named_children, walk,
};

/// What an import binds a local name to.
enum Imported {
    /// An item of a module: a class, a function or a submodule.
    Named(String),
    /// A module, or the top-level package of a dotted `import`.
    Module,
}

struct Binding {
    module: String,
    local: bool,
    imported: Imported,
    /// The modules the dotted `import`s of a name that is no root wrote in full, by that text.
    spelled: HashMap<String, String>,
    /// Whether the import wrote the bound name and nothing below it.
    plain: bool,
}

impl Binding {
    /// Whether the name stands for the first name of such `import`s.
    fn is_spelled(&self) -> bool {
        self.local && matches!(self.imported, Imported::Module) && !self.spelled.is_empty()
    }
}

/// One name an import statement brings in, or a whole module for `import *`.
struct ImportItem {
    bound: Option<(String, Binding)>,
    module: String,
    item: Option<String>,
    local: bool,
    line: u32,
}

#[derive(Clone, Copy)]
struct Ctx {
    /// The symbol references are attributed to.
    owner: usize,
    /// The module or class new definitions hang below.
    scope: usize,
    /// The class `self` stands for, as an index into the classes of the file.
    class: Option<usize>,
    /// Inside a function body, whose definitions are not mapped.
    in_fn: bool,
}

struct Extractor<'s> {
    sink: Sink<'s>,
    path: &'s str,
    roots: &'s PythonRoots,
    module: String,
    bindings: HashMap<String, Binding>,
    declared: HashSet<String>,
    classes: Vec<String>,
}

pub(crate) fn extract(
    source: &str,
    tree: &Tree,
    path: &str,
    roots: &PythonRoots,
    deadline: Instant,
) -> Option<ParsedFile> {
    let module = python_module(path, roots);
    let name = module.rsplit('.').next().unwrap_or(&module).to_owned();
    let mut extractor = Extractor {
        sink: Sink::new(source),
        path,
        roots,
        module: module.clone(),
        bindings: HashMap::new(),
        declared: HashSet::new(),
        classes: Vec::new(),
    };
    let root = tree.root_node();
    let doc = extractor.docstring(root);
    let Some(file_module) = extractor.sink.add_symbol(NewSymbol {
        kind: SymbolKind::Module,
        name: &name,
        qualified: module,
        parent: None,
        node: root,
        header_end: Some(root.start_byte()),
        doc,
    }) else {
        return Some(extractor.sink.finish());
    };
    if !extractor.scan(root, deadline) {
        return None;
    }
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

/// Classes of the language that are no reference to a class of the repository.
const BUILTIN_CLASSES: [&str; 31] = [
    "BaseException",
    "Exception",
    "ArithmeticError",
    "AssertionError",
    "AttributeError",
    "EOFError",
    "ImportError",
    "IndexError",
    "KeyError",
    "LookupError",
    "MemoryError",
    "NameError",
    "NotImplementedError",
    "OSError",
    "OverflowError",
    "RecursionError",
    "RuntimeError",
    "StopIteration",
    "SyntaxError",
    "SystemError",
    "TimeoutError",
    "TypeError",
    "UnicodeError",
    "ValueError",
    "ZeroDivisionError",
    "Warning",
    "UserWarning",
    "DeprecationWarning",
    "RuntimeWarning",
    "FileNotFoundError",
    "PermissionError",
];

/// Calls that make a type variable instead of a value.
const TYPE_VARIABLES: [&str; 3] = ["TypeVar", "ParamSpec", "TypeVarTuple"];

/// Whether a name is written like a constant: capitals, digits and underscores.
fn is_constant_name(name: &str) -> bool {
    name.starts_with(|first: char| first.is_ascii_uppercase())
        && name.chars().all(|character| {
            character.is_ascii_uppercase() || character.is_ascii_digit() || character == '_'
        })
}

/// Where a signature ends: at the colon in front of the body.
fn header_end(node: Node<'_>) -> Option<usize> {
    children(node)
        .into_iter()
        .find(|child| child.kind() == ":")
        .map(|colon| colon.start_byte())
}

/// Names written after a path, each behind `::`.
fn path_suffix(parts: &[&str]) -> String {
    parts.iter().fold(String::new(), |mut text, part| {
        text.push_str("::");
        text.push_str(part);
        text
    })
}

/// `name` reached through `rest` below `root`, the name an import bound.
fn member_of_import(
    binding: &Binding,
    root: &str,
    rest: &[&str],
    name: &str,
) -> (String, Option<String>) {
    // a chain too long for a path names none, and nothing below is built from it
    if binding.local && rest.len() > PATH_CHAIN_LINKS_MAX {
        return (name.to_owned(), None);
    }
    if !binding.spelled.is_empty() {
        let chain: Vec<&str> = std::iter::once(root).chain(rest.iter().copied()).collect();
        let text = chain.join(".");
        // the longest written module that starts the chain; what follows is a chain below it
        let mut end = text.len();
        for length in (1..=chain.len()).rev() {
            if let Some(module) = binding.spelled.get(&text[..end]) {
                return (name.to_owned(), chain_path(module, &chain[length..], name));
            }
            end -= chain[length - 1].len() + usize::from(length > 1);
        }
        return (name.to_owned(), None);
    }
    let inner = path_suffix(rest);
    match (&binding.imported, binding.local) {
        (Imported::Module, true) => (
            name.to_owned(),
            alternatives(chain_path(&binding.module, rest, name)),
        ),
        (Imported::Named(item), true) => {
            // an item of a package is something it defines or one of its modules
            let defined = format!("{}::{item}{inner}::{name}", binding.module);
            let module = format!("{}.{item}", binding.module);
            let paths = [Some(defined), chain_path(&module, rest, name)];
            (name.to_owned(), alternatives(paths.into_iter().flatten()))
        }
        (Imported::Module, false) => (format!("{}{inner}::{name}", binding.module), None),
        (Imported::Named(item), false) => {
            (format!("{}::{item}{inner}::{name}", binding.module), None)
        }
    }
}

impl<'s> Extractor<'s> {
    fn text(&self, node: Node<'_>) -> &'s str {
        self.sink.text(node)
    }

    /// The module an absolute import names, and whether it is one of the repository.
    fn absolute(&self, dotted: &str) -> (String, bool) {
        match python_absolute(self.path, self.roots, dotted) {
            Some(module) => (module, true),
            None => (dotted.to_owned(), false),
        }
    }

    /// The first line of the string a body starts with.
    fn docstring(&self, body: Node<'_>) -> String {
        let string = body
            .named_child(0)
            .filter(|first| first.kind() == "expression_statement")
            .and_then(|statement| statement.named_child(0))
            .filter(|string| string.kind() == "string");
        let Some(string) = string else {
            return String::new();
        };
        named_children(string)
            .into_iter()
            .find(|part| part.kind() == "string_content")
            .and_then(|content| {
                self.text(content)
                    .lines()
                    .map(str::trim)
                    .find(|line| !line.is_empty())
            })
            .unwrap_or("")
            .to_owned()
    }

    /// Binds a name; dotted imports that start alike all stay spelled for it.
    fn bind(&mut self, name: String, binding: Binding) {
        if let Some(earlier) = self
            .bindings
            .get_mut(&name)
            .filter(|earlier| earlier.is_spelled())
        {
            if binding.is_spelled() {
                earlier.spelled.extend(binding.spelled);
                return;
            }
            // the bare `import google` binds the package that the dotted ones went below
            if binding.plain && matches!(binding.imported, Imported::Module) {
                return;
            }
        }
        self.bindings.insert(name, binding);
    }

    /// Binds the names imports bring in and records the ones defined; false past the deadline.
    fn scan(&mut self, root: Node<'_>, deadline: Instant) -> bool {
        let mut stack = vec![root];
        let mut handled = 0_usize;
        while let Some(node) = stack.pop() {
            match node.kind() {
                "import_statement" | "import_from_statement" => {
                    let items = self.import_items(node);
                    // each name counts; one statement is handled whole, as far as a file reaches
                    handled += items.len();
                    for item in items {
                        if let Some((local, binding)) = item.bound {
                            self.bind(local, binding);
                        }
                    }
                }
                "function_definition" | "class_definition" => {
                    if let Some(name) = node.child_by_field_name("name") {
                        self.declared.insert(self.text(name).to_owned());
                    }
                }
                "decorated_definition" => {
                    stack.extend(node.child_by_field_name("definition"));
                }
                "expression_statement" => {
                    if let Some((name, _)) = node
                        .named_child(0)
                        .filter(|assignment| assignment.kind() == "assignment")
                        .and_then(|assignment| self.assigned(assignment))
                    {
                        self.declared.insert(name.to_owned());
                    }
                }
                "module"
                | "block"
                | "if_statement"
                | "elif_clause"
                | "else_clause"
                | "try_statement"
                | "except_clause"
                | "except_group_clause"
                | "finally_clause"
                | "with_statement"
                | "for_statement"
                | "while_statement"
                | "match_statement"
                | "case_clause" => stack.extend(named_children(node).into_iter().rev()),
                _ => {}
            }
            handled += 1;
            if handled >= CLOCK_EVERY {
                handled = 0;
                if Instant::now() >= deadline {
                    return false;
                }
            }
        }
        true
    }

    /// The module a `from` import names and whether it is one of the repository.
    fn imported_module(&self, node: Node<'_>) -> Option<(String, bool)> {
        if node.kind() != "relative_import" {
            return Some(self.absolute(self.text(node)));
        }
        let mut level = 0;
        let mut module = "";
        for part in named_children(node) {
            match part.kind() {
                "import_prefix" => level = self.text(part).matches('.').count(),
                "dotted_name" => module = self.text(part),
                _ => {}
            }
        }
        python_import(self.path, self.roots, level, module).map(|module| (module, true))
    }

    /// The names an `import` or `from ... import` statement brings in.
    fn import_items(&self, statement: Node<'_>) -> Vec<ImportItem> {
        if statement.kind() == "import_statement" {
            self.plain_imports(statement)
        } else {
            self.imports_from(statement)
        }
    }

    fn plain_imports(&self, statement: Node<'_>) -> Vec<ImportItem> {
        let line = line_at(statement);
        let mut items = Vec::new();
        for name in named_children(statement) {
            let (dotted, alias) = match name.kind() {
                "aliased_import" => (
                    name.child_by_field_name("name"),
                    name.child_by_field_name("alias"),
                ),
                "dotted_name" => (Some(name), None),
                _ => continue,
            };
            let Some(module) = dotted.map(|dotted| self.text(dotted)) else {
                continue;
            };
            let (qualified, local) = self.absolute(module);
            // `import a.b` binds `a`, `import a.b as c` binds `c` to the whole module
            let first = module.split('.').next().unwrap_or(module);
            let (bound, (bound_module, first_local)) = match alias {
                Some(alias) => (self.text(alias), (qualified.clone(), local)),
                None => (first, self.absolute(first)),
            };
            // a module of the repository that its first name is no root of: written in full
            let spelled = if alias.is_none() && local && !first_local {
                HashMap::from([(module.to_owned(), qualified.clone())])
            } else {
                HashMap::new()
            };
            items.push(ImportItem {
                bound: Some((
                    bound.to_owned(),
                    Binding {
                        module: bound_module,
                        local,
                        imported: Imported::Module,
                        spelled,
                        plain: module == bound,
                    },
                )),
                module: qualified,
                item: None,
                local,
                line,
            });
        }
        items
    }

    fn imports_from(&self, statement: Node<'_>) -> Vec<ImportItem> {
        let line = line_at(statement);
        let mut items = Vec::new();
        let Some(source) = statement.child_by_field_name("module_name") else {
            return items;
        };
        let Some((module, local)) = self.imported_module(source) else {
            return items;
        };
        for name in named_children(statement) {
            let (item, alias) = match name.kind() {
                _ if name.id() == source.id() => continue,
                "aliased_import" => (
                    name.child_by_field_name("name").map(|item| self.text(item)),
                    name.child_by_field_name("alias")
                        .map(|alias| self.text(alias)),
                ),
                "dotted_name" => (Some(self.text(name)), None),
                "wildcard_import" => {
                    items.push(ImportItem {
                        bound: None,
                        module: module.clone(),
                        item: None,
                        local,
                        line,
                    });
                    continue;
                }
                _ => continue,
            };
            let Some(item) = item else {
                continue;
            };
            // `from google.cloud import storage` names a module when the package lies there
            let submodule = if local {
                None
            } else {
                python_absolute(self.path, self.roots, &format!("{module}.{item}"))
            };
            if let Some(submodule) = submodule {
                items.push(ImportItem {
                    bound: Some((
                        alias.unwrap_or(item).to_owned(),
                        Binding {
                            module: submodule.clone(),
                            local: true,
                            imported: Imported::Module,
                            spelled: HashMap::new(),
                            plain: false,
                        },
                    )),
                    module: submodule,
                    item: None,
                    local: true,
                    line,
                });
                continue;
            }
            items.push(ImportItem {
                bound: Some((
                    alias.unwrap_or(item).to_owned(),
                    Binding {
                        module: module.clone(),
                        local,
                        imported: Imported::Named(item.to_owned()),
                        spelled: HashMap::new(),
                        plain: false,
                    },
                )),
                module: module.clone(),
                item: Some(item.to_owned()),
                local,
                line,
            });
        }
        items
    }

    /// What a name bound by an import stands for; a module is not something to call.
    fn imported_target(binding: &Binding) -> Option<(String, Option<String>)> {
        let Imported::Named(item) = &binding.imported else {
            return None;
        };
        let target = ImportTarget {
            module: &binding.module,
            item: Some(item),
            local: binding.local,
            separators: &['.', '/'],
        };
        Some(target.stored())
    }

    /// What a plain name leads to: an import, a definition of the file, or nothing known.
    fn name_target(&self, name: &str) -> Option<(String, Option<String>)> {
        if let Some(binding) = self.bindings.get(name) {
            return Self::imported_target(binding);
        }
        self.declared
            .contains(name)
            .then(|| (name.to_owned(), Some(format!("{}::{name}", self.module))))
    }

    /// The names of an expression made of names and attributes, outermost first.
    fn dotted(&self, mut node: Node<'_>) -> Option<Vec<&'s str>> {
        let mut reversed = Vec::new();
        loop {
            match node.kind() {
                "identifier" => {
                    reversed.push(self.text(node));
                    break;
                }
                "attribute" => {
                    reversed.push(self.text(node.child_by_field_name("attribute")?));
                    node = node.child_by_field_name("object")?;
                }
                _ => return None,
            }
        }
        reversed.reverse();
        Some(reversed)
    }

    /// What `object.name` leads to, where `object` may be a chain of attributes.
    fn attribute_target(&self, attribute: Node<'_>, ctx: Ctx) -> Option<(String, Option<String>)> {
        let name = self.text(attribute.child_by_field_name("attribute")?);
        let Some(parts) = attribute
            .child_by_field_name("object")
            .and_then(|object| self.dotted(object))
        else {
            return Some((name.to_owned(), None));
        };
        let (root, rest) = parts.split_first()?;
        if rest.is_empty() && matches!(*root, "self" | "cls") {
            let path = ctx
                .class
                .map(|class| format!("{}::{name}", self.classes[class]));
            return Some((name.to_owned(), path));
        }
        if let Some(binding) = self.bindings.get(*root) {
            return Some(member_of_import(binding, root, rest, name));
        }
        if self.declared.contains(*root) {
            let path = format!("{}::{root}{}::{name}", self.module, path_suffix(rest));
            return Some((name.to_owned(), Some(path)));
        }
        Some((name.to_owned(), None))
    }

    /// What an expression that is called, or decorates something, leads to.
    fn expression_target(&self, node: Node<'_>, ctx: Ctx) -> Option<(String, Option<String>)> {
        match node.kind() {
            "identifier" => self.name_target(self.text(node)),
            "attribute" => self.attribute_target(node, ctx),
            _ => None,
        }
    }

    fn mention(&mut self, expression: Node<'_>, ctx: Ctx) {
        if let Some((name, path)) = self.expression_target(expression, ctx) {
            self.sink
                .add_edge(ctx.owner, EdgeKind::Calls, &name, path, line_at(expression));
        }
    }

    fn import_edges(&mut self, statement: Node<'_>, ctx: Ctx) {
        for item in self.import_items(statement) {
            let target = ImportTarget {
                module: &item.module,
                item: item.item.as_deref(),
                local: item.local,
                separators: &['.', '/'],
            };
            self.sink.add_import(ctx.owner, &target, item.line);
        }
    }

    /// The names a type annotation mentions, as uses of types the file knows the home of.
    fn type_use(&mut self, annotation: Node<'_>, ctx: Ctx) {
        let mut stack = vec![annotation];
        while let Some(node) = stack.pop() {
            match node.kind() {
                // a forward reference in a string is not read
                "string" => {}
                "identifier" | "attribute" => {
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
                _ => stack.extend(named_children(node).into_iter().rev()),
            }
        }
    }

    /// A class name nothing explains: looked up by its name, unless it is a builtin.
    fn bare_name(&self, node: Node<'_>) -> Option<(String, Option<String>)> {
        let name = self.text(node);
        (node.kind() == "identifier"
            && name.starts_with(char::is_uppercase)
            && !BUILTIN_CLASSES.contains(&name))
        .then(|| (name.to_owned(), None))
    }

    /// An edge from a class to a base class.
    fn base(&mut self, node: Node<'_>, class: usize, ctx: Ctx) {
        // `Base[T]` extends `Base`
        let named = if node.kind() == "subscript" {
            node.child_by_field_name("value")
        } else {
            Some(node)
        };
        let target = named.and_then(|named| {
            self.expression_target(named, ctx)
                .or_else(|| self.bare_name(named))
        });
        if let Some((name, path)) = target {
            self.sink
                .add_edge(class, EdgeKind::Extends, &name, path, line_at(node));
        }
    }

    fn define(
        &mut self,
        node: Node<'_>,
        kind: SymbolKind,
        ctx: Ctx,
        body: Option<Node<'_>>,
    ) -> Option<usize> {
        let name = self.text(node.child_by_field_name("name")?);
        let qualified = format!("{}::{name}", self.sink.qualified(ctx.scope));
        let doc = body.map_or_else(String::new, |body| self.docstring(body));
        self.sink.add_symbol(NewSymbol {
            kind,
            name,
            qualified,
            parent: Some(ctx.scope),
            node,
            header_end: header_end(node),
            doc,
        })
    }

    /// A class: its bases are extended, its body is mapped below it.
    fn class_item<'t>(
        &mut self,
        node: Node<'t>,
        ctx: Ctx,
        decorators: Vec<Node<'t>>,
    ) -> Next<'t, Ctx> {
        let body = node.child_by_field_name("body");
        let Some(symbol) = self.define(node, SymbolKind::Class, ctx, body) else {
            return Next::Skip;
        };
        let superclasses = node.child_by_field_name("superclasses");
        for base in superclasses.map_or_default(named_children) {
            self.base(base, symbol, ctx);
        }
        self.classes.push(self.sink.qualified(symbol).to_owned());
        let inner = Ctx {
            owner: symbol,
            scope: symbol,
            class: Some(self.classes.len() - 1),
            in_fn: false,
        };
        let rest = children(node)
            .into_iter()
            .filter(|child| Some(child.id()) != superclasses.map(|list| list.id()));
        Next::Nodes(
            decorators
                .into_iter()
                .chain(rest)
                .map(|child| (child, inner))
                .collect(),
        )
    }

    /// A function, a method when a class holds it; its body is not mapped.
    fn function_item<'t>(
        &mut self,
        node: Node<'t>,
        ctx: Ctx,
        decorators: Vec<Node<'t>>,
    ) -> Next<'t, Ctx> {
        let kind = if ctx.class.is_some() {
            SymbolKind::Method
        } else {
            SymbolKind::Function
        };
        let body = node.child_by_field_name("body");
        let Some(symbol) = self.define(node, kind, ctx, body) else {
            return Next::Skip;
        };
        let inner = Ctx {
            owner: symbol,
            in_fn: true,
            ..ctx
        };
        Next::Nodes(
            decorators
                .into_iter()
                .chain(children(node))
                .map(|child| (child, inner))
                .collect(),
        )
    }

    /// Whether an assignment makes a type variable, as `T = TypeVar("T")` does.
    fn declares_type_variable(&self, assignment: Node<'_>) -> bool {
        let Some(function) = assignment
            .child_by_field_name("right")
            .filter(|value| value.kind() == "call")
            .and_then(|call| call.child_by_field_name("function"))
        else {
            return false;
        };
        let called = match function.kind() {
            "attribute" => function.child_by_field_name("attribute"),
            _ => Some(function),
        };
        called.is_some_and(|called| TYPE_VARIABLES.contains(&self.text(called)))
    }

    /// The name an assignment defines, and whether it is a type variable or a constant.
    fn assigned(&self, assignment: Node<'_>) -> Option<(&'s str, SymbolKind)> {
        let name = assignment
            .child_by_field_name("left")
            .filter(|left| left.kind() == "identifier")
            .map(|left| self.text(left))?;
        if self.declares_type_variable(assignment) {
            Some((name, SymbolKind::Type))
        } else if is_constant_name(name) {
            Some((name, SymbolKind::Const))
        } else {
            None
        }
    }

    /// An assignment of a constant or a type variable: a symbol that owns what its value refers to.
    fn constant<'t>(&mut self, node: Node<'t>, ctx: Ctx) -> Next<'t, Ctx> {
        let Some((name, kind)) = self.assigned(node) else {
            return Next::Children(ctx);
        };
        let qualified = format!("{}::{name}", self.sink.qualified(ctx.scope));
        let symbol = self.sink.add_symbol(NewSymbol {
            kind,
            name,
            qualified,
            parent: Some(ctx.scope),
            node,
            header_end: node
                .child_by_field_name("right")
                .map(|value| value.start_byte()),
            doc: String::new(),
        });
        match symbol {
            Some(symbol) => Next::Children(Ctx {
                owner: symbol,
                ..ctx
            }),
            None => Next::Skip,
        }
    }

    /// A class or function, with the decorators in front of it.
    fn definition<'t>(
        &mut self,
        node: Node<'t>,
        ctx: Ctx,
        decorators: Vec<Node<'t>>,
    ) -> Next<'t, Ctx> {
        if node.kind() == "class_definition" {
            self.class_item(node, ctx, decorators)
        } else {
            self.function_item(node, ctx, decorators)
        }
    }

    /// A decorator that is no call names what is called with the definition.
    fn decorator(&mut self, node: Node<'_>, ctx: Ctx) {
        if let Some(expression) = node
            .named_child(0)
            .filter(|expression| expression.kind() != "call")
        {
            self.mention(expression, ctx);
        }
    }
}

impl<'t> Visit<'t> for Extractor<'_> {
    type Ctx = Ctx;

    fn visit(&mut self, node: Node<'t>, ctx: Ctx, parent: Option<Node<'t>>) -> Next<'t, Ctx> {
        match node.kind() {
            "comment" => Next::Skip,
            "import_statement" | "import_from_statement" => {
                self.import_edges(node, ctx);
                Next::Skip
            }
            "call" => {
                if let Some(function) = node.child_by_field_name("function") {
                    self.mention(function, ctx);
                }
                Next::Children(ctx)
            }
            "decorator" => {
                self.decorator(node, ctx);
                Next::Children(ctx)
            }
            "type" => {
                self.type_use(node, ctx);
                Next::Skip
            }
            "decorated_definition" if !ctx.in_fn => {
                let decorators: Vec<Node<'t>> = children(node)
                    .into_iter()
                    .filter(|child| child.kind() == "decorator")
                    .collect();
                match node.child_by_field_name("definition") {
                    Some(definition) => self.definition(definition, ctx, decorators),
                    None => Next::Children(ctx),
                }
            }
            // a class below a function has a `self` of its own, which is not the outer class
            "class_definition" if ctx.in_fn => Next::Children(Ctx { class: None, ..ctx }),
            "class_definition" | "function_definition" if !ctx.in_fn => {
                self.definition(node, ctx, Vec::new())
            }
            "assignment"
                if !ctx.in_fn
                    && parent.is_some_and(|parent| parent.kind() == "expression_statement") =>
            {
                self.constant(node, ctx)
            }
            _ => Next::Children(ctx),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tree_sitter::Parser;

    use super::*;

    fn read(code: &str, deadline: Instant) -> Option<ParsedFile> {
        let mut parser = Parser::new();
        parser
            .set_language(&tree_sitter_python::LANGUAGE.into())
            .unwrap();
        let tree = parser.parse(code, None).unwrap();
        extract(code, &tree, "a.py", &PythonRoots::default(), deadline)
    }

    #[test]
    fn the_scan_of_imports_answers_to_the_deadline_like_the_walk() {
        // one statement holds every name, so the walk has hardly a node to look at the clock at
        let names: Vec<String> = (0..CLOCK_EVERY * 2)
            .map(|number| format!("a.m{number}"))
            .collect();
        let code = format!("import {}\n", names.join(", "));
        assert!(read(&code, Instant::now()).is_none());
        assert!(read(&code, Instant::now() + Duration::from_secs(600)).is_some());
    }
}
