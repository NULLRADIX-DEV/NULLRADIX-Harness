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
    CodeLanguage, EdgeKind, PythonRoots, Resolution, SYMBOLS_PER_FILE_MAX, SymbolKind,
};
use support::{edge, edges, map, parse, position, symbol};

const BILLER: &str = r"using System;
using System.Collections.Generic;
using Acme.Core;
using Alias = Acme.Billing.Invoice;
using static Acme.Util.Maths;
using Newtonsoft.Json;

namespace Acme.Billing;

/// <summary>Bills things.</summary>
public class Biller<T> : BaseBiller, IBiller where T : class
{
    public const int Max = 5;
    public static readonly Helper Shared = new Helper();
    private readonly Helper _helper = new Helper();
    public string Name { get; set; }

    public Biller(int x) : base(x) { }

    public async Task<Invoice> Bill(Customer c, T extra)
    {
        this.Prepare();
        Prepare();
        _helper.Run();
        Util.Static(1);
        Alias.Make();
        Local(1);
        var inv = new Invoice(c);
        c.Notify();
        void Local(int a) { Inner(); }
        return inv;
    }

    private void Prepare() { }
    public static int operator +(Biller<T> a, Biller<T> b) => 1;
    ~Biller() { }

    public interface INested { void Go(); }
    public enum Kind { A, B }
    public record struct Pt(int X, int Y);
}

public struct Point : IEquatable<Point> { public void Move() { Helper.Do(); } }
public interface IBiller : IDisposable { void Bill(); }
public enum Color { Red, Green }
public record Person(string Name) : Base { public void Hi() { } }
public delegate void Handler(int x);
";

/// Where a type that Biller.cs does not declare may live.
fn in_biller(name: &str) -> String {
    format!("|Acme.Billing::{name}|Acme::{name}|Acme.Core::{name}")
}

/// What a member of Biller may find in its base class, which another file declares.
fn in_base_biller(name: &str) -> String {
    format!(
        "|Acme.Billing::BaseBiller::{name}|Acme::BaseBiller::{name}|Acme.Core::BaseBiller::{name}"
    )
}

/// Where a type that a member of Biller may use lives: its base class, then the namespaces.
fn used_in_biller(name: &str) -> String {
    format!("{}{}", in_base_biller(name), in_biller(name))
}

/// What a member of a type with the base class `Other`, which is in another file, may find.
fn in_other_billing(name: &str) -> String {
    format!("|Acme.Billing::Other::{name}|Acme::Other::{name}|Acme.Billing::{name}|Acme::{name}")
}

/// Where a type may live that a file of `Acme.Billing` without a `using` does not declare.
fn in_billing(name: &str) -> String {
    format!("|Acme.Billing::{name}|Acme::{name}")
}

fn biller() -> nullradix_domain::ParsedFile {
    parse("src/Billing/Biller.cs", BILLER)
}

const MODULE: &str = "src/Billing/Biller";
const NS: &str = "Acme.Billing";

#[test]
fn symbols_cover_namespaces_types_members_and_constants() {
    let file = biller();
    let module = &file.symbols[0];
    assert_eq!(
        (
            module.kind,
            module.name.as_str(),
            module.qualified_name.as_str()
        ),
        (SymbolKind::Module, "Biller", MODULE)
    );
    let expected = [
        (NS.to_owned(), SymbolKind::Namespace),
        (format!("{NS}::Biller"), SymbolKind::Class),
        (format!("{NS}::Biller::Max"), SymbolKind::Const),
        (format!("{NS}::Biller::Shared"), SymbolKind::Const),
        (format!("{NS}::Biller::Biller"), SymbolKind::Method),
        (format!("{NS}::Biller::Bill"), SymbolKind::Method),
        (format!("{NS}::Biller::Prepare"), SymbolKind::Method),
        (format!("{NS}::Biller::operator +"), SymbolKind::Method),
        (format!("{NS}::Biller::~Biller"), SymbolKind::Method),
        (format!("{NS}::Biller::INested"), SymbolKind::Interface),
        (format!("{NS}::Biller::INested::Go"), SymbolKind::Method),
        (format!("{NS}::Biller::Kind"), SymbolKind::Enum),
        (format!("{NS}::Biller::Pt"), SymbolKind::Struct),
        (format!("{NS}::Point"), SymbolKind::Struct),
        (format!("{NS}::Point::Move"), SymbolKind::Method),
        (format!("{NS}::IBiller"), SymbolKind::Interface),
        (format!("{NS}::IBiller::Bill"), SymbolKind::Method),
        (format!("{NS}::Color"), SymbolKind::Enum),
        (format!("{NS}::Person"), SymbolKind::Class),
        (format!("{NS}::Person::Hi"), SymbolKind::Method),
        (format!("{NS}::Handler"), SymbolKind::Type),
    ];
    for (qualified, kind) in expected {
        assert_eq!(symbol(&file, &qualified).kind, kind, "{qualified}");
    }
    for ignored in ["Name", "_helper", "Local", "A", "Red"] {
        assert!(
            !file.symbols.iter().any(|symbol| symbol.name == ignored),
            "{ignored} is no symbol"
        );
    }
}

#[test]
fn nesting_follows_namespaces_and_types() {
    let file = biller();
    let parent = |qualified: &str| symbol(&file, qualified).parent;
    assert_eq!(parent(NS), Some(0));
    assert_eq!(
        parent(&format!("{NS}::Biller")),
        Some(position(&file, NS)),
        "a type hangs below its namespace"
    );
    assert_eq!(
        parent(&format!("{NS}::Biller::INested")),
        Some(position(&file, &format!("{NS}::Biller")))
    );
    assert_eq!(
        parent(&format!("{NS}::Biller::INested::Go")),
        Some(position(&file, &format!("{NS}::Biller::INested")))
    );
    assert_eq!(
        parent(&format!("{NS}::Biller::Pt")),
        Some(position(&file, &format!("{NS}::Biller")))
    );
}

#[test]
fn braced_and_nested_namespaces_are_qualified_by_their_surroundings() {
    let file = parse(
        "Program.cs",
        "namespace A { namespace B.C { class In { } } class Out { } }\nclass Global { }\n",
    );
    assert_eq!(symbol(&file, "A").kind, SymbolKind::Namespace);
    assert_eq!(symbol(&file, "A.B.C").kind, SymbolKind::Namespace);
    assert_eq!(symbol(&file, "A.B.C::In").kind, SymbolKind::Class);
    assert_eq!(symbol(&file, "A::Out").kind, SymbolKind::Class);
    assert_eq!(
        symbol(&file, "Program::Global").kind,
        SymbolKind::Class,
        "a type outside every namespace is named after the file"
    );
    assert_eq!(
        symbol(&file, "A.B.C").parent,
        Some(position(&file, "A")),
        "a nested namespace hangs below the outer one"
    );
}

#[test]
fn lines_signatures_and_docs_are_recorded() {
    let file = biller();
    let class = symbol(&file, &format!("{NS}::Biller"));
    assert_eq!((class.start_line, class.end_line), (11, 41));
    assert_eq!(class.doc, "Bills things.");
    assert_eq!(
        class.signature,
        "public class Biller<T> : BaseBiller, IBiller where T : class"
    );
    let bill = symbol(&file, &format!("{NS}::Biller::Bill"));
    assert_eq!(
        bill.signature,
        "public async Task<Invoice> Bill(Customer c, T extra)"
    );
    assert_eq!(
        symbol(&file, &format!("{NS}::Biller::operator +")).signature,
        "public static int operator +(Biller<T> a, Biller<T> b)"
    );
    assert_eq!(
        symbol(&file, &format!("{NS}::IBiller::Bill")).signature,
        "void Bill()"
    );
    assert_eq!(
        symbol(&file, &format!("{NS}::Biller::Max")).signature,
        "Max = 5"
    );
}

#[test]
fn imports_name_namespaces_and_the_types_aliases_and_static_imports_bring_in() {
    let file = biller();
    assert_eq!(
        edges(&file, MODULE, EdgeKind::Imports),
        vec![
            edge("System", None),
            edge("System.Collections.Generic", None),
            edge("Core", Some("Acme.Core")),
            edge("Invoice", Some("Acme.Billing::Invoice")),
            edge("Maths", Some("Acme.Util::Maths")),
            edge("Newtonsoft.Json", None),
        ]
    );
}

#[test]
fn a_file_with_no_namespace_has_no_local_imports() {
    let file = parse("Program.cs", "using Acme.Core;\nclass Program { }\n");
    assert_eq!(
        edges(&file, "Program", EdgeKind::Imports),
        vec![edge("Acme.Core", None)]
    );
}

#[test]
fn types_extend_and_implement() {
    let file = biller();
    let class = format!("{NS}::Biller");
    assert_eq!(
        edges(&file, &class, EdgeKind::Extends),
        vec![edge("BaseBiller", Some(&in_biller("BaseBiller")))]
    );
    assert_eq!(
        edges(&file, &class, EdgeKind::Implements),
        vec![edge("IBiller", Some("Acme.Billing::IBiller"))],
        "the declared interface is an implemented one"
    );
    assert_eq!(
        edges(&file, &format!("{NS}::Point"), EdgeKind::Implements),
        vec![edge("IEquatable", Some(&in_biller("IEquatable")))]
    );
    assert_eq!(
        edges(&file, &format!("{NS}::IBiller"), EdgeKind::Extends),
        vec![edge("IDisposable", Some(&in_biller("IDisposable")))]
    );
    assert_eq!(
        edges(&file, &format!("{NS}::Person"), EdgeKind::Extends),
        vec![edge("Base", Some(&in_biller("Base")))],
        "a record extends through its primary constructor"
    );
}

#[test]
fn a_base_type_outside_every_namespace_is_known_by_its_name_alone() {
    let file = parse(
        "Program.cs",
        "class Program : Base, IThing { }\nclass Other : System.Object { }\n",
    );
    assert_eq!(
        edges(&file, "Program::Program", EdgeKind::Extends),
        vec![edge("Base", None)]
    );
    assert_eq!(
        edges(&file, "Program::Program", EdgeKind::Implements),
        vec![edge("IThing", None)]
    );
    assert_eq!(
        edges(&file, "Program::Other", EdgeKind::Extends),
        vec![edge("System::Object", None)],
        "a qualified name of another root is external"
    );
}

#[test]
fn calls_cover_this_own_methods_aliases_constructors_and_unknown_receivers() {
    let file = biller();
    assert_eq!(
        edges(&file, &format!("{NS}::Biller::Bill"), EdgeKind::Calls),
        vec![
            edge("Prepare", Some("Acme.Billing::Biller::Prepare")),
            edge("Run", None),
            edge("Static", None),
            edge("Make", Some("Acme.Billing::Invoice::Make")),
            edge("Invoice", Some(&used_in_biller("Invoice"))),
            edge("Notify", None),
            edge("Inner", Some(&in_base_biller("Inner"))),
        ]
    );
    assert_eq!(
        edges(&file, &format!("{NS}::Point::Move"), EdgeKind::Calls),
        vec![edge("Do", None)],
        "a call on a name nothing declares is kept by its method name"
    );
    assert_eq!(
        edges(&file, &format!("{NS}::Biller::Shared"), EdgeKind::Calls),
        vec![edge("Helper", Some(&used_in_biller("Helper")))],
        "an initializer belongs to its constant"
    );
}

#[test]
fn a_call_on_a_type_the_file_declares_is_exact() {
    let file = parse(
        "src/Billing/Tax.cs",
        "namespace Acme.Billing;\npublic static class Rates { public static int Of() => 1; public class Inner { public static void Go() { } } }\npublic class Tax { void M() { Rates.Of(); Rates.Inner.Go(); Acme.Billing.Rates.Of(); Acme.Other.Util.Do(); System.IO.File.Delete(); } }\n",
    );
    assert_eq!(
        edges(&file, "Acme.Billing::Tax::M", EdgeKind::Calls),
        vec![
            edge("Of", Some("Acme.Billing::Rates::Of")),
            edge("Go", Some("Acme.Billing::Rates::Inner::Go")),
            edge("Do", Some("Acme.Other::Util::Do")),
            edge("Delete", None),
        ]
    );
}

#[test]
fn types_in_signatures_fields_and_generics_are_uses_of_types() {
    let file = biller();
    assert_eq!(
        edges(&file, &format!("{NS}::Biller::Bill"), EdgeKind::UsesType),
        vec![
            edge("Task", Some(&used_in_biller("Task"))),
            edge("Invoice", Some(&used_in_biller("Invoice"))),
            edge("Customer", Some(&used_in_biller("Customer"))),
        ],
        "a type parameter is no use of a type"
    );
    let uses = parse(
        "src/Billing/Uses.cs",
        "namespace Acme.Billing;\nclass Uses : Other<Item>\n{\n    List<Item> items;\n    Nested n;\n    class Nested { }\n    void M(object o) { var x = (Item)o; if (o is Item) { } var y = o as Item; var t = typeof(Item); int[] a; Item[]? b; }\n}\n",
    );
    assert_eq!(
        edges(&uses, "Acme.Billing::Uses", EdgeKind::UsesType),
        vec![
            edge("Item", Some(&in_billing("Item"))),
            edge("List", Some(&in_other_billing("List"))),
            edge("Item", Some(&in_other_billing("Item"))),
            edge("Nested", Some("Acme.Billing::Uses::Nested")),
        ]
    );
    assert_eq!(
        edges(&uses, "Acme.Billing::Uses::M", EdgeKind::UsesType),
        vec![edge("Item", Some(&in_other_billing("Item")))]
    );
}

#[test]
fn a_type_that_is_not_ours_is_no_use_of_one_of_ours() {
    let file = parse(
        "Program.cs",
        "class Program { Task t; System.IO.Stream s; void M(Foo f) { } }\n",
    );
    assert_eq!(
        edges(&file, "Program::Program", EdgeKind::UsesType),
        Vec::new(),
        "with no namespace nothing says where Task lives"
    );
    assert_eq!(
        edges(&file, "Program::Program::M", EdgeKind::UsesType),
        Vec::new()
    );
}

#[test]
fn partial_types_may_call_what_another_file_declares() {
    let file = parse(
        "src/Billing/Form.cs",
        "namespace Acme.Billing;\npartial class Form { void Load() { Refresh(); } }\nclass Plain { void M() { Refresh(); } }\n",
    );
    assert_eq!(
        edges(&file, "Acme.Billing::Form::Load", EdgeKind::Calls),
        vec![edge("Refresh", Some("Acme.Billing::Form::Refresh"))]
    );
    assert_eq!(
        edges(&file, "Acme.Billing::Plain::M", EdgeKind::Calls),
        vec![edge("Refresh", None)],
        "an inherited method is not known by its path"
    );
}

#[test]
fn definitions_and_references_resolve_across_files() {
    let mapped = map(&[
        (
            "src/Billing/Invoice.cs",
            "namespace Acme.Billing;\npublic class Invoice { public static Invoice Make() => new Invoice(); public void Total() { } }\n",
        ),
        (
            "src/Core/BaseBiller.cs",
            "namespace Acme.Core;\npublic class BaseBiller { }\npublic interface IBiller { }\n",
        ),
        (
            "src/Billing/Biller.cs",
            "using System;\nusing Acme.Core;\nusing Alias = Acme.Billing.Invoice;\nnamespace Acme.Billing;\npublic class Biller : BaseBiller, IBiller\n{\n    private Invoice _last;\n    public void Bill(Customer c, Item i) { var inv = new Invoice(); Alias.Make(); this.Prepare(); other.Total(); _last.Total(); inv.Total(); Prepare(); }\n    private void Prepare() { }\n}\n",
        ),
        (
            "src/Billing/Item.cs",
            "namespace Acme.Billing;\npublic class Item { }\n",
        ),
    ]);
    let bill = "Acme.Billing::Biller::Bill";
    assert_eq!(
        mapped.target(bill, EdgeKind::Calls, "Invoice"),
        Some(("Acme.Billing::Invoice".to_owned(), Resolution::Exact)),
        "a constructor call finds the class of its namespace"
    );
    assert_eq!(
        mapped.target(bill, EdgeKind::Calls, "Make"),
        Some(("Acme.Billing::Invoice::Make".to_owned(), Resolution::Exact))
    );
    assert_eq!(
        mapped.target(bill, EdgeKind::Calls, "Prepare"),
        Some((
            "Acme.Billing::Biller::Prepare".to_owned(),
            Resolution::Exact
        ))
    );
    // a method on a receiver of unknown type is not matched by its name
    assert_eq!(mapped.target(bill, EdgeKind::Calls, "Total"), None);
    assert_eq!(
        mapped.target(bill, EdgeKind::UsesType, "Item"),
        Some(("Acme.Billing::Item".to_owned(), Resolution::Exact))
    );
    assert_eq!(
        mapped.target(bill, EdgeKind::UsesType, "Customer"),
        None,
        "nobody declares it"
    );
    let class = "Acme.Billing::Biller";
    assert_eq!(
        mapped.target(class, EdgeKind::Extends, "BaseBiller"),
        Some(("Acme.Core::BaseBiller".to_owned(), Resolution::Exact)),
        "a base type brought in by a using of the file is found in that namespace"
    );
    assert_eq!(
        mapped.target(class, EdgeKind::Implements, "IBiller"),
        Some(("Acme.Core::IBiller".to_owned(), Resolution::Exact))
    );
    assert_eq!(
        mapped.target("src/Billing/Biller", EdgeKind::Imports, "Core"),
        Some(("Acme.Core".to_owned(), Resolution::Exact))
    );
    assert_eq!(
        mapped.target("src/Billing/Biller", EdgeKind::Imports, "Invoice"),
        Some(("Acme.Billing::Invoice".to_owned(), Resolution::Exact))
    );
}

#[test]
fn a_type_of_another_language_is_never_a_target() {
    let mapped = map(&[
        ("web/src/failure.ts", "export class Failure { }\n"),
        (
            "src/Billing/Biller.cs",
            "namespace Acme.Billing;\nclass Biller : Failure { }\n",
        ),
    ]);
    assert_eq!(
        mapped.target("Acme.Billing::Biller", EdgeKind::Extends, "Failure"),
        None
    );
}

#[test]
fn nothing_but_the_file_module_comes_out_of_an_empty_or_broken_file() {
    let empty = parse("a.cs", "");
    assert_eq!(empty.symbols.len(), 1);
    assert_eq!(empty.symbols[0].kind, SymbolKind::Module);
    let broken = parse(
        "src/b.cs",
        "namespace Acme;
class A { void M() { Other.Go(; } }
class B { void N() { } }
using ;
",
    );
    assert_eq!(broken.symbols[0].kind, SymbolKind::Module);
    assert_eq!(symbol(&broken, "Acme::A::M").kind, SymbolKind::Method);
    assert_eq!(
        symbol(&broken, "Acme::B::N").kind,
        SymbolKind::Method,
        "what follows an error is still read"
    );
    let hopeless = parse(
        "src/c.cs",
        "namespace Acme { class A { void M( { Other.Go(; } } class B : { }
using ;
",
    );
    assert_eq!(hopeless.symbols[0].kind, SymbolKind::Module);
}

#[test]
fn calls_in_properties_and_interpolated_strings_belong_to_the_type_and_the_member() {
    let file = parse(
        "src/Billing/Props.cs",
        "namespace Acme.Billing;\nclass Props\n{\n    int A => Compute();\n    int B { get { return Other.Run(); } }\n    string Show() => $\"{Format()} and {this.Own()}\";\n    void Own() { }\n}\n",
    );
    assert_eq!(
        edges(&file, "Acme.Billing::Props", EdgeKind::Calls),
        vec![edge("Compute", None), edge("Run", None)],
        "a property has no symbol, its calls are the type's"
    );
    assert_eq!(
        edges(&file, "Acme.Billing::Props::Show", EdgeKind::Calls),
        vec![
            edge("Format", None),
            edge("Own", Some("Acme.Billing::Props::Own"))
        ]
    );
}

#[test]
fn a_file_with_too_many_symbols_keeps_the_limit_and_says_so() {
    let code = |methods: usize| format!("class A {{\n{}}}\n", "void F() {}\n".repeat(methods));
    let fits = parse("a.cs", &code(SYMBOLS_PER_FILE_MAX - 2));
    assert_eq!(fits.symbols.len(), SYMBOLS_PER_FILE_MAX);
    assert!(!fits.truncated);
    let over = parse("a.cs", &code(SYMBOLS_PER_FILE_MAX));
    assert_eq!(over.symbols.len(), SYMBOLS_PER_FILE_MAX);
    assert!(over.truncated);
}

fn parsed_within(
    code: &str,
    timeout: Duration,
) -> Result<nullradix_domain::ParsedFile, ParseError> {
    TreeSitterParser::with_timeout(timeout).parse(&ParseInput {
        path: "a.cs",
        language: CodeLanguage::CSharp,
        source: code.as_bytes(),
        packages: &[],
        python_roots: &PythonRoots::default(),
        workspace: &nullradix_domain::CodeWorkspace::default(),
    })
}

#[test]
fn deeply_nested_source_does_not_exhaust_the_stack() {
    let depth = 5_000;
    let code = format!(
        "class A {{ void F() {{ {}x{} {}1{} }} }}\n",
        "{ ".repeat(depth),
        "}".repeat(depth),
        "(".repeat(depth),
        ")".repeat(depth)
    );
    let file = parsed_within(&code, Duration::from_secs(60)).unwrap();
    assert!(file.symbols.iter().any(|symbol| symbol.name == "F"));
}

#[test]
fn a_parse_or_a_walk_that_takes_too_long_is_given_up() {
    let code = "class A { void F() { int a = 1; } }\n".repeat(20_000);
    assert!(parsed_within(&code, Duration::ZERO).is_err());
    let nested = format!(
        "class A {{ void F() {{ {}1{} }} }}\n",
        "(".repeat(200_000),
        ")".repeat(200_000)
    );
    let started = std::time::Instant::now();
    assert!(parsed_within(&nested, Duration::from_millis(20)).is_err());
    assert!(started.elapsed() < Duration::from_secs(30));
}

#[test]
fn invalid_utf8_is_read_with_replacement_characters() {
    let mut source = b"class Caf\xff { }\n".to_vec();
    source.extend_from_slice(b"class Ok { }\n");
    let file = TreeSitterParser::default()
        .parse(&ParseInput {
            path: "a.cs",
            language: CodeLanguage::CSharp,
            source: &source,
            packages: &[],
            python_roots: &PythonRoots::default(),
            workspace: &nullradix_domain::CodeWorkspace::default(),
        })
        .unwrap();
    assert!(file.symbols.iter().any(|symbol| symbol.name == "Ok"));
}

#[test]
fn a_doc_comment_over_several_lines_gives_its_first_line_of_text() {
    let doc = [
        "/// <summary>",
        "/// Bills things.",
        "/// And more.",
        "/// </summary>",
    ]
    .join("\n");
    let file = parse(
        "a.cs",
        &format!(
            "{doc}\nclass A {{ }}\n// not a doc\nclass B {{ }}\n/// <remarks/>\nclass C {{ }}\n"
        ),
    );
    assert_eq!(symbol(&file, "a::A").doc, "Bills things.");
    assert_eq!(symbol(&file, "a::B").doc, "");
    assert_eq!(symbol(&file, "a::C").doc, "");
}

#[test]
fn only_so_many_outer_namespaces_are_searched_for_a_type() {
    let uses = |depth: usize| {
        let parts = (1..depth)
            .map(|part| format!("n{part}"))
            .collect::<Vec<_>>();
        let inner = format!("n0.{}", parts.join("."));
        let code = format!(
            "namespace n0 {{ class Outer {{ }} }}
namespace {inner} {{ class User {{ Outer o; }} }}
"
        );
        let file = parse("a.cs", &code);
        (
            inner.clone(),
            edges(&file, &format!("{inner}::User"), EdgeKind::UsesType),
        )
    };
    let (_, found) = uses(60);
    assert_eq!(found, vec![edge("Outer", Some("n0::Outer"))]);
    let (inner, beyond) = uses(100);
    let guessed = beyond[0].1.as_deref().unwrap();
    assert!(
        guessed.starts_with(&format!("|{inner}::Outer|")),
        "past the limit the type is only guessed, innermost namespace first"
    );
}

#[test]
fn a_type_of_the_framework_is_not_the_class_of_that_name_in_another_namespace() {
    let mapped = map(&[
        (
            "src/Domain/Task.cs",
            "namespace Acme.Domain;\npublic class Task { }\npublic class Timer { }\n",
        ),
        (
            "src/Billing/Runner.cs",
            "namespace Acme.Billing;\npublic class Runner { public async Task Run(List<int> items) { var t = new Timer(); throw new Exception(); } }\n",
        ),
        (
            "src/Billing/Local.cs",
            "using Acme.Domain;\nnamespace Acme.Billing;\npublic class Local { public Task Make() { return new Timer(); } }\n",
        ),
        (
            "src/Billing/Bills.cs",
            "namespace Acme.Billing;\npublic class Bill { }\n",
        ),
        (
            "src/Billing/Same.cs",
            "namespace Acme.Billing;\npublic class Same { public Bill Of() { return new Bill(); } }\n",
        ),
        (
            "src/Acme/Shared.cs",
            "namespace Acme;\npublic class Shared { }\n",
        ),
        (
            "src/Billing/Outer.cs",
            "namespace Acme.Billing;\npublic class Outer { public Shared Of() { return new Shared(); } }\n",
        ),
    ]);
    let run = "Acme.Billing::Runner::Run";
    assert_eq!(
        mapped.target(run, EdgeKind::UsesType, "Task"),
        None,
        "the Task of the framework is not Acme.Domain.Task"
    );
    assert_eq!(
        mapped.target("Acme.Billing::Runner::Run", EdgeKind::Calls, "Timer"),
        None
    );
    assert_eq!(
        mapped.target("Acme.Billing::Local::Make", EdgeKind::UsesType, "Task"),
        Some(("Acme.Domain::Task".to_owned(), Resolution::Exact)),
        "a using of the file brings in the namespace"
    );
    assert_eq!(
        mapped.target("Acme.Billing::Local::Make", EdgeKind::Calls, "Timer"),
        Some(("Acme.Domain::Timer".to_owned(), Resolution::Exact))
    );
    assert_eq!(
        mapped.target("Acme.Billing::Same::Of", EdgeKind::Calls, "Bill"),
        Some(("Acme.Billing::Bill".to_owned(), Resolution::Exact)),
        "the namespace of the use is searched"
    );
    assert_eq!(
        mapped.target("Acme.Billing::Outer::Of", EdgeKind::Calls, "Shared"),
        Some(("Acme::Shared".to_owned(), Resolution::Exact)),
        "so is the namespace around it"
    );
}

#[test]
fn the_namespaces_a_type_may_live_in_stay_within_the_bounds_of_a_path() {
    let usings = (0..40)
        .map(|number| {
            format!(
                "using Acme.{}{number};
",
                "Long".repeat(40)
            )
        })
        .collect::<Vec<_>>()
        .concat();
    let file = parse(
        "src/a.cs",
        &format!("{usings}namespace Acme.Billing;\nclass A {{ void M() {{ new Thing(); }} }}\n"),
    );
    let calls = edges(&file, "Acme.Billing::A::M", EdgeKind::Calls);
    let path = calls[0].1.as_deref().unwrap();
    assert!(path.chars().count() <= 1000);
    assert!(path.starts_with("|Acme.Billing::Thing|Acme::Thing|"));
    assert!(path.matches('|').count() <= 12);
}

#[test]
fn local_functions_belong_to_their_member_and_usings_of_any_namespace_of_the_file_are_local() {
    let file = parse(
        "src/a.cs",
        "namespace Acme.Billing { class A { void One() { Local(); void Local() { } } void Two() { Local(); } } }\nnamespace Other.Parts { class B { void M() { Make(); } } }\n",
    );
    assert_eq!(
        edges(&file, "Acme.Billing::A::One", EdgeKind::Calls),
        Vec::new(),
        "a local function is no call of a method"
    );
    assert_eq!(
        edges(&file, "Acme.Billing::A::Two", EdgeKind::Calls),
        vec![edge("Local", None)],
        "another member has no such function"
    );
    let imports = parse(
        "src/b.cs",
        "using Other.Parts;\nusing Acme.Billing;\nusing System;\nnamespace Acme.Core { class C { } }\nnamespace Other.Core { class D { } }\n",
    );
    assert_eq!(
        edges(&imports, "src/b", EdgeKind::Imports),
        vec![
            edge("Parts", Some("Other.Parts")),
            edge("Billing", Some("Acme.Billing")),
            edge("System", None)
        ]
    );
}

#[test]
fn nested_pointer_array_nullable_and_tuple_types_are_read_in_linear_time() {
    let tuple = |depth: usize| {
        format!(
            "class A {{ {}B{} f; }}\n",
            "(B, ".repeat(depth),
            ")".repeat(depth)
        )
    };
    let cases = [
        format!("class A {{ B{} f; }}\n", "*".repeat(20_000)),
        format!("class A {{ B{} f; }}\n", "[]".repeat(20_000)),
        "class A { B? f; B*[]? g; }\n".to_owned(),
        format!(
            "class A {{ {}B{} f; }}
",
            "List<".repeat(3_000),
            ">".repeat(3_000)
        ),
        tuple(3_000),
    ];
    for code in cases {
        let started = std::time::Instant::now();
        let file = parsed_within(&code, Duration::from_secs(10))
            .unwrap_or_else(|_| panic!("given up on {} bytes", code.len()));
        assert_eq!(file.symbols[1].name, "A");
        assert!(
            started.elapsed() < Duration::from_secs(8),
            "{:?}",
            started.elapsed()
        );
    }
}

#[test]
fn deeply_nested_braced_namespaces_with_many_type_references_are_read_in_time() {
    let depth = 2_000;
    let fields = (0..50)
        .map(|number| format!("T{number} f{number}; "))
        .collect::<Vec<_>>()
        .concat();
    let code = format!(
        "{}class C {{ {fields}}}{}",
        "namespace a { ".repeat(depth),
        " }".repeat(depth)
    );
    let started = std::time::Instant::now();
    let file = parsed_within(&code, Duration::from_secs(10))
        .unwrap_or_else(|_| panic!("given up on {} bytes", code.len()));
    assert!(file.symbols.iter().any(|symbol| symbol.name == "C"));
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn a_using_inside_a_namespace_comes_before_the_namespaces_around_it() {
    let file = parse(
        "src/a.cs",
        "using Acme.Util;\nnamespace Acme.Billing\n{\n    using Acme.Core;\n    class X : Base { }\n}\n",
    );
    assert_eq!(
        edges(&file, "Acme.Billing::X", EdgeKind::Extends),
        vec![edge(
            "Base",
            Some("|Acme.Billing::Base|Acme.Core::Base|Acme::Base|Acme.Util::Base")
        )]
    );
}

#[test]
fn a_type_of_the_global_namespace_is_found_from_inside_a_namespace() {
    let file = parse(
        "src/g.cs",
        "class Global { }\nnamespace Acme { namespace Billing { class X : Global { } } }\n",
    );
    assert_eq!(
        edges(&file, "Acme.Billing::X", EdgeKind::Extends),
        vec![edge("Global", Some("src/g::Global"))]
    );
}

#[test]
fn a_partial_type_is_searched_in_all_its_parts_and_then_in_the_types_around_it() {
    let mapped = map(&[
        (
            "src/Billing/Outer.cs",
            "namespace Acme.Billing;\npublic partial class Outer\n{\n    static void Draw() { }\n    partial class Inner { void Run() { Draw(); Load(); Own(); Plain(); } }\n    partial class Inner { void Own() { } }\n}\n",
        ),
        (
            "src/Billing/OuterParts.cs",
            "namespace Acme.Billing;\npublic partial class Outer\n{\n    partial class Inner { void Load() { } }\n}\n",
        ),
    ]);
    let run = "Acme.Billing::Outer::Inner::Run";
    let exact = |path: &str| Some((path.to_owned(), Resolution::Exact));
    assert_eq!(
        mapped.target(run, EdgeKind::Calls, "Draw"),
        exact("Acme.Billing::Outer::Draw"),
        "the outer type, when no part of the inner one has it"
    );
    assert_eq!(
        mapped.target(run, EdgeKind::Calls, "Load"),
        exact("Acme.Billing::Outer::Inner::Load"),
        "a part in another file"
    );
    assert_eq!(
        mapped.target(run, EdgeKind::Calls, "Own"),
        exact("Acme.Billing::Outer::Inner::Own"),
        "a part in the same file"
    );
    assert_eq!(mapped.target(run, EdgeKind::Calls, "Plain"), None);
    let file = parse(
        "src/Billing/Outer.cs",
        "namespace Acme.Billing;\npublic partial class Outer\n{\n    static void Draw() { }\n    partial class Inner { void Run() { Draw(); Own(); } }\n    partial class Inner { void Own() { } }\n}\n",
    );
    assert_eq!(
        edges(&file, "Acme.Billing::Outer::Inner::Run", EdgeKind::Calls),
        vec![
            edge(
                "Draw",
                Some("|Acme.Billing::Outer::Inner::Draw|Acme.Billing::Outer::Draw")
            ),
            edge("Own", Some("Acme.Billing::Outer::Inner::Own")),
        ],
        "the parts of a type in a file are taken together"
    );
}

#[test]
fn a_nested_type_of_a_base_class_comes_before_the_types_of_the_namespace() {
    let file = parse(
        "src/Billing/Opts.cs",
        "namespace Acme.Billing;\nclass Options { }\nclass Base { public class Options { } public class Deep { } }\nclass Middle : Base { }\nclass Derived : Middle { Options o; Deep d; Missing m; }\nclass Own : Base { class Options { } Options o; }\nclass Cycle : Cycle { Options c; }\nclass Generic : Base<int> { Options g; }\n",
    );
    let uses = |owner: &str| edges(&file, &format!("Acme.Billing::{owner}"), EdgeKind::UsesType);
    assert_eq!(
        uses("Derived"),
        vec![
            edge("Options", Some("Acme.Billing::Base::Options")),
            edge("Deep", Some("Acme.Billing::Base::Deep")),
            edge("Missing", Some("|Acme.Billing::Missing|Acme::Missing")),
        ],
        "through the base of its base"
    );
    assert_eq!(
        uses("Own"),
        vec![edge("Options", Some("Acme.Billing::Own::Options"))],
        "a nested type of its own hides the one of the base"
    );
    assert_eq!(
        uses("Cycle"),
        vec![edge("Options", Some("Acme.Billing::Options"))],
        "a type that is its own base is looked through once"
    );
    assert_eq!(
        uses("Generic"),
        vec![edge("Options", Some("Acme.Billing::Base::Options"))],
        "a generic base is the type it is made from"
    );
}

#[test]
fn only_so_many_base_types_are_looked_through_for_a_nested_type() {
    let uses = |depth: usize| {
        let mut code =
            String::from("namespace Acme;\nclass Item { }\nclass B0 { public class Item { } }\n");
        for level in 1..depth {
            let _ = writeln!(code, "class B{level} : B{} {{ }}", level - 1);
        }
        let _ = writeln!(code, "class User : B{} {{ Item i; }}", depth - 1);
        let file = parse("src/Bases.cs", &code);
        edges(&file, "Acme::User", EdgeKind::UsesType)
    };
    assert_eq!(uses(10), vec![edge("Item", Some("Acme::B0::Item"))]);
    assert_eq!(
        uses(200),
        Vec::new(),
        "past the limit nothing is claimed, least of all the type of the namespace"
    );
}

#[test]
fn the_base_of_a_type_around_a_nested_one_counts_too() {
    let file = parse(
        "src/Billing/Nest.cs",
        "namespace Acme.Billing\n{\n    class Base { public class Item { } }\n    class Host : Base { class Inner { Item i; } }\n    class Other { Item o; }\n}\n",
    );
    assert_eq!(
        edges(&file, "Acme.Billing::Host::Inner", EdgeKind::UsesType),
        vec![edge("Item", Some("Acme.Billing::Base::Item"))],
        "the base of the type around the nested one"
    );
    assert_eq!(
        edges(&file, "Acme.Billing::Other", EdgeKind::UsesType),
        vec![edge("Item", Some("|Acme.Billing::Item|Acme::Item"))],
        "a type with no such base has none of it"
    );
}

#[test]
fn usings_count_for_their_own_block_and_the_blocks_around_it() {
    let file = parse(
        "src/a.cs",
        "using Acme.Top;\nnamespace Acme.One\n{\n    using Acme.Shared;\n    class P : Base { }\n}\nnamespace Acme.Two\n{\n    class Q : Base { }\n}\nnamespace Acme\n{\n    using Acme.Outer;\n    namespace Mid\n    {\n        using Acme.Inner;\n        namespace Leaf { class R : Base { } }\n    }\n}\n",
    );
    let extends = |class: &str| edges(&file, class, EdgeKind::Extends);
    assert_eq!(
        extends("Acme.One::P"),
        vec![edge(
            "Base",
            Some("|Acme.One::Base|Acme.Shared::Base|Acme::Base|Acme.Top::Base")
        )]
    );
    assert_eq!(
        extends("Acme.Two::Q"),
        vec![edge(
            "Base",
            Some("|Acme.Two::Base|Acme::Base|Acme.Top::Base")
        )],
        "the using of a sibling block is not in view"
    );
    assert_eq!(
        extends("Acme.Mid.Leaf::R"),
        vec![edge(
            "Base",
            Some(
                "|Acme.Mid.Leaf::Base|Acme.Mid::Base|Acme.Inner::Base|Acme::Base|Acme.Outer::Base|Acme.Top::Base"
            )
        )],
        "each block counts after its own namespace, from the inside out"
    );
}

#[test]
fn an_alias_is_seen_by_its_own_block_only() {
    let file = parse(
        "src/b.cs",
        "namespace Acme.A\n{\n    using Alias = Acme.Core.Thing;\n    class U : Alias { }\n}\nnamespace Acme.B\n{\n    class V : Alias { }\n}\nnamespace Acme.C\n{\n    using Alias = Acme.Other.Thing;\n    class W : Alias { }\n}\n",
    );
    assert_eq!(
        edges(&file, "Acme.A::U", EdgeKind::Extends),
        vec![edge("Thing", Some("Acme.Core::Thing"))]
    );
    assert_eq!(
        edges(&file, "Acme.B::V", EdgeKind::Extends),
        vec![edge("Alias", Some("|Acme.B::Alias|Acme::Alias"))]
    );
    assert_eq!(
        edges(&file, "Acme.C::W", EdgeKind::Extends),
        vec![edge("Thing", Some("Acme.Other::Thing"))],
        "another block may use the name for another type"
    );
}

#[test]
fn a_type_parameter_hides_a_type_of_the_same_name_only_where_it_is_declared() {
    let file = parse(
        "src/Billing/Box.cs",
        "namespace Acme.Billing;\nclass T { }\nclass Box<T> : Holder<T> { T value; }\nclass Other\n{\n    T other;\n    void M<T>(T x) { }\n    void N(T y) { }\n    T O<T>() => default;\n    void P<U>() { void Local<T>(T t) { } T after; }\n}\nclass Outer<T> { class Inner { T inner; } }\ndelegate T Make<T>(T t);\nclass Late { T late; }\n",
    );
    let uses = |owner: &str| edges(&file, &format!("Acme.Billing::{owner}"), EdgeKind::UsesType);
    let class_t = vec![edge("T", Some("Acme.Billing::T"))];
    assert_eq!(uses("Box"), Vec::new());
    assert_eq!(uses("Other"), class_t, "outside the generic methods");
    assert_eq!(uses("Other::M"), Vec::new());
    assert_eq!(uses("Other::N"), class_t, "a method without parameters");
    assert_eq!(uses("Other::O"), Vec::new());
    assert_eq!(
        uses("Other::P"),
        class_t,
        "a local function has parameters of its own"
    );
    assert_eq!(
        uses("Outer::Inner"),
        Vec::new(),
        "a type inside a generic one"
    );
    assert_eq!(uses("Make"), Vec::new());
    assert_eq!(uses("Late"), class_t, "another type of the file");
}

#[test]
fn a_folder_whose_name_starts_with_a_mark_is_no_list_of_alternatives() {
    let code = "class A { void M() { B.Go(); } }\nclass B : A { public static void Go() { } }\n";
    let mapped = map(&[("|odd/Thing.cs", code), ("~odd/Thing.cs", code)]);
    for module in ["%7Codd/Thing", "%7Eodd/Thing"] {
        assert_eq!(
            mapped.target(&format!("{module}::A::M"), EdgeKind::Calls, "Go"),
            Some((format!("{module}::B::Go"), Resolution::Exact)),
            "{module}"
        );
        assert_eq!(
            mapped.target(&format!("{module}::B"), EdgeKind::Extends, "A"),
            Some((format!("{module}::A"), Resolution::Exact)),
            "{module}"
        );
    }
}

#[test]
fn a_part_of_a_partial_type_in_another_file_may_hold_the_nested_type() {
    let file = parse(
        "src/Form.cs",
        "namespace Acme;\npartial class Form { Mode m; }\nclass Plain { Mode p; }\nclass Mode { }\nstatic class Helper { public static void Run() { } }\npartial class Form { void Go() { Helper.Run(); } }\n",
    );
    assert_eq!(
        edges(&file, "Acme::Form", EdgeKind::UsesType),
        vec![edge("Mode", Some("|Acme::Form::Mode|Acme::Mode"))],
        "the nested type of another part comes before the one of the namespace"
    );
    assert_eq!(
        edges(&file, "Acme::Plain", EdgeKind::UsesType),
        vec![edge("Mode", Some("Acme::Mode"))],
        "a type that is not partial has no other part"
    );
    assert_eq!(
        edges(&file, "Acme::Form::Go", EdgeKind::Calls),
        vec![edge(
            "Run",
            Some("|Acme::Form::Helper::Run|Acme::Helper::Run")
        )],
        "another part may nest the receiver"
    );
    let unknown = parse(
        "src/Other.cs",
        "namespace Acme;\npartial class Form { Missing m; }\nclass Plain { Missing p; }\n",
    );
    assert_eq!(
        edges(&unknown, "Acme::Form", EdgeKind::UsesType),
        vec![edge("Missing", Some("|Acme::Form::Missing|Acme::Missing"))]
    );
    assert_eq!(
        edges(&unknown, "Acme::Plain", EdgeKind::UsesType),
        vec![edge("Missing", Some("Acme::Missing"))]
    );
}

#[test]
fn a_nested_type_in_another_part_wins_over_the_type_of_the_namespace() {
    let mapped = map(&[
        (
            "src/Form.cs",
            "namespace Acme;\npartial class Form { Mode m; }\nclass Plain { Mode p; }\nclass Mode { }\n",
        ),
        (
            "src/FormParts.cs",
            "namespace Acme;\npartial class Form { enum Mode { Fast } }\n",
        ),
    ]);
    let exact = |path: &str| Some((path.to_owned(), Resolution::Exact));
    assert_eq!(
        mapped.target("Acme::Form", EdgeKind::UsesType, "Mode"),
        exact("Acme::Form::Mode")
    );
    assert_eq!(
        mapped.target("Acme::Plain", EdgeKind::UsesType, "Mode"),
        exact("Acme::Mode")
    );
}

#[test]
fn a_base_class_of_a_partial_type_is_still_told_from_an_interface() {
    let file = parse(
        "src/Form.cs",
        "namespace Acme;\ninterface Shape { }\nclass Base { }\npartial class Outer { class Inner : Base, Shape { } }\n",
    );
    assert_eq!(
        edges(&file, "Acme::Outer::Inner", EdgeKind::Extends),
        vec![edge("Base", Some("|Acme::Outer::Base|Acme::Base"))]
    );
    assert_eq!(
        edges(&file, "Acme::Outer::Inner", EdgeKind::Implements),
        vec![edge("Shape", Some("|Acme::Outer::Shape|Acme::Shape"))]
    );
}

#[test]
fn only_the_first_base_types_of_an_interface_are_looked_through() {
    let uses = |holder: usize| {
        let mut code = String::from("namespace Acme;\nclass Item { }\n");
        for number in 0..20 {
            if number == holder {
                let _ = writeln!(code, "interface B{number} {{ class Item {{ }} }}");
            } else {
                let _ = writeln!(code, "interface B{number} {{ }}");
            }
        }
        let bases: Vec<String> = (0..20).map(|number| format!("B{number}")).collect();
        let _ = writeln!(
            code,
            "interface User : {} {{ Item Get(); }}",
            bases.join(", ")
        );
        let file = parse("src/Wide.cs", &code);
        edges(&file, "Acme::User::Get", EdgeKind::UsesType)
    };
    assert_eq!(uses(15), vec![edge("Item", Some("Acme::B15::Item"))]);
    assert_eq!(
        uses(16),
        Vec::new(),
        "past the limit nothing is claimed, least of all the type of the namespace"
    );
}

#[test]
fn a_hit_behind_a_list_of_base_types_that_was_cut_short_is_not_claimed() {
    // `Wide` lists 20 interfaces, 16 of them are kept; `W0` stands on `Deep`, behind the list
    let uses = |holder: &str| {
        let mut code =
            String::from("namespace Acme;\nclass Item { }\ninterface Deep { class Item { } }\n");
        for number in 0..20 {
            let body = if holder == format!("W{number}") {
                "class Item { }"
            } else {
                ""
            };
            let base = if holder == "Deep" && number == 0 {
                " : Deep"
            } else {
                ""
            };
            let _ = writeln!(code, "interface W{number}{base} {{ {body} }}");
        }
        let wide: Vec<String> = (0..20).map(|number| format!("W{number}")).collect();
        let _ = writeln!(code, "interface Wide : {} {{ }}", wide.join(", "));
        let _ = writeln!(code, "interface User : Wide {{ Item Get(); }}");
        let file = parse("src/Wide.cs", &code);
        edges(&file, "Acme::User::Get", EdgeKind::UsesType)
    };
    assert_eq!(
        uses("W3"),
        vec![edge("Item", Some("Acme::W3::Item"))],
        "a hit among the types that were looked through"
    );
    assert_eq!(
        uses("Deep"),
        Vec::new(),
        "a base type that was left out may hold it before the one found behind the list"
    );
}

#[test]
fn a_nested_type_of_a_base_class_in_another_file_beats_the_type_of_the_namespace() {
    let mapped = map(&[
        (
            "src/Base.cs",
            "namespace Acme;\npublic class Base { public class Options { } public void Draw() { } }\n",
        ),
        ("src/Options.cs", "namespace Acme;\nclass Options { }\n"),
        (
            "src/Derived.cs",
            "namespace Acme;\nclass Derived : Base { Options o; void Run() { Draw(); } }\nclass Plain { Options p; }\n",
        ),
    ]);
    let exact = |path: &str| Some((path.to_owned(), Resolution::Exact));
    assert_eq!(
        mapped.target("Acme::Derived", EdgeKind::UsesType, "Options"),
        exact("Acme::Base::Options")
    );
    assert_eq!(
        mapped.target("Acme::Plain", EdgeKind::UsesType, "Options"),
        exact("Acme::Options"),
        "a type without that base has none of its nested types"
    );
    assert_eq!(
        mapped.target("Acme::Derived::Run", EdgeKind::Calls, "Draw"),
        exact("Acme::Base::Draw"),
        "an inherited method"
    );
}

#[test]
fn the_places_of_a_base_in_another_file_come_before_the_type_the_file_declares() {
    let file = parse(
        "src/Derived.cs",
        "namespace Acme;\nclass Options { }\nclass Derived : Base { Options o; Missing m; }\nclass Chain : Middle { Options c; }\nclass Middle : Elsewhere { }\nclass Face : IOBase { Options f; }\nstruct Plain : Base { Options p; }\n",
    );
    let uses = |owner: &str| edges(&file, &format!("Acme::{owner}"), EdgeKind::UsesType);
    assert_eq!(
        uses("Derived"),
        vec![
            edge("Options", Some("|Acme::Base::Options|Acme::Options")),
            edge("Missing", Some("|Acme::Base::Missing|Acme::Missing")),
        ]
    );
    assert_eq!(
        uses("Chain"),
        vec![edge(
            "Options",
            Some("|Acme::Elsewhere::Options|Acme::Options")
        )],
        "through a base of the file to one that is not"
    );
    assert_eq!(
        uses("Face"),
        vec![edge(
            "Options",
            Some("|Acme::IOBase::Options|Acme::Options")
        )],
        "the first entry of a class may be a class of another file, whatever its name"
    );
    assert_eq!(
        uses("Plain"),
        vec![edge("Options", Some("Acme::Options"))],
        "a struct has no base class"
    );
}

#[test]
fn the_base_types_of_a_type_depend_on_what_lists_them() {
    let file = parse(
        "src/Shapes.cs",
        "namespace Acme;\ninterface IShape { class Mode { } }\nclass Mode { }\nclass Form : Base, IShape { Mode m; }\nclass Face : IShape { Mode f; }\nrecord Rec : IShape { Mode r; }\nstruct Plain : IShape { Mode p; }\nrecord struct Pair : IShape { Mode q; }\ninterface IWide : IShape { Mode Get(); }\n",
    );
    let uses = |owner: &str| edges(&file, &format!("Acme::{owner}"), EdgeKind::UsesType);
    assert_eq!(
        uses("Form"),
        vec![edge("Mode", Some("|Acme::Base::Mode|Acme::Mode"))],
        "only the first entry may be the base class"
    );
    for owner in ["Face", "Rec", "Plain", "Pair"] {
        assert_eq!(
            uses(owner),
            vec![edge("Mode", Some("Acme::Mode"))],
            "{owner}: an interface it lists is no base class and a struct has none"
        );
    }
    assert_eq!(
        uses("IWide::Get"),
        vec![edge("Mode", Some("Acme::IShape::Mode"))],
        "an interface inherits from every one it lists"
    );
}

#[test]
fn a_method_of_an_interface_is_no_inherited_method_of_a_class_or_struct() {
    let file = parse(
        "src/Run.cs",
        "namespace Acme;\ninterface IRun { void Draw() { } }\nclass Outer\n{\n    static void Draw() { }\n    class Inner : IRun { void Go() { Draw(); } }\n    struct Value : IRun { void Go() { Draw(); } }\n    interface IMore : IRun { void Go() { Draw(); } }\n}\n",
    );
    let outer = vec![edge("Draw", Some("Acme::Outer::Draw"))];
    assert_eq!(
        edges(&file, "Acme::Outer::Inner::Go", EdgeKind::Calls),
        outer
    );
    assert_eq!(
        edges(&file, "Acme::Outer::Value::Go", EdgeKind::Calls),
        outer
    );
    assert_eq!(
        edges(&file, "Acme::Outer::IMore::Go", EdgeKind::Calls),
        vec![edge("Draw", Some("Acme::IRun::Draw"))],
        "an interface does inherit the default method of the one it extends"
    );
}

#[test]
fn a_doubt_is_never_dropped_while_the_type_it_doubts_is_claimed() {
    let namespace = format!("Acme.{}", "Long".repeat(125));
    let code = format!(
        "namespace {namespace};\nclass Item {{ }}\nclass Derived : Base {{ Item i; Missing m; }}\n"
    );
    let file = parse("src/Long.cs", &code);
    let found = edges(&file, &format!("{namespace}::Derived"), EdgeKind::UsesType);
    assert_eq!(
        found,
        vec![edge(
            "Missing",
            Some(&format!("|{namespace}::Base::Missing|Acme::Base::Missing"))
        )],
        "no path holds the places of the base and the type, so the type is not claimed"
    );
}

#[test]
fn a_type_is_not_claimed_when_the_places_of_its_base_fill_a_path() {
    let mut usings = String::new();
    for number in 0..8 {
        let _ = writeln!(usings, "    using Acme.Part{number};");
    }
    let code = format!(
        "namespace Acme {{ class Options {{ }} }}\nnamespace Acme.Billing.Services.Internal\n{{\n{usings}    class Derived : Base {{ Options o; }}\n}}\n"
    );
    let file = parse("src/Internal.cs", &code);
    assert_eq!(
        edges(
            &file,
            "Acme.Billing.Services.Internal::Derived",
            EdgeKind::UsesType
        ),
        Vec::new(),
        "twelve places for the base, so the type of the file could be shadowed by any of them"
    );
}

#[test]
fn the_types_of_a_partial_type_come_before_those_of_its_base_types() {
    let file = parse(
        "src/Form.cs",
        "namespace Acme;\npartial class Form : Base { Mode m; }\nclass Base { public class Mode { } }\n",
    );
    assert_eq!(
        edges(&file, "Acme::Form", EdgeKind::UsesType),
        vec![edge("Mode", Some("|Acme::Form::Mode|Acme::Base::Mode"))]
    );
    let mapped = map(&[
        (
            "src/Form.cs",
            "namespace Acme;\npartial class Form : Base { Mode m; }\nclass Base { public class Mode { } }\n",
        ),
        (
            "src/FormParts.cs",
            "namespace Acme;\npartial class Form { enum Mode { Fast } }\n",
        ),
    ]);
    assert_eq!(
        mapped.target("Acme::Form", EdgeKind::UsesType, "Mode"),
        Some(("Acme::Form::Mode".to_owned(), Resolution::Exact))
    );
}

#[test]
fn a_receiver_that_another_part_or_base_may_nest_is_not_claimed() {
    let file = parse(
        "src/Form.cs",
        "namespace Acme;\nstatic class Rates { public static void Of() { } public class Inner { public static void Go() { } } }\npartial class Form { void M() { Rates.Of(); Rates.Inner.Go(); } }\nclass Derived : Base { void M() { Rates.Of(); Rates.Inner.Go(); } }\nclass Plain { void M() { Rates.Of(); Rates.Inner.Go(); } }\n",
    );
    let calls = |owner: &str| edges(&file, &format!("Acme::{owner}::M"), EdgeKind::Calls);
    assert_eq!(
        calls("Form"),
        vec![
            edge("Of", Some("|Acme::Form::Rates::Of|Acme::Rates::Of")),
            edge(
                "Go",
                Some("|Acme::Form::Rates::Inner::Go|Acme::Rates::Inner::Go")
            ),
        ]
    );
    assert_eq!(
        calls("Derived"),
        vec![
            edge("Of", Some("|Acme::Base::Rates::Of|Acme::Rates::Of")),
            edge(
                "Go",
                Some("|Acme::Base::Rates::Inner::Go|Acme::Rates::Inner::Go")
            ),
        ]
    );
    assert_eq!(
        calls("Plain"),
        vec![
            edge("Of", Some("Acme::Rates::Of")),
            edge("Go", Some("Acme::Rates::Inner::Go")),
        ]
    );
}

#[test]
fn the_nested_types_of_a_type_are_out_of_view_in_its_own_list_of_base_types() {
    let file = parse(
        "src/Box.cs",
        "namespace Acme;\nclass Item { }\nclass Box : Item { class Item { } Item inside; }\npartial class Form : Base { }\n",
    );
    assert_eq!(
        edges(&file, "Acme::Box", EdgeKind::Extends),
        vec![edge("Item", Some("Acme::Item"))],
        "its own Item is not the base"
    );
    assert_eq!(
        edges(&file, "Acme::Box", EdgeKind::UsesType),
        vec![edge("Item", Some("Acme::Box::Item"))],
        "but it is the one its members mean"
    );
    assert_eq!(
        edges(&file, "Acme::Form", EdgeKind::Extends),
        vec![edge("Base", Some("Acme::Base"))],
        "a partial type is no place to look for its own base"
    );
}

#[test]
fn an_unqualified_call_looks_in_the_base_types_before_the_types_around() {
    let file = parse(
        "src/Outer.cs",
        "namespace Acme;\nclass Base { protected void Draw() { } }\nclass Outer\n{\n    static void Draw() { }\n    static void Only() { }\n    class Inner : Base { void Run() { Draw(); Only(); } }\n    class Far : Foreign { void Run() { Draw(); Only(); } }\n}\n",
    );
    assert_eq!(
        edges(&file, "Acme::Outer::Inner::Run", EdgeKind::Calls),
        vec![
            edge("Draw", Some("Acme::Base::Draw")),
            edge("Only", Some("Acme::Outer::Only")),
        ]
    );
    assert_eq!(
        edges(&file, "Acme::Outer::Far::Run", EdgeKind::Calls),
        vec![
            edge("Draw", Some("|Acme::Foreign::Draw|Acme::Outer::Draw")),
            edge("Only", Some("|Acme::Foreign::Only|Acme::Outer::Only")),
        ],
        "a base in another file may hold it"
    );
}

#[test]
fn a_local_function_hides_the_method_of_the_same_name() {
    let file = parse(
        "src/Local.cs",
        "namespace Acme;\nclass Host\n{\n    void Draw() { }\n    void Run() { void Draw() { } Draw(); Other(); }\n    void Plain() { Draw(); }\n    void Other() { }\n}\n",
    );
    assert_eq!(
        edges(&file, "Acme::Host::Run", EdgeKind::Calls),
        vec![edge("Other", Some("Acme::Host::Other"))]
    );
    assert_eq!(
        edges(&file, "Acme::Host::Plain", EdgeKind::Calls),
        vec![edge("Draw", Some("Acme::Host::Draw"))]
    );
}

#[test]
fn a_local_function_hides_a_method_only_in_its_own_block_and_the_ones_inside() {
    let file = parse(
        "src/Blocks.cs",
        "namespace Acme;\nclass Host\n{\n    void Draw() { }\n    void Hide() { }\n    void Other() { }\n    void Run()\n    {\n        void Hide() { }\n        { void Draw() { } Draw(); }\n        Other();\n        { Hide(); Draw(); }\n    }\n}\n",
    );
    assert_eq!(
        edges(&file, "Acme::Host::Run", EdgeKind::Calls),
        vec![
            edge("Other", Some("Acme::Host::Other")),
            edge("Draw", Some("Acme::Host::Draw")),
        ],
        "a sibling block does not see the local function, a block inside the one of it does"
    );
}

#[test]
fn a_folder_with_a_colon_pair_does_not_split_a_path() {
    let code = "class A { void M() { B.Go(); } }\nclass B : A { public static void Go() { } }\n";
    let mapped = map(&[("x::y/Thing.cs", code)]);
    assert_eq!(
        mapped.target("x%3A%3Ay/Thing::A::M", EdgeKind::Calls, "Go"),
        Some(("x%3A%3Ay/Thing::B::Go".to_owned(), Resolution::Exact))
    );
}
