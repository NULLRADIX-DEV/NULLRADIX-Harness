#![allow(
    clippy::assert_is_empty,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration tests fail loudly"
)]

mod support;

use std::time::Duration;

use nullradix_app::code_map::{CodeParser, ParseError, ParseInput};
use nullradix_codemap::TreeSitterParser;
use nullradix_domain::{CodeLanguage, EdgeKind, Resolution, SYMBOLS_PER_FILE_MAX, SymbolKind};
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
            edge("Invoice", Some(&in_biller("Invoice"))),
            edge("Notify", None),
            edge("Inner", None),
        ]
    );
    assert_eq!(
        edges(&file, &format!("{NS}::Point::Move"), EdgeKind::Calls),
        vec![edge("Do", None)],
        "a call on a name nothing declares is kept by its method name"
    );
    assert_eq!(
        edges(&file, &format!("{NS}::Biller::Shared"), EdgeKind::Calls),
        vec![edge("Helper", Some(&in_biller("Helper")))],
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
            edge("Task", Some(&in_biller("Task"))),
            edge("Invoice", Some(&in_biller("Invoice"))),
            edge("Customer", Some(&in_biller("Customer"))),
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
            edge("List", Some(&in_billing("List"))),
            edge("Nested", Some("Acme.Billing::Uses::Nested")),
        ]
    );
    assert_eq!(
        edges(&uses, "Acme.Billing::Uses::M", EdgeKind::UsesType),
        vec![edge("Item", Some(&in_billing("Item")))]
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
        python_roots: &[],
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
            python_roots: &[],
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
