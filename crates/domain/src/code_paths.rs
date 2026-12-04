//! Module names of source files, from their paths alone.

use std::collections::BTreeSet;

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

/// A dependency a Cargo manifest lists under another name than its package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeRename {
    /// Folder of the package whose manifest renames it, relative to the root.
    pub dir: String,
    /// The crate identifier the code of that package writes.
    pub alias: String,
    /// The crate identifier of the package behind it.
    pub package: String,
}

/// A package of an npm workspace whose source the repository holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NpmPackage {
    pub name: String,
    /// The module a bare import of the package leads to.
    pub entry: String,
    /// Modules the package exports under a subpath written without `./`.
    pub subpaths: Vec<(String, String)>,
}

/// What the manifests of a checkout say about names that paths and imports use.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CodeWorkspace {
    renames: Vec<CodeRename>,
    npm_packages: Vec<NpmPackage>,
}

impl CodeWorkspace {
    /// Keeps the lookups cheap: renames by folder, packages by name, the first of equals.
    #[must_use]
    pub fn new(mut renames: Vec<CodeRename>, mut npm_packages: Vec<NpmPackage>) -> Self {
        renames.sort_by(|a, b| (&a.dir, &a.alias).cmp(&(&b.dir, &b.alias)));
        renames.dedup_by(|b, a| a.dir == b.dir && a.alias == b.alias);
        npm_packages.sort_by(|a, b| a.name.cmp(&b.name));
        npm_packages.dedup_by(|b, a| a.name == b.name);
        Self {
            renames,
            npm_packages,
        }
    }

    #[must_use]
    pub fn renames(&self) -> &[CodeRename] {
        &self.renames
    }

    #[must_use]
    pub fn npm_packages(&self) -> &[NpmPackage] {
        &self.npm_packages
    }

    /// The renames of the package in `dir`.
    #[must_use]
    pub fn renames_of(&self, dir: &str) -> &[CodeRename] {
        let start = self
            .renames
            .partition_point(|rename| rename.dir.as_str() < dir);
        let length = self.renames[start..].partition_point(|rename| rename.dir == dir);
        &self.renames[start..start + length]
    }

    /// The module an import of a workspace package leads to; none for any other specifier.
    #[must_use]
    pub fn npm_import(&self, specifier: &str) -> Option<&str> {
        let end = if specifier.starts_with('@') {
            specifier.match_indices('/').nth(1).map(|(at, _)| at)
        } else {
            specifier.find('/')
        };
        let (name, subpath) = match end {
            Some(at) => (&specifier[..at], Some(&specifier[at + 1..])),
            None => (specifier, None),
        };
        let index = self
            .npm_packages
            .binary_search_by(|package| package.name.as_str().cmp(name))
            .ok()?;
        let package = &self.npm_packages[index];
        match subpath {
            None => Some(package.entry.as_str()),
            Some(subpath) => package
                .subpaths
                .iter()
                .find(|(key, _)| key == subpath)
                .map(|(_, module)| module.as_str()),
        }
    }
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

/// The nearest package that holds the file at `path`.
#[must_use]
pub fn rust_package<'p>(path: &str, packages: &'p [CodePackage]) -> Option<&'p CodePackage> {
    packages
        .iter()
        .filter(|package| inside(path, &package.dir))
        .max_by_key(|package| package.dir.len())
}

/// The module of the Rust file at `path`, below the nearest package.
#[must_use]
pub fn rust_module(path: &str, packages: &[CodePackage]) -> RustModule {
    let package = rust_package(path, packages);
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

/// The module of a C# file: its path without the extension.
#[must_use]
pub fn csharp_module(path: &str) -> String {
    path.rsplit_once('.')
        .filter(|(stem, extension)| extension.eq_ignore_ascii_case("cs") && !stem.ends_with('/'))
        .map_or(path, |(stem, _)| stem)
        .to_owned()
}

/// Top-level Python packages one repository may declare; further ones count as plain folders.
const PYTHON_ROOTS_MAX: usize = 2000;

/// The top-level Python packages among `paths`: the folder each lies in and its name.
#[must_use]
pub fn python_roots<'a>(paths: impl IntoIterator<Item = &'a str>) -> Vec<CodePackage> {
    let packages: BTreeSet<&str> = paths
        .into_iter()
        .filter_map(|path| path.strip_suffix("/__init__.py"))
        .collect();
    packages
        .iter()
        .filter_map(|dir| {
            let (parent, name) = dir.rsplit_once('/').unwrap_or(("", dir));
            (!packages.contains(parent)).then(|| CodePackage {
                dir: parent.to_owned(),
                name: name.to_owned(),
            })
        })
        .take(PYTHON_ROOTS_MAX)
        .collect()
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
        format!("{}/{dotted}", root.dir)
    } else {
        dotted.to_owned()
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
        None => stem.replace('/', "."),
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

    fn rename(dir: &str, alias: &str, package: &str) -> CodeRename {
        CodeRename {
            dir: dir.to_owned(),
            alias: alias.to_owned(),
            package: package.to_owned(),
        }
    }

    fn npm(name: &str, entry: &str, subpaths: &[(&str, &str)]) -> NpmPackage {
        NpmPackage {
            name: name.to_owned(),
            entry: entry.to_owned(),
            subpaths: subpaths
                .iter()
                .map(|(key, module)| ((*key).to_owned(), (*module).to_owned()))
                .collect(),
        }
    }

    #[test]
    fn renames_are_found_by_the_folder_of_their_package() {
        let workspace = CodeWorkspace::new(
            vec![
                rename("crates/b", "x", "one"),
                rename("crates/a", "y", "two"),
                rename("crates/a", "x", "three"),
                rename("crates/a", "x", "ignored"),
                rename("crates/ab", "z", "four"),
            ],
            Vec::new(),
        );
        assert_eq!(
            workspace.renames_of("crates/a"),
            [
                rename("crates/a", "x", "three"),
                rename("crates/a", "y", "two")
            ]
        );
        assert_eq!(workspace.renames_of("crates/b").len(), 1);
        assert_eq!(workspace.renames_of("crates"), []);
        assert_eq!(workspace.renames_of(""), []);
        assert_eq!(workspace.renames().len(), 4);
    }

    #[test]
    fn a_workspace_package_is_imported_by_its_name_or_an_exported_subpath() {
        let workspace = CodeWorkspace::new(
            Vec::new(),
            vec![
                npm("@scope/sdk", "sdk/src", &[("parts", "sdk/src/parts")]),
                npm("plain", "plain/src/main", &[]),
                npm("@scope/sdk", "other/src", &[]),
            ],
        );
        let import = |specifier| workspace.npm_import(specifier);
        assert_eq!(import("@scope/sdk"), Some("sdk/src"));
        assert_eq!(import("@scope/sdk/parts"), Some("sdk/src/parts"));
        assert_eq!(import("@scope/sdk/hidden"), None);
        assert_eq!(import("plain"), Some("plain/src/main"));
        assert_eq!(import("plain/deep"), None);
        assert_eq!(import("@scope"), None);
        assert_eq!(import("@scope/other"), None);
        assert_eq!(import("react"), None);
        assert_eq!(import("./plain"), None);
        assert_eq!(import(""), None);
        assert_eq!(workspace.npm_packages().len(), 2);
    }

    #[test]
    fn a_file_belongs_to_its_nearest_package() {
        let all = packages();
        let nearest = |path| rust_package(path, &all).map(|package| package.dir.as_str());
        assert_eq!(nearest("crates/app/src/lib.rs"), Some("crates/app"));
        assert_eq!(
            nearest("crates/app/inner/src/a.rs"),
            Some("crates/app/inner")
        );
        assert_eq!(nearest("tools/a.rs"), Some(""));
        assert_eq!(rust_package("a.rs", &[]), None);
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
            ]
        );
        assert_eq!(python_roots(Vec::new()), Vec::new());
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
