#![allow(
    clippy::assert_is_empty,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration tests fail loudly"
)]

mod support;

use std::fmt::Write;
use std::time::Duration;

use nullradix_app::code_map::{CodeParser, ParseError, ParseInput};
use nullradix_codemap::TreeSitterParser;
use nullradix_domain::{
    CODE_FILE_BYTES_MAX, CodeLanguage, CodePackage, EdgeKind, PATH_CHAIN_LINKS_MAX, PythonRoots,
    Resolution, SYMBOLS_PER_FILE_MAX, SymbolKind, python_roots,
};
use support::{edge, edges, map, map_in, parse, parse_in, position, symbol};

const BILLER: &str = r#""""Bills things.

More."""
import os, sys as system
import acme.util
import acme.billing.invoice as inv
from acme.billing import Invoice, helper as h
from acme.all import *
from . import sibling
from .sub import thing
from ..up.mod import other
from django.db import models
from __future__ import annotations

MAX = 5
lower = 2
VALUE: int = make()


def tracked(fn):
    return fn


@decorator(arg)
class Biller(Base, mixins.Mixin, Invoice, metaclass=Meta):
    """Bills things."""
    LIMIT = 10

    def __init__(self, x: Invoice) -> None:
        super().__init__(x)
        self.run()
        self.helper.go()
        helper(1)
        h(2)
        Invoice(3)
        os.path.join("a")
        system.exit()
        acme.util.run()
        inv.make()
        other_thing.call()
        sibling.go()
        thing()
        models.Model.objects.get()

    @property
    def name(self):
        """Name doc."""
        return self._name

    async def run(self, y: "Invoice") -> list[Invoice]:
        def inner():
            deep()
        class Local:
            pass
        return [h(i) for i in range(3)]

    @tracked
    def make(): return Biller(1)

    class Nested:
        def hi(self): pass


def top(a: Biller, b: "Biller" = None) -> Invoice:
    """Top doc."""
    Biller.make()
    return top(a)


async def atop(): await top(1)


if True:
    def conditional(): pass
"#;

const PATH: &str = "src/acme/billing/biller.py";
const MODULE: &str = "acme.billing.biller";

fn biller() -> nullradix_domain::ParsedFile {
    parse(PATH, BILLER)
}

fn at(name: &str) -> String {
    format!("{MODULE}::{name}")
}

#[test]
fn symbols_cover_classes_functions_methods_constants_and_nested_classes() {
    let file = biller();
    let module = &file.symbols[0];
    assert_eq!(
        (
            module.kind,
            module.name.as_str(),
            module.qualified_name.as_str(),
            module.doc.as_str()
        ),
        (SymbolKind::Module, "biller", MODULE, "Bills things.")
    );
    let expected = [
        ("MAX", SymbolKind::Const),
        ("VALUE", SymbolKind::Const),
        ("tracked", SymbolKind::Function),
        ("Biller", SymbolKind::Class),
        ("Biller::LIMIT", SymbolKind::Const),
        ("Biller::__init__", SymbolKind::Method),
        ("Biller::name", SymbolKind::Method),
        ("Biller::run", SymbolKind::Method),
        ("Biller::make", SymbolKind::Method),
        ("Biller::Nested", SymbolKind::Class),
        ("Biller::Nested::hi", SymbolKind::Method),
        ("top", SymbolKind::Function),
        ("atop", SymbolKind::Function),
        ("conditional", SymbolKind::Function),
    ];
    for (name, kind) in expected {
        assert_eq!(symbol(&file, &at(name)).kind, kind, "{name}");
    }
    for ignored in ["lower", "inner", "Local", "deep"] {
        assert!(
            !file.symbols.iter().any(|symbol| symbol.name == ignored),
            "{ignored} is no symbol"
        );
    }
}

#[test]
fn nesting_follows_classes() {
    let file = biller();
    let parent = |name: &str| symbol(&file, &at(name)).parent;
    assert_eq!(parent("Biller"), Some(0));
    assert_eq!(parent("Biller::run"), Some(position(&file, &at("Biller"))));
    assert_eq!(
        parent("Biller::Nested::hi"),
        Some(position(&file, &at("Biller::Nested")))
    );
    assert_eq!(
        parent("conditional"),
        Some(0),
        "a definition below an if is the module's"
    );
}

#[test]
fn lines_signatures_and_docs_are_recorded() {
    let file = biller();
    let class = symbol(&file, &at("Biller"));
    assert_eq!((class.start_line, class.end_line), (25, 61));
    assert_eq!(class.doc, "Bills things.");
    assert_eq!(
        class.signature,
        "class Biller(Base, mixins.Mixin, Invoice, metaclass=Meta)"
    );
    assert_eq!(
        symbol(&file, &at("Biller::__init__")).signature,
        "def __init__(self, x: Invoice) -> None"
    );
    assert_eq!(
        symbol(&file, &at("Biller::run")).signature,
        "async def run(self, y: \"Invoice\") -> list[Invoice]"
    );
    assert_eq!(symbol(&file, &at("Biller::name")).doc, "Name doc.");
    assert_eq!(symbol(&file, &at("top")).doc, "Top doc.");
    assert_eq!(symbol(&file, &at("MAX")).signature, "MAX");
    assert_eq!(symbol(&file, &at("atop")).signature, "async def atop()");
}

#[test]
fn imports_name_modules_and_their_members() {
    let file = biller();
    assert_eq!(
        edges(&file, MODULE, EdgeKind::Imports),
        vec![
            edge("os", None),
            edge("sys", None),
            edge("util", Some("acme.util")),
            edge("invoice", Some("acme.billing.invoice")),
            edge("Invoice", Some("acme.billing::Invoice")),
            edge("helper", Some("acme.billing::helper")),
            edge("all", Some("acme.all")),
            edge("sibling", Some("acme.billing::sibling")),
            edge("thing", Some("acme.billing.sub::thing")),
            edge("other", Some("acme.up.mod::other")),
            edge("django.db::models", None),
        ]
    );
}

#[test]
fn a_package_of_the_repository_is_found_by_its_top_level_name_only() {
    let file = parse(
        "scripts/run.py",
        "import acme\nimport acmeish\nimport tools.cli as cli\nfrom tools import cli as other\nfrom .shared import x\nfrom . import y\nfrom .. import z\n",
    );
    assert_eq!(
        edges(&file, "scripts.run", EdgeKind::Imports),
        vec![
            edge("acme", Some("acme")),
            edge("acmeish", None),
            edge("cli", Some("tools.cli")),
            edge("cli", Some("tools::cli")),
            edge("x", Some("scripts.shared::x")),
            edge("y", Some("scripts::y")),
        ],
        "a relative import above the root names nothing"
    );
}

#[test]
fn classes_extend_what_their_bases_name() {
    let file = biller();
    assert_eq!(
        edges(&file, &at("Biller"), EdgeKind::Extends),
        vec![
            edge("Base", None),
            edge("Mixin", None),
            edge("Invoice", Some("acme.billing::Invoice")),
        ]
    );
    let local = parse(
        "src/acme/b.py",
        "from acme.a import Base\nclass A(Base): pass\nclass B(A, Generic[T], object, dict): pass\n",
    );
    assert_eq!(
        edges(&local, "acme.b::A", EdgeKind::Extends),
        vec![edge("Base", Some("acme.a::Base"))]
    );
    assert_eq!(
        edges(&local, "acme.b::B", EdgeKind::Extends),
        vec![edge("A", Some("acme.b::A")), edge("Generic", None)],
        "a builtin base is no reference"
    );
}

#[test]
fn calls_cover_self_imports_modules_classes_and_unknown_receivers() {
    let file = biller();
    assert_eq!(
        edges(&file, &at("Biller::__init__"), EdgeKind::Calls),
        vec![
            edge("__init__", None),
            edge("run", Some("acme.billing.biller::Biller::run")),
            edge("go", None),
            edge("helper", Some("acme.billing::helper")),
            edge("Invoice", Some("acme.billing::Invoice")),
            edge("os::path::join", None),
            edge("sys::exit", None),
            edge("run", Some("|~acme::util::run")),
            edge("make", Some("acme.billing.invoice::make")),
            edge("call", None),
            edge(
                "go",
                Some("|acme.billing::sibling::go|acme.billing.sibling::go")
            ),
            edge("thing", Some("acme.billing.sub::thing")),
            edge("django.db::models::Model::objects::get", None),
        ]
    );
    assert_eq!(
        edges(&file, &at("top"), EdgeKind::Calls),
        vec![
            edge("make", Some("acme.billing.biller::Biller::make")),
            edge("top", Some("acme.billing.biller::top")),
        ]
    );
    assert_eq!(
        edges(&file, &at("Biller::run"), EdgeKind::Calls),
        vec![edge("helper", Some("acme.billing::helper"))],
        "what a nested function or a comprehension calls is the function's"
    );
}

#[test]
fn decorators_and_constants_own_what_they_refer_to() {
    let file = biller();
    assert_eq!(
        edges(&file, &at("Biller::make"), EdgeKind::Calls),
        vec![
            edge("tracked", Some("acme.billing.biller::tracked")),
            edge("Biller", Some("acme.billing.biller::Biller")),
        ],
        "a decorator is called with its definition"
    );
    assert_eq!(
        edges(&file, &at("VALUE"), EdgeKind::Calls),
        Vec::new(),
        "a function nobody defined or imported is a builtin"
    );
    let called = parse(
        "src/acme/c.py",
        "def make(): pass\nVALUE = make()\n@make\ndef decorated(): pass\n",
    );
    assert_eq!(
        edges(&called, "acme.c::VALUE", EdgeKind::Calls),
        vec![edge("make", Some("acme.c::make"))]
    );
    assert_eq!(
        edges(&called, "acme.c::decorated", EdgeKind::Calls),
        vec![edge("make", Some("acme.c::make"))]
    );
}

#[test]
fn annotations_are_uses_of_types_the_file_knows() {
    let file = biller();
    assert_eq!(
        edges(&file, &at("Biller::__init__"), EdgeKind::UsesType),
        vec![edge("Invoice", Some("acme.billing::Invoice"))]
    );
    assert_eq!(
        edges(&file, &at("Biller::run"), EdgeKind::UsesType),
        vec![edge("Invoice", Some("acme.billing::Invoice"))],
        "a string is a forward reference and not read"
    );
    assert_eq!(
        edges(&file, &at("top"), EdgeKind::UsesType),
        vec![
            edge("Biller", Some("acme.billing.biller::Biller")),
            edge("Invoice", Some("acme.billing::Invoice"))
        ]
    );
    assert_eq!(
        edges(&file, &at("VALUE"), EdgeKind::UsesType),
        Vec::new(),
        "a builtin is no use of a type of ours"
    );
}

#[test]
fn imports_inside_a_function_and_under_an_if_are_read_as_far_as_they_reach() {
    let file = parse(
        "src/acme/lazy.py",
        "from typing import TYPE_CHECKING\nif TYPE_CHECKING:\n    from acme.a import A\ntry:\n    import acme.b as b\nexcept ImportError:\n    b = None\n\ndef f(x: A):\n    from acme.c import C\n    C()\n    b.go()\n",
    );
    assert_eq!(
        edges(&file, "acme.lazy", EdgeKind::Imports),
        vec![
            edge("typing::TYPE_CHECKING", None),
            edge("A", Some("acme.a::A")),
            edge("b", Some("acme.b")),
        ]
    );
    assert_eq!(
        edges(&file, "acme.lazy::f", EdgeKind::Imports),
        vec![edge("C", Some("acme.c::C"))]
    );
    assert_eq!(
        edges(&file, "acme.lazy::f", EdgeKind::UsesType),
        vec![edge("A", Some("acme.a::A"))],
        "a name imported under an if is bound"
    );
    assert_eq!(
        edges(&file, "acme.lazy::f", EdgeKind::Calls),
        vec![edge("go", Some("acme.b::go"))],
        "an import inside a function binds nothing"
    );
}

#[test]
fn definitions_and_references_resolve_across_files() {
    let mapped = map(&[
        ("src/acme/__init__.py", ""),
        (
            "src/acme/billing/__init__.py",
            "from .invoice import Invoice\n",
        ),
        (
            "src/acme/billing/invoice.py",
            "class Invoice:\n    @staticmethod\n    def make(): return Invoice()\n    def total(self): pass\n",
        ),
        (
            "src/acme/billing/biller.py",
            "import os\nimport acme.billing.invoice\nfrom acme.billing import Invoice\nfrom acme.billing.invoice import Invoice as Direct\nfrom .invoice import Invoice as Sibling\nfrom django.db import models\nclass Biller:\n    def bill(self, i: Invoice):\n        Direct()\n        Sibling.make()\n        acme.billing.invoice.Invoice.make()\n        self.prepare()\n        other.total()\n        i.total()\n        models.Model()\n    def prepare(self): pass\n",
        ),
        (
            "tests/test_biller.py",
            "from acme.billing.biller import Biller\ndef test_it():\n    Biller()\n",
        ),
    ]);
    let bill = "acme.billing.biller::Biller::bill";
    assert_eq!(
        mapped.target(bill, EdgeKind::Calls, "Invoice"),
        Some((
            "acme.billing.invoice::Invoice".to_owned(),
            Resolution::Exact
        )),
        "a class through the alias of an absolute import"
    );
    assert_eq!(
        mapped.target(bill, EdgeKind::Calls, "make"),
        Some((
            "acme.billing.invoice::Invoice::make".to_owned(),
            Resolution::Exact
        )),
        "a static method through a relative import"
    );
    assert_eq!(
        mapped.target(bill, EdgeKind::Calls, "prepare"),
        Some((
            "acme.billing.biller::Biller::prepare".to_owned(),
            Resolution::Exact
        ))
    );
    // a method on a receiver of unknown type is not matched by its name
    assert_eq!(mapped.target(bill, EdgeKind::Calls, "total"), None);
    assert_eq!(
        mapped.target(bill, EdgeKind::UsesType, "Invoice"),
        Some((
            "acme.billing.invoice::Invoice".to_owned(),
            Resolution::ByName
        )),
        "a class re-exported by its package is found by its name"
    );
    assert_eq!(
        mapped.target("tests.test_biller::test_it", EdgeKind::Calls, "Biller"),
        Some(("acme.billing.biller::Biller".to_owned(), Resolution::Exact)),
        "a file outside the package reaches it by its absolute name"
    );
    assert_eq!(
        mapped.target("acme.billing", EdgeKind::Imports, "Invoice"),
        Some((
            "acme.billing.invoice::Invoice".to_owned(),
            Resolution::Exact
        ))
    );
    assert_eq!(
        mapped.target("acme.billing.biller", EdgeKind::Imports, "invoice"),
        Some(("acme.billing.invoice".to_owned(), Resolution::Exact))
    );
}

#[test]
fn nothing_outside_the_repository_is_a_target() {
    let mapped = map(&[
        (
            "src/acme/models.py",
            "class Model:\n    pass\ndef get(): pass\n",
        ),
        (
            "tools/run.py",
            "from django.db import models\nimport os\nmodels.Model()\nos.get()\nclass A(models.Model): pass\n",
        ),
    ]);
    assert_eq!(
        mapped.target("tools.run", EdgeKind::Imports, "django.db::models"),
        None
    );
    assert_eq!(mapped.target("tools.run", EdgeKind::Imports, "os"), None);
    assert_eq!(
        mapped.target("tools.run", EdgeKind::Calls, "django.db::models::Model"),
        None
    );
    assert_eq!(mapped.target("tools.run", EdgeKind::Calls, "os::get"), None);
}

#[test]
fn a_broken_file_does_not_stop_the_extraction() {
    let empty = parse("a.py", "");
    assert_eq!(empty.symbols.len(), 1);
    assert_eq!(empty.symbols[0].kind, SymbolKind::Module);
    let broken = parse(
        "src/acme/b.py",
        "def a():\n    foo(\nclass B:\n    def c(self): pass\nimport\n",
    );
    assert_eq!(broken.symbols[0].kind, SymbolKind::Module);
    assert!(broken.symbols.iter().any(|symbol| symbol.name == "B"));
    let hopeless = parse("src/acme/c.py", "class (:\n  def\n\u{0}\n)))\n");
    assert_eq!(hopeless.symbols[0].kind, SymbolKind::Module);
}

#[test]
fn class_methods_and_interpolated_strings_belong_to_their_definition() {
    let file = parse(
        "src/acme/m.py",
        "def helper(): pass\nclass A:\n    @classmethod\n    def make(cls):\n        return cls.build(f\"{helper()}\")\n    def build(self, text): return text\n",
    );
    assert_eq!(
        edges(&file, "acme.m::A::make", EdgeKind::Calls),
        vec![
            edge("build", Some("acme.m::A::build")),
            edge("helper", Some("acme.m::helper"))
        ]
    );
}

#[test]
fn a_file_with_too_many_symbols_keeps_the_limit_and_says_so() {
    let fits = parse("a.py", &"def f(): pass\n".repeat(SYMBOLS_PER_FILE_MAX - 1));
    assert_eq!(fits.symbols.len(), SYMBOLS_PER_FILE_MAX);
    assert!(!fits.truncated);
    let over = parse("a.py", &"def f(): pass\n".repeat(SYMBOLS_PER_FILE_MAX));
    assert_eq!(over.symbols.len(), SYMBOLS_PER_FILE_MAX);
    assert!(over.truncated);
}

fn parsed_within(
    code: &str,
    timeout: Duration,
) -> Result<nullradix_domain::ParsedFile, ParseError> {
    parsed_in(&PythonRoots::default(), code, timeout)
}

fn parsed_in(
    roots: &PythonRoots,
    code: &str,
    timeout: Duration,
) -> Result<nullradix_domain::ParsedFile, ParseError> {
    TreeSitterParser::with_timeout(timeout).parse(&ParseInput {
        path: "pkg/a.py",
        language: CodeLanguage::Python,
        source: code.as_bytes(),
        packages: &[],
        python_roots: roots,
        workspace: &nullradix_domain::CodeWorkspace::default(),
    })
}

#[test]
fn deeply_nested_source_does_not_exhaust_the_stack() {
    let depth = 5_000;
    let code = format!(
        "def f():\n    x = {}1{}\n    y = {}1{}\n",
        "(".repeat(depth),
        ")".repeat(depth),
        "[".repeat(depth),
        "]".repeat(depth)
    );
    let file = parsed_within(&code, Duration::from_secs(60)).unwrap();
    assert!(file.symbols.iter().any(|symbol| symbol.name == "f"));
    let attributes = format!("def g():\n    {}.m()\n", "a.".repeat(depth));
    let file = parsed_within(&attributes, Duration::from_secs(60)).unwrap();
    assert!(file.symbols.iter().any(|symbol| symbol.name == "g"));
}

#[test]
fn a_parse_or_a_walk_that_takes_too_long_is_given_up() {
    let code = "def f():\n    a = 1\n".repeat(20_000);
    assert!(parsed_within(&code, Duration::ZERO).is_err());
    let nested = format!(
        "def f():\n    x = {}1{}\n",
        "(".repeat(200_000),
        ")".repeat(200_000)
    );
    let started = std::time::Instant::now();
    assert!(parsed_within(&nested, Duration::from_millis(20)).is_err());
    assert!(started.elapsed() < Duration::from_secs(30));
}

#[test]
fn invalid_utf8_is_read_with_replacement_characters() {
    let mut source = b"def caf\xff(): pass\n".to_vec();
    source.extend_from_slice(b"def ok(): pass\n");
    let file = TreeSitterParser::default()
        .parse(&ParseInput {
            path: "a.py",
            language: CodeLanguage::Python,
            source: &source,
            packages: &[],
            python_roots: &PythonRoots::default(),
            workspace: &nullradix_domain::CodeWorkspace::default(),
        })
        .unwrap();
    assert!(file.symbols.iter().any(|symbol| symbol.name == "ok"));
}

fn root(dir: &str, name: &str) -> CodePackage {
    CodePackage {
        dir: dir.to_owned(),
        name: name.to_owned(),
    }
}

#[test]
fn packages_of_one_name_in_two_services_are_never_taken_for_each_other() {
    let roots = [
        root("services/a", "app"),
        root("services/b", "app"),
        root("services/a", "tests"),
        root("services/b", "tests"),
    ];
    let model = "class User:\n    pass\n";
    let mapped = map_in(
        &roots,
        &[
            ("services/a/app/__init__.py", ""),
            ("services/a/app/models.py", model),
            ("services/b/app/__init__.py", ""),
            ("services/b/app/models.py", model),
            (
                "services/b/app/views.py",
                "from app.models import User\ndef index():\n    User()\n",
            ),
            (
                "services/a/app/views.py",
                "from app.models import User\ndef index():\n    User()\n",
            ),
            ("services/a/tests/helpers.py", "def make(): pass\n"),
            ("services/b/tests/helpers.py", "def make(): pass\n"),
            (
                "services/b/tests/test_models.py",
                "from app.models import User\nfrom tests.helpers import make\ndef test_it():\n    User()\n    make()\n",
            ),
            (
                "scripts/run.py",
                "from app.models import User\ndef go():\n    User()\n",
            ),
        ],
    );
    let exact = |path: &str| Some((path.to_owned(), Resolution::Exact));
    for (service, from) in [("b", "services/b/app.views"), ("a", "services/a/app.views")] {
        let user = format!("services/{service}/app.models::User");
        assert_eq!(
            mapped.target(&format!("{from}::index"), EdgeKind::Calls, "User"),
            exact(&user),
            "a call in service {service}"
        );
        assert_eq!(
            mapped.target(from, EdgeKind::Imports, "User"),
            exact(&user),
            "an import in service {service}"
        );
    }
    assert_eq!(
        mapped.target(
            "services/b/tests.test_models::test_it",
            EdgeKind::Calls,
            "make"
        ),
        exact("services/b/tests.helpers::make"),
        "the tests of a service use their own helpers"
    );
    assert_eq!(
        mapped.target(
            "services/b/tests.test_models::test_it",
            EdgeKind::Calls,
            "User"
        ),
        exact("services/b/app.models::User"),
        "and the package of their own service"
    );
    // from outside both services nobody says which package is meant
    assert_eq!(
        mapped.target("scripts.run::go", EdgeKind::Calls, "app.models::User"),
        None
    );
    assert_eq!(
        mapped.target("scripts.run", EdgeKind::Imports, "app.models::User"),
        None
    );
}

#[test]
fn a_name_imported_from_a_package_may_be_a_module_of_it_or_something_it_defines() {
    let mapped = map(&[
        ("src/acme/__init__.py", ""),
        ("src/acme/billing/__init__.py", ""),
        ("src/acme/billing/views.py", "def index(): pass\n"),
        (
            "src/acme/billing/models.py",
            "class Model:\n    @staticmethod\n    def make(): pass\n",
        ),
        (
            "src/acme/billing/handlers.py",
            "import acme.billing.models\nfrom . import views\nfrom acme.billing import views as v\nfrom acme.billing.models import Model\ndef relative():\n    views.index()\ndef absolute():\n    v.index()\ndef defined():\n    Model.make()\ndef chain():\n    acme.billing.models.Model.make()\n",
        ),
    ]);
    let handler = |name: &str| format!("acme.billing.handlers::{name}");
    let view = Some(("acme.billing.views::index".to_owned(), Resolution::Exact));
    assert_eq!(
        mapped.target(&handler("relative"), EdgeKind::Calls, "index"),
        view
    );
    assert_eq!(
        mapped.target(&handler("absolute"), EdgeKind::Calls, "index"),
        view
    );
    let make = Some((
        "acme.billing.models::Model::make".to_owned(),
        Resolution::Exact,
    ));
    assert_eq!(
        mapped.target(&handler("defined"), EdgeKind::Calls, "make"),
        make
    );
    assert_eq!(
        mapped.target(&handler("chain"), EdgeKind::Calls, "make"),
        make,
        "the chain of an import may run through modules into a class"
    );
}

#[test]
fn a_class_below_a_function_has_a_self_of_its_own() {
    let file = parse(
        "src/acme/m.py",
        "class Outer:\n    def helper(self): pass\n    def direct(self):\n        self.helper()\n    def make(self):\n        def closure():\n            self.helper()\n        class Inner:\n            def run(self):\n                self.helper()\n        return Inner\n",
    );
    assert_eq!(
        edges(&file, "acme.m::Outer::direct", EdgeKind::Calls),
        vec![edge("helper", Some("acme.m::Outer::helper"))]
    );
    assert_eq!(
        edges(&file, "acme.m::Outer::make", EdgeKind::Calls),
        vec![
            edge("helper", Some("acme.m::Outer::helper")),
            edge("helper", None)
        ],
        "a closure shares the self of its method, a class of its own does not"
    );
}

#[test]
fn builtin_exceptions_are_no_bases_of_ours() {
    let file = parse(
        "src/acme/errors.py",
        "class Failed(Exception): pass\nclass Bad(ValueError, Base, KeyError): pass\n",
    );
    assert_eq!(
        edges(&file, "acme.errors::Failed", EdgeKind::Extends),
        Vec::new()
    );
    assert_eq!(
        edges(&file, "acme.errors::Bad", EdgeKind::Extends),
        vec![edge("Base", None)]
    );
}

#[test]
fn a_very_long_chain_through_an_import_is_read_in_time_and_names_no_path() {
    let chain = |links: usize| {
        format!(
            "from . import x\n\n\ndef f():\n    x{}.m()\n",
            ".a".repeat(links)
        )
    };
    let started = std::time::Instant::now();
    let long = parsed_within(&chain(60_000), Duration::from_secs(10)).unwrap();
    assert!(started.elapsed() < Duration::from_secs(8));
    let call = long
        .edges
        .iter()
        .find(|edge| edge.target_name == "m")
        .unwrap();
    assert_eq!(call.target_path, None, "no path of an edge is that long");
    let short = parse("src/acme/billing/m.py", &chain(3));
    let path = edges(&short, "acme.billing.m::f", EdgeKind::Calls)[0]
        .1
        .clone()
        .unwrap();
    assert!(path.starts_with("|acme.billing::x::a::a::a::m|"));
    assert!(path.chars().count() <= 1000);
}

#[test]
fn a_pipe_in_a_file_name_does_not_split_a_path() {
    let mapped = map(&[
        ("tools/a|b.py", "def helper(): pass\n"),
        (
            "tools/c|d.py",
            "def local(): pass\ndef go():\n    local()\n",
        ),
        ("tools/e|f/sibling.py", "def go(): pass\n"),
        (
            "tools/e|f/user.py",
            "from . import sibling\ndef run():\n    sibling.go()\n",
        ),
    ]);
    assert_eq!(
        mapped.target("tools.c%7Cd::go", EdgeKind::Calls, "local"),
        Some(("tools.c%7Cd::local".to_owned(), Resolution::Exact))
    );
    assert_eq!(
        mapped.target("tools.e%7Cf.user::run", EdgeKind::Calls, "go"),
        Some(("tools.e%7Cf.sibling::go".to_owned(), Resolution::Exact)),
        "a name with a pipe is one of several alternatives"
    );
}

#[test]
fn a_folder_whose_name_starts_with_a_pipe_is_no_list_of_alternatives() {
    let mapped = map(&[
        ("|odd/helper.py", "def helper(): pass\n"),
        (
            "|odd/user.py",
            "from .helper import helper as h\nfrom . import helper\ndef go():\n    h()\n    helper.helper()\n",
        ),
        ("~odd/helper.py", "def helper(): pass\n"),
        (
            "~odd/user.py",
            "from .helper import helper as h\ndef go():\n    h()\n",
        ),
    ]);
    for (folder, from) in [("%7Codd", "%7Codd.user"), ("%7Eodd", "%7Eodd.user")] {
        assert_eq!(
            mapped.target(&format!("{from}::go"), EdgeKind::Calls, "helper"),
            Some((format!("{folder}.helper::helper"), Resolution::Exact)),
            "{folder}"
        );
    }
    assert_eq!(
        mapped.target("%7Codd.user", EdgeKind::Imports, "helper"),
        Some(("%7Codd.helper::helper".to_owned(), Resolution::Exact)),
        "an import of the folder is found by its path"
    );
}

/// A package whose `__init__` nests `depth` classes, the innermost with a method `run`.
fn nested_classes(depth: usize) -> String {
    let mut code = String::new();
    for level in 1..=depth {
        let _ = writeln!(code, "{}class C{level}:", "    ".repeat(level - 1));
    }
    let _ = writeln!(code, "{}def run(): pass", "    ".repeat(depth));
    code
}

fn chain_call(links: usize) -> String {
    let names: Vec<String> = (1..=links).map(|level| format!("C{level}")).collect();
    format!(
        "import acme\ndef f():\n    acme.{}.run()\n",
        names.join(".")
    )
}

#[test]
fn an_import_chain_is_matched_at_every_split_up_to_the_limit() {
    let at = |links: usize| {
        let mapped = map(&[
            ("src/acme/__init__.py", &nested_classes(links)),
            ("tools/use.py", &chain_call(links)),
        ]);
        mapped.target("tools.use::f", EdgeKind::Calls, "run")
    };
    let inner = |links: usize| {
        let classes: Vec<String> = (1..=links).map(|level| format!("C{level}")).collect();
        format!("acme::{}::run", classes.join("::"))
    };
    for links in [1, 5, 11, 12, 13, 30, PATH_CHAIN_LINKS_MAX] {
        assert_eq!(
            at(links),
            Some((inner(links), Resolution::Exact)),
            "{links} links"
        );
    }
    assert_eq!(
        at(PATH_CHAIN_LINKS_MAX + 1),
        None,
        "past the limit the chain names no path"
    );
    let over = parse("tools/use.py", &chain_call(PATH_CHAIN_LINKS_MAX + 1));
    let call = over.edges.iter().find(|e| e.target_name == "run").unwrap();
    assert_eq!(call.target_path, None);
    let within = parse("tools/use.py", &chain_call(PATH_CHAIN_LINKS_MAX));
    let call = within
        .edges
        .iter()
        .find(|e| e.target_name == "run")
        .unwrap();
    assert!(
        call.target_path
            .as_deref()
            .unwrap()
            .starts_with("|~acme::C1::C2")
    );
}

#[test]
fn a_namespace_package_without_an_init_file_is_local() {
    let files = [
        ("src/acme/__init__.py", ""),
        (
            "src/ns/sub/mod.py",
            "def func(): pass\nclass Thing:\n    pass\n",
        ),
        ("lib/util/helpers.py", "def helper(): pass\n"),
        ("lib/pkg/__init__.py", ""),
        (
            "app/main.py",
            "from ns.sub.mod import func, Thing\nimport lib.util.helpers as h\nfrom lib.util import helpers\nfrom django.db import models\ndef run():\n    func()\n    Thing()\n    h.helper()\n    models.Model()\n",
        ),
        (
            "app/again.py",
            "from lib.util import helpers\ndef run():\n    helpers.helper()\n",
        ),
        (
            "app/third.py",
            "from util import helpers\ndef run():\n    helpers.helper()\n",
        ),
    ];
    let roots = python_roots(files.iter().map(|(path, _)| *path));
    let mapped = map_in(&roots, &files);
    let exact = |path: &str| Some((path.to_owned(), Resolution::Exact));
    let run = "app.main::run";
    assert_eq!(
        mapped.target(run, EdgeKind::Calls, "func"),
        exact("ns.sub.mod::func")
    );
    assert_eq!(
        mapped.target(run, EdgeKind::Calls, "Thing"),
        exact("ns.sub.mod::Thing")
    );
    assert_eq!(
        mapped.target(run, EdgeKind::Calls, "helper"),
        exact("util.helpers::helper")
    );
    assert_eq!(
        mapped.target("app.again::run", EdgeKind::Calls, "helper"),
        exact("util.helpers::helper")
    );
    assert_eq!(
        mapped.target("app.third::run", EdgeKind::Calls, "helper"),
        exact("util.helpers::helper"),
        "the module is the same however the import spells it"
    );
    assert_eq!(
        mapped.target("app.main", EdgeKind::Imports, "func"),
        exact("ns.sub.mod::func")
    );
    assert_eq!(
        mapped.target("app.main", EdgeKind::Imports, "helpers"),
        exact("util.helpers"),
        "a module of a namespace package is found through its package"
    );
    assert_eq!(
        mapped.target(run, EdgeKind::Calls, "django.db::models::Model"),
        None,
        "a package that is none of ours stays outside"
    );
}

#[test]
fn a_type_variable_is_a_type_and_a_constant_stays_one() {
    let source = "from typing import TypeVar\nimport typing as t\nT = TypeVar(\"T\")\nKT = t.TypeVar(\"KT\")\nP = ParamSpec(\"P\")\nKeyT = TypeVar(\"KeyT\")\nItem = typing.TypeVar(\"Item\")\nLIMIT = limit(\"T\")\nMAX = 5\nlower = TypeVar(\"lower\")\n_T = TypeVar(\"_T\")\n_VT_co = TypeVar(\"_VT_co\", covariant=True)\n\n\ndef first(items: list[T], key: KT, name: KeyT, item: Item, other: _T, value: _VT_co) -> T:\n    pass\n";
    let file = parse("src/acme/generic.py", source);
    for (name, kind) in [
        ("T", SymbolKind::Type),
        ("KT", SymbolKind::Type),
        ("P", SymbolKind::Type),
        ("KeyT", SymbolKind::Type),
        ("Item", SymbolKind::Type),
        ("lower", SymbolKind::Type),
        ("_T", SymbolKind::Type),
        ("_VT_co", SymbolKind::Type),
        ("LIMIT", SymbolKind::Const),
        ("MAX", SymbolKind::Const),
    ] {
        assert_eq!(
            symbol(&file, &format!("acme.generic::{name}")).kind,
            kind,
            "{name}"
        );
    }
    let mapped = map(&[("src/acme/generic.py", source)]);
    for name in ["T", "KeyT", "Item", "_T", "_VT_co"] {
        assert_eq!(
            mapped.target("acme.generic::first", EdgeKind::UsesType, name),
            Some((format!("acme.generic::{name}"), Resolution::Exact)),
            "an annotation reaches its type variable {name}"
        );
    }
}

#[test]
fn an_import_resolves_whether_or_not_it_spells_the_folders_in_front_of_a_package() {
    /// What the call of `f` in `app/main.py` leads to, with the files of a package beside it.
    fn call_of_f<'a>(
        package: &[(&'a str, &'a str)],
        main: &'a str,
    ) -> Option<(String, Resolution)> {
        let mut files = package.to_vec();
        files.push(("app/main.py", main));
        let roots = python_roots(files.iter().map(|(path, _)| *path));
        map_in(&roots, &files).target("app.main::run", EdgeKind::Calls, "f")
    }
    let exact = |path: &str| Some((path.to_owned(), Resolution::Exact));
    // a folder of packages: its name is imported when the repository root is on the path
    let classic = [
        ("acme/billing/__init__.py", ""),
        ("acme/billing/x.py", "def f(): pass\n"),
    ];
    for import in ["from acme.billing.x import f", "from billing.x import f"] {
        let main = format!("{import}\ndef run():\n    f()\n");
        assert_eq!(
            call_of_f(&classic, &main),
            exact("billing.x::f"),
            "{import}"
        );
    }
    // a source folder: its name is imported when it is a package of its own
    let lib = [
        ("lib/mypkg/__init__.py", ""),
        ("lib/mypkg/b.py", "def f(): pass\n"),
    ];
    for main in [
        "from mypkg import b\ndef run():\n    b.f()\n",
        "import lib.mypkg.b as spelled\ndef run():\n    spelled.f()\n",
        "from lib.mypkg import b\ndef run():\n    b.f()\n",
    ] {
        assert_eq!(call_of_f(&lib, main), exact("mypkg.b::f"), "{main}");
    }
    let company = [
        ("src/company/product/__init__.py", ""),
        ("src/company/product/x.py", "def f(): pass\n"),
        (
            "app/main.py",
            "import company.product.x as px\nfrom company.product import x\ndef run():\n    px.f()\n    x.f()\n",
        ),
    ];
    let roots = python_roots(company.iter().map(|(path, _)| *path));
    let mapped = map_in(&roots, &company);
    assert_eq!(
        mapped.target("app.main::run", EdgeKind::Calls, "f"),
        exact("product.x::f")
    );
    assert_eq!(
        mapped.target("app.main", EdgeKind::Imports, "x"),
        exact("product.x"),
        "a package in a folder that is none is still local"
    );
}

/// What the call of `name` in `app/main.py` leads to, with the files of a package beside it.
fn resolved<'a>(
    package: &[(&'a str, &'a str)],
    main: &'a str,
    name: &str,
) -> Option<(String, Resolution)> {
    let mut files = package.to_vec();
    files.push(("app/main.py", main));
    let roots = python_roots(files.iter().map(|(path, _)| *path));
    map_in(&roots, &files).target("app.main::run", EdgeKind::Calls, name)
}

#[test]
fn a_package_in_a_folder_that_is_none_is_reached_by_from_and_plain_imports() {
    let exact = |path: &str| Some((path.to_owned(), Resolution::Exact));
    let google = [
        (
            "src/google/cloud/storage/__init__.py",
            "class Client: pass\n",
        ),
        ("src/google/cloud/other.py", "class Thing: pass\n"),
    ];
    for main in [
        "from google.cloud import storage\ndef run():\n    storage.Client()\n",
        "import google.cloud.storage\ndef run():\n    google.cloud.storage.Client()\n",
        "from google.cloud import storage as s\ndef run():\n    s.Client()\n",
    ] {
        assert_eq!(
            resolved(&google, main, "Client"),
            exact("storage::Client"),
            "{main}"
        );
    }
    assert_eq!(
        resolved(
            &google,
            "import google.cloud.storage\ndef run():\n    google.cloud.other.Thing()\n",
            "Thing"
        ),
        None,
        "a name the import did not write is no chain below the module it spells"
    );
}

#[test]
fn imports_that_start_alike_stay_spelled_and_only_the_written_module_is_looked_in() {
    let exact = |path: &str| Some((path.to_owned(), Resolution::Exact));
    let two = [
        (
            "src/google/cloud/storage/__init__.py",
            "class Client: pass\n",
        ),
        (
            "src/google/cloud/bigquery/__init__.py",
            "class Client: pass\n",
        ),
    ];
    for (call, module) in [("storage", "storage"), ("bigquery", "bigquery")] {
        let main = format!(
            "import google.cloud.storage\nimport google.cloud.bigquery\ndef run():\n    google.cloud.{call}.Client()\n"
        );
        assert_eq!(
            resolved(&two, &main, "Client"),
            exact(&format!("{module}::Client")),
            "the later import does not wipe the earlier one: {call}"
        );
    }
    let shadowed = [
        (
            "acme/billing/__init__.py",
            "class x:\n    def f(self): pass\n",
        ),
        ("acme/billing/x.py", "def g(): pass\n"),
    ];
    assert_eq!(
        resolved(
            &shadowed,
            "import acme.billing.x\ndef run():\n    acme.billing.x.f()\n",
            "f"
        ),
        None,
        "the module the import wrote is the one looked in, not a class of its package"
    );
    let classic = [
        ("acme/billing/__init__.py", ""),
        ("acme/billing/x.py", "def f(): pass\n"),
    ];
    for main in [
        "from acme import billing\ndef run():\n    billing.x.f()\n",
        "import acme.billing.x\ndef run():\n    acme.billing.x.f()\n",
        "from acme.billing import x\ndef run():\n    x.f()\n",
    ] {
        assert_eq!(
            resolved(&classic, main, "f"),
            exact("billing.x::f"),
            "{main}"
        );
    }
    let twice = [
        ("lib/mypkg/__init__.py", "def f(): pass\n"),
        ("other/lib/mypkg/__init__.py", "def f(): pass\n"),
    ];
    assert_eq!(
        resolved(
            &twice,
            "from lib import mypkg\ndef run():\n    mypkg.f()\n",
            "lib::mypkg::f"
        ),
        None,
        "two packages fit the spelling, so it names neither"
    );
}

#[test]
fn the_longest_written_module_wins_whatever_the_order_of_the_imports() {
    let exact = |path: &str| Some((path.to_owned(), Resolution::Exact));
    let shadowed = [
        (
            "acme/billing/__init__.py",
            "class x:\n    def f(self): pass\n",
        ),
        ("acme/billing/x.py", "def g(): pass\n"),
    ];
    for imports in [
        "import acme.billing\nimport acme.billing.x\n",
        "import acme.billing.x\nimport acme.billing\n",
    ] {
        let main = format!("{imports}def run():\n    acme.billing.x.f()\n");
        assert_eq!(
            resolved(&shadowed, &main, "f"),
            None,
            "the module is looked in, never the class of its package: {imports}"
        );
    }
    let google = [(
        "src/google/cloud/storage/__init__.py",
        "class Client: pass\n",
    )];
    assert_eq!(
        resolved(
            &google,
            "import google.cloud.storage\nimport google\ndef run():\n    google.cloud.storage.Client()\n",
            "Client"
        ),
        exact("storage::Client"),
        "a bare import of the package keeps what the dotted ones spelled"
    );
}

#[test]
fn only_the_bare_import_of_a_name_keeps_the_modules_the_dotted_ones_spelled() {
    let roots = python_roots(["src/google/cloud/storage/__init__.py"]);
    let calls = |imports: &str, call: &str| {
        let code = format!(
            "{imports}def run():
    {call}()
"
        );
        edges(
            &parse_in(&roots, "app/main.py", &code),
            "app.main::run",
            EdgeKind::Calls,
        )
    };
    let storage = "google.cloud.storage.Client";
    assert_eq!(
        calls(
            "import google.cloud.storage
import google
",
            storage
        ),
        vec![edge("Client", Some("storage::Client"))],
        "the bare import binds the package the dotted ones went below"
    );
    let lone = calls(
        "import google.foo
",
        "google.foo.x",
    );
    assert_eq!(lone, vec![edge("google::foo::x", None)]);
    assert_eq!(
        calls(
            "import google.cloud.storage
import google.foo
",
            "google.foo.x"
        ),
        lone,
        "a module of its own below the name is no bare import of it"
    );
}

fn near_the_size_limit(code: &str) {
    let size = u64::try_from(code.len()).unwrap();
    assert!(
        size * 10 > CODE_FILE_BYTES_MAX * 9 && size <= CODE_FILE_BYTES_MAX,
        "{size} bytes are close to the limit of a file"
    );
}

#[test]
fn a_file_of_tens_of_thousands_of_dotted_imports_of_one_name_is_read_in_time() {
    let roots = python_roots(["src/g/s/__init__.py"]);
    // the calls come first, for the imports would use up the references a file may keep
    let calls = 1000;
    let mut code = String::from(
        "def run():
",
    );
    for number in 0..calls {
        let _ = writeln!(code, "    g.s.m{number}.f()");
    }
    for number in 0..56_000 {
        let _ = writeln!(code, "import g.s.m{number}");
    }
    near_the_size_limit(&code);
    let file = parsed_in(&roots, &code, Duration::from_secs(10)).unwrap();
    let run = position(&file, "pkg.a::run");
    let called: Vec<_> = file
        .edges
        .iter()
        .filter(|edge| edge.from == run && edge.kind == EdgeKind::Calls)
        .collect();
    assert_eq!(called.len(), calls);
    assert_eq!(called[7].target_path.as_deref(), Some("s.m7::f"));
}

#[test]
fn a_file_of_imports_is_read_in_time_whatever_the_number_of_packages() {
    // more roots than a checkout holds, so that a walk over all of them cannot hide
    let mut packages: Vec<CodePackage> = (0..100_000)
        .map(|number| root("vendor", &format!("p{number}")))
        .collect();
    packages.push(root("src/google/cloud", "storage"));
    let roots = PythonRoots::new(packages);
    let code = "import google.cloud.storage.m0\n".repeat(33_000);
    near_the_size_limit(&code);
    let file = parsed_in(&roots, &code, Duration::from_secs(10)).unwrap();
    let module = position(&file, "pkg.a");
    let imports = file
        .edges
        .iter()
        .filter(|edge| edge.from == module && edge.kind == EdgeKind::Imports)
        .count();
    assert!(imports > 0, "the imports are read");
}

#[test]
fn a_folder_with_a_colon_pair_does_not_split_a_chain() {
    let mapped = map(&[
        (
            "x::y/sibling.py",
            "class A:
    class B:
        def run(): pass
",
        ),
        (
            "x::y/user.py",
            "from . import sibling
def go():
    sibling.A.B.run()
",
        ),
    ]);
    assert_eq!(
        mapped.target("x%3A%3Ay.user::go", EdgeKind::Calls, "run"),
        Some(("x%3A%3Ay.sibling::A::B::run".to_owned(), Resolution::Exact))
    );
}
