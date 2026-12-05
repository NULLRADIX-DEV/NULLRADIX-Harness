//! Module names of source files, from their paths alone.

use std::collections::{BTreeSet, HashSet};

/// A package of the repository, found through its manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodePackage {
    /// Folder relative to the root with forward slashes; empty for the root.
    pub dir: String,
    pub name: String,
}

/// The identifier a crate is known by in paths.
#[must_use]
pub fn crate_ident(package: &str) -> String {
    package.replace('-', "_")
}

/// The module a Rust file defines: its crate and the names below it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustModule {
    pub crate_name: String,
    pub path: Vec<String>,
}

impl RustModule {
    /// The crate root alone, or the crate followed by the module names.
    #[must_use]
    pub fn qualified(&self) -> String {
        let mut text = self.crate_name.clone();
        for segment in &self.path {
            text.push_str("::");
            text.push_str(segment);
        }
        text
    }
}

fn inside(path: &str, dir: &str) -> bool {
    dir.is_empty()
        || path
            .strip_prefix(dir)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// The module of the Rust file at `path`, below the nearest package.
#[must_use]
pub fn rust_module(path: &str, packages: &[CodePackage]) -> RustModule {
    let package = packages
        .iter()
        .filter(|package| inside(path, &package.dir))
        .max_by_key(|package| package.dir.len());
    let (crate_name, rest) = match package {
        Some(package) => (
            crate_ident(&package.name),
            path.strip_prefix(package.dir.as_str()).unwrap_or(path),
        ),
        None => ("crate".to_owned(), path),
    };
    let rest = rest.trim_start_matches('/');
    let rest = rest.strip_suffix(".rs").unwrap_or(rest);
    let rest = rest.strip_prefix("src/").unwrap_or(rest);
    let mut segments: Vec<String> = rest
        .split('/')
        .filter(|segment| !segment.is_empty())
        .map(str::to_owned)
        .collect();
    if matches!(segments.as_slice(), [only] if only == "lib" || only == "main") {
        segments.clear();
    }
    if segments.last().is_some_and(|last| last == "mod") {
        segments.pop();
    }
    RustModule {
        crate_name,
        path: segments,
    }
}

const SCRIPT_EXTENSIONS: [&str; 9] = [
    ".d.ts", ".tsx", ".ts", ".jsx", ".js", ".mjs", ".cjs", ".mts", ".cts",
];

fn without_script_extension(path: &str) -> &str {
    SCRIPT_EXTENSIONS
        .iter()
        .find_map(|extension| path.strip_suffix(extension))
        .unwrap_or(path)
}

/// The folder an index file stands for, or the path itself.
fn folder_of_index(bare: &str) -> String {
    match bare.strip_suffix("/index") {
        Some(folder) if !folder.is_empty() => folder.to_owned(),
        _ => bare.to_owned(),
    }
}

/// The module of a TypeScript or JavaScript file: its path without extension.
#[must_use]
pub fn script_module(path: &str) -> String {
    folder_of_index(without_script_extension(path))
}

/// The module a relative specifier of the file at `from` names; none for packages.
#[must_use]
pub fn script_import(from: &str, specifier: &str) -> Option<String> {
    let relative = specifier == "."
        || specifier == ".."
        || specifier.starts_with("./")
        || specifier.starts_with("../");
    if !relative {
        return None;
    }
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for part in specifier.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    let joined = parts.join("/");
    if joined.is_empty() {
        return None;
    }
    Some(script_module(&joined))
}

/// The text with the characters a stored path uses for itself written as `%` codes.
#[must_use]
pub fn escape_path_marks(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for (index, character) in text.char_indices() {
        match character {
            '%' => escaped.push_str("%25"),
            '|' => escaped.push_str("%7C"),
            // only the start of a path says it is a chain
            '~' if index == 0 => escaped.push_str("%7E"),
            _ => escaped.push(character),
        }
    }
    escaped
}

/// The module of a C# file: its path without the extension.
#[must_use]
pub fn csharp_module(path: &str) -> String {
    let stem = path
        .rsplit_once('.')
        .filter(|(stem, extension)| extension.eq_ignore_ascii_case("cs") && !stem.ends_with('/'))
        .map_or(path, |(stem, _)| stem);
    escape_path_marks(stem)
}

/// Top-level Python packages one repository may declare; further ones count as plain folders.
const PYTHON_ROOTS_MAX: usize = 2000;

fn is_python_name(name: &str) -> bool {
    let mut characters = name.chars();
    characters
        .next()
        .is_some_and(|first| first == '_' || first.is_alphabetic())
        && characters.all(|character| character == '_' || character.is_alphanumeric())
}

/// Folders with Python files and no `__init__.py` right below a package root or the root.
fn namespace_roots<'a>(
    files: &[&'a str],
    packages: &BTreeSet<&str>,
    roots: &[CodePackage],
) -> BTreeSet<(&'a str, &'a str)> {
    let mut searched: HashSet<&str> = roots.iter().map(|root| root.dir.as_str()).collect();
    searched.insert("");
    // a folder on the way to a package of the repository is not a namespace of its own
    let mut leading: HashSet<&str> = HashSet::new();
    for root in roots {
        let mut dir = root.dir.as_str();
        while !dir.is_empty() && leading.insert(dir) {
            dir = dir.rsplit_once('/').map_or("", |(parent, _)| parent);
        }
    }
    let mut found = BTreeSet::new();
    for file in files {
        let mut start = 0_usize;
        for (end, _) in file.match_indices('/') {
            let dir = file.get(..start.saturating_sub(1)).unwrap_or("");
            let name = &file[start..end];
            let folder = &file[..end];
            if searched.contains(dir)
                && is_python_name(name)
                && !packages.contains(folder)
                && !leading.contains(folder)
            {
                found.insert((dir, name));
            }
            start = end + 1;
        }
    }
    found
}

/// The top-level Python packages among `paths`, namespace folders included.
#[must_use]
pub fn python_roots<'a>(paths: impl IntoIterator<Item = &'a str>) -> Vec<CodePackage> {
    let files: Vec<&str> = paths.into_iter().collect();
    let packages: BTreeSet<&str> = files
        .iter()
        .filter_map(|path| path.strip_suffix("/__init__.py"))
        .collect();
    let mut roots: Vec<CodePackage> = packages
        .iter()
        .filter_map(|dir| {
            let (parent, name) = dir.rsplit_once('/').unwrap_or(("", dir));
            (!packages.contains(parent)).then(|| CodePackage {
                dir: parent.to_owned(),
                name: name.to_owned(),
            })
        })
        .collect();
    let namespaces = namespace_roots(&files, &packages, &roots);
    roots.extend(namespaces.into_iter().map(|(dir, name)| CodePackage {
        dir: dir.to_owned(),
        name: name.to_owned(),
    }));
    roots.truncate(PYTHON_ROOTS_MAX);
    roots
}

/// The part of `path`, without extension, below the root that holds it.
fn below_root<'p>(root: &CodePackage, path: &'p str) -> Option<&'p str> {
    let rest = if root.dir.is_empty() {
        path
    } else {
        path.strip_prefix(root.dir.as_str())?.strip_prefix('/')?
    };
    let inside = rest == root.name
        || rest
            .strip_prefix(root.name.as_str())
            .is_some_and(|tail| tail.starts_with('/'));
    inside.then_some(rest)
}

/// The module `dotted`, in the package of `root`; roots named alike are told apart by folder.
fn python_qualified(root: &CodePackage, dotted: &str, roots: &[CodePackage]) -> String {
    let alike = roots.iter().filter(|other| other.name == root.name).count() > 1;
    if alike && !root.dir.is_empty() {
        escape_path_marks(&format!("{}/{dotted}", root.dir))
    } else {
        escape_path_marks(dotted)
    }
}

/// The dotted module of a path without extension, counted from the package it lies in.
fn python_stem(stem: &str, roots: &[CodePackage]) -> String {
    let held = roots
        .iter()
        .filter_map(|root| Some((root, below_root(root, stem)?)))
        .max_by_key(|(root, _)| root.dir.len());
    match held {
        Some((root, rest)) => python_qualified(root, &rest.replace('/', "."), roots),
        None => escape_path_marks(&stem.replace('/', ".")),
    }
}

/// The module an absolute import of the file at `from` names, when the repository holds it.
#[must_use]
pub fn python_absolute(from: &str, roots: &[CodePackage], module: &str) -> Option<String> {
    let first = module.split('.').next()?;
    let named: Vec<&CodePackage> = roots.iter().filter(|root| root.name == first).collect();
    let root = match named.as_slice() {
        [] => return None,
        [only] => only,
        _ => named
            .iter()
            .filter(|root| inside(from, &root.dir))
            .max_by_key(|root| root.dir.len())?,
    };
    Some(python_qualified(root, module, roots))
}

/// The module of a Python file: dotted, from its top-level package, else from the root.
#[must_use]
pub fn python_module(path: &str, roots: &[CodePackage]) -> String {
    let stem = path.strip_suffix(".py").unwrap_or(path);
    python_stem(stem.strip_suffix("/__init__").unwrap_or(stem), roots)
}

/// The module a relative import of `level` dots names from the file at `from`; none above the root.
#[must_use]
pub fn python_import(
    from: &str,
    roots: &[CodePackage],
    level: usize,
    module: &str,
) -> Option<String> {
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for _ in 1..level {
        parts.pop()?;
    }
    parts.extend(module.split('.').filter(|segment| !segment.is_empty()));
    if parts.is_empty() {
        return None;
    }
    Some(python_stem(&parts.join("/"), roots))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packages() -> Vec<CodePackage> {
        vec![
            CodePackage {
                dir: "crates/app".to_owned(),
                name: "nullradix-app".to_owned(),
            },
            CodePackage {
                dir: "crates/app/inner".to_owned(),
                name: "inner-crate".to_owned(),
            },
            CodePackage {
                dir: String::new(),
                name: "root-crate".to_owned(),
            },
        ]
    }

    fn module(path: &str) -> String {
        rust_module(path, &packages()).qualified()
    }

    #[test]
    fn rust_files_become_modules_of_their_nearest_package() {
        assert_eq!(module("crates/app/src/lib.rs"), "nullradix_app");
        assert_eq!(module("crates/app/src/memory.rs"), "nullradix_app::memory");
        assert_eq!(
            module("crates/app/src/memory/mod.rs"),
            "nullradix_app::memory"
        );
        assert_eq!(
            module("crates/app/src/memory/sources.rs"),
            "nullradix_app::memory::sources"
        );
        assert_eq!(module("crates/app/inner/src/main.rs"), "inner_crate");
        assert_eq!(
            module("crates/app/tests/flow.rs"),
            "nullradix_app::tests::flow"
        );
        assert_eq!(module("crates/app/build.rs"), "nullradix_app::build");
        assert_eq!(module("src/lib.rs"), "root_crate");
        assert_eq!(
            module("crates/appendix/src/a.rs"),
            "root_crate::crates::appendix::src::a"
        );
    }

    #[test]
    fn rust_files_outside_any_package_belong_to_a_crate_named_crate() {
        assert_eq!(rust_module("src/a/b.rs", &[]).qualified(), "crate::a::b");
        assert_eq!(rust_module("lib.rs", &[]).qualified(), "crate");
        assert_eq!(
            rust_module("fixtures/a.rs", &[]).path,
            vec!["fixtures".to_owned(), "a".to_owned()]
        );
    }

    #[test]
    fn script_files_are_named_by_their_path_without_the_extension() {
        assert_eq!(script_module("web/src/Card.tsx"), "web/src/Card");
        assert_eq!(script_module("web/src/a.test.ts"), "web/src/a.test");
        assert_eq!(script_module("web/src/shared/index.ts"), "web/src/shared");
        assert_eq!(script_module("index.js"), "index");
        assert_eq!(script_module("a.mjs"), "a");
        assert_eq!(script_module("a.cts"), "a");
    }

    #[test]
    fn relative_specifiers_name_the_module_they_point_at() {
        let import = |spec: &str| script_import("web/src/features/board/Card.tsx", spec);
        assert_eq!(
            import("./Column"),
            Some("web/src/features/board/Column".to_owned())
        );
        assert_eq!(
            import("../shared/ui/Select"),
            Some("web/src/features/shared/ui/Select".to_owned())
        );
        assert_eq!(
            import("./Column.js"),
            Some("web/src/features/board/Column".to_owned())
        );
        assert_eq!(
            import("./ui/index.ts"),
            Some("web/src/features/board/ui".to_owned())
        );
        assert_eq!(import("."), Some("web/src/features/board".to_owned()));
        assert_eq!(import(".."), Some("web/src/features".to_owned()));
        assert_eq!(import("react"), None);
        assert_eq!(import("@tanstack/react-query"), None);
        assert_eq!(script_import("a.ts", "../x"), None);
        assert_eq!(script_import("a.ts", "."), None);
    }

    #[test]
    fn csharp_files_are_named_by_their_path_without_the_extension() {
        assert_eq!(csharp_module("src/Billing/Biller.cs"), "src/Billing/Biller");
        assert_eq!(csharp_module("Program.CS"), "Program");
        assert_eq!(csharp_module("src/a.g.cs"), "src/a.g");
        assert_eq!(csharp_module("src/.cs"), "src/.cs");
    }

    fn root(dir: &str, name: &str) -> CodePackage {
        CodePackage {
            dir: dir.to_owned(),
            name: name.to_owned(),
        }
    }

    #[test]
    fn python_roots_are_the_top_level_packages_with_their_folder() {
        let paths = [
            "src/acme/__init__.py",
            "src/acme/billing/__init__.py",
            "src/acme/billing/invoice.py",
            "tests/test_invoice.py",
            "tools/__init__.py",
            "services/api/common/__init__.py",
            "services/api/common/db/__init__.py",
            "__init__.py",
            "scripts/run.py",
        ];
        assert_eq!(
            python_roots(paths),
            vec![
                root("services/api", "common"),
                root("src", "acme"),
                root("", "tools"),
                root("", "scripts"),
                root("", "tests"),
            ],
            "folders without an init file come after the packages"
        );
        assert_eq!(python_roots(Vec::new()), Vec::new());
    }

    #[test]
    fn a_folder_without_an_init_file_is_a_namespace_package_below_a_root_or_the_repository() {
        let paths = [
            "src/acme/__init__.py",
            "src/acme/billing/invoice.py",
            "src/ns/sub/mod.py",
            "src/ns/top.py",
            "src/loose.py",
            "lib/util/helpers.py",
            "lib/util/deep/more.py",
            "my-app/run.py",
            "tools/__init__.py",
            "tools/inner/x.py",
            "other/nested/pkg/__init__.py",
            "other/nested/pkg/y.py",
            "a b/c.py",
            "run.py",
        ];
        assert_eq!(
            python_roots(paths),
            vec![
                root("other/nested", "pkg"),
                root("src", "acme"),
                root("", "tools"),
                root("", "lib"),
                root("src", "ns"),
            ],
            "a folder with a package inside, a name no import can write and a folder inside a package are none"
        );
    }

    #[test]
    fn namespace_packages_count_towards_the_limit_after_the_packages() {
        let files: Vec<String> = (0..PYTHON_ROOTS_MAX + 5)
            .map(|number| format!("n{number:05}/a.py"))
            .chain(["z/__init__.py".to_owned()])
            .collect();
        let roots = python_roots(files.iter().map(String::as_str));
        assert_eq!(roots.len(), PYTHON_ROOTS_MAX);
        assert_eq!(
            roots[0],
            root("", "z"),
            "a package is kept before a namespace"
        );
    }

    #[test]
    fn a_name_never_holds_the_characters_a_stored_path_uses() {
        assert_eq!(escape_path_marks("src/a|b/c"), "src/a%7Cb/c");
        assert_eq!(escape_path_marks("|x/y"), "%7Cx/y");
        assert_eq!(escape_path_marks("~x/y"), "%7Ex/y");
        assert_eq!(
            escape_path_marks("x/~y"),
            "x/~y",
            "a tilde inside is no mark"
        );
        assert_eq!(escape_path_marks("100%/y"), "100%25/y");
        assert_eq!(
            escape_path_marks("a%7Cb"),
            "a%257Cb",
            "no two names share a code"
        );
        assert_eq!(csharp_module("|odd/Thing.cs"), "%7Codd/Thing");
        let roots = [root("|dir", "pkg"), root("a", "pkg")];
        assert_eq!(
            python_module("|dir/pkg/x.py", &roots),
            "%7Cdir/pkg.x",
            "the folder of a root named alike"
        );
        assert_eq!(python_module("|odd/x.py", &[]), "%7Codd.x");
        assert_eq!(
            python_import("|odd/x.py", &[], 1, "y"),
            Some("%7Codd.y".to_owned())
        );
        assert_eq!(
            python_absolute("|dir/pkg/x.py", &roots, "pkg.y"),
            Some("%7Cdir/pkg.y".to_owned())
        );
    }

    #[test]
    fn a_repository_has_at_most_so_many_python_roots() {
        let files = |count: usize| -> Vec<String> {
            (0..count)
                .map(|number| format!("vendor/p{number:05}/__init__.py"))
                .collect()
        };
        let roots = |count: usize| python_roots(files(count).iter().map(String::as_str)).len();
        assert_eq!(roots(PYTHON_ROOTS_MAX), PYTHON_ROOTS_MAX);
        assert_eq!(roots(PYTHON_ROOTS_MAX + 1), PYTHON_ROOTS_MAX);
    }

    #[test]
    fn python_files_are_dotted_modules_below_their_package() {
        let roots = [
            root("src", "acme"),
            root("", "tools"),
            root("services/api", "common"),
        ];
        let module = |path: &str| python_module(path, &roots);
        assert_eq!(
            module("src/acme/billing/invoice.py"),
            "acme.billing.invoice"
        );
        assert_eq!(module("src/acme/__init__.py"), "acme");
        assert_eq!(module("src/acme/billing/__init__.py"), "acme.billing");
        assert_eq!(module("tools/cli.py"), "tools.cli");
        assert_eq!(module("services/api/common/db.py"), "common.db");
        assert_eq!(module("tests/test_invoice.py"), "tests.test_invoice");
        assert_eq!(module("run.py"), "run");
        assert_eq!(module("src/acmeish/x.py"), "src.acmeish.x");
        assert_eq!(module("other/src/acme/x.py"), "other.src.acme.x");
    }

    #[test]
    fn relative_python_imports_climb_one_package_per_extra_dot() {
        let roots = [root("src", "acme")];
        let from = "src/acme/billing/invoice.py";
        let import = |level: usize, module: &str| python_import(from, &roots, level, module);
        assert_eq!(import(1, ""), Some("acme.billing".to_owned()));
        assert_eq!(import(1, "tax"), Some("acme.billing.tax".to_owned()));
        assert_eq!(import(2, "util.dates"), Some("acme.util.dates".to_owned()));
        assert_eq!(import(2, ""), Some("acme".to_owned()));
        assert_eq!(import(3, ""), Some("src".to_owned()));
        assert_eq!(import(5, "x"), None);
        assert_eq!(import(usize::MAX, "x"), None);
        assert_eq!(python_import("a.py", &roots, 1, ""), None);
        assert_eq!(python_import("a.py", &roots, 1, "b"), Some("b".to_owned()));
        assert_eq!(
            python_import("src/acme/__init__.py", &roots, 1, "x"),
            Some("acme.x".to_owned())
        );
    }

    fn services() -> Vec<CodePackage> {
        vec![
            root("services/a", "app"),
            root("services/b", "app"),
            root("services/a", "tests"),
            root("services/b", "tests"),
            root("", "tools"),
            root("lib", "shared"),
        ]
    }

    #[test]
    fn roots_named_alike_are_told_apart_by_their_folder() {
        let roots = services();
        let module = |path: &str| python_module(path, &roots);
        assert_eq!(module("services/a/app/models.py"), "services/a/app.models");
        assert_eq!(module("services/b/app/models.py"), "services/b/app.models");
        assert_eq!(module("services/b/app/__init__.py"), "services/b/app");
        assert_eq!(
            module("services/b/tests/test_x.py"),
            "services/b/tests.test_x"
        );
        assert_eq!(module("tools/cli.py"), "tools.cli");
        assert_eq!(module("lib/shared/util.py"), "shared.util");
        assert_eq!(
            python_import("services/b/app/views.py", &roots, 1, "models"),
            Some("services/b/app.models".to_owned())
        );
    }

    #[test]
    fn an_absolute_import_names_the_package_of_its_own_root_first() {
        let roots = services();
        let absolute = |from: &str, module: &str| python_absolute(from, &roots, module);
        assert_eq!(
            absolute("services/b/app/views.py", "app.models"),
            Some("services/b/app.models".to_owned())
        );
        assert_eq!(
            absolute("services/a/app/views.py", "app.models"),
            Some("services/a/app.models".to_owned())
        );
        assert_eq!(
            absolute("services/b/tests/test_x.py", "tests.helpers"),
            Some("services/b/tests.helpers".to_owned()),
            "the tests of a service import their own helpers"
        );
        assert_eq!(
            absolute("services/b/tests/test_x.py", "app"),
            Some("services/b/app".to_owned()),
            "a test reaches the package of its own service"
        );
        assert_eq!(
            absolute("scripts/run.py", "app.models"),
            None,
            "from outside both packages there is no telling which one is meant"
        );
        assert_eq!(
            absolute("scripts/run.py", "shared.util"),
            Some("shared.util".to_owned()),
            "a package of one root needs no telling apart"
        );
        assert_eq!(absolute("scripts/run.py", "requests.api"), None);
    }
}
