#![allow(
    clippy::assert_is_empty,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration tests fail loudly"
)]

mod support;

use nullradix_domain::{CodeWorkspace, EdgeKind, NpmPackage, Resolution, SymbolKind};
use support::{edge, edges, map, map_with, parse, parse_with, position, python_packages, symbol};

const CARD: &str = r#"import React, { useState as pick, type Foo } from './x';
import * as ns from "../y";
import './side';
import axios from 'axios';
export { a, b as c } from './z';
export * from './all';
const m = require('./m');
/** Card doc. */
export class Card extends Base<T> implements I, J {
  private x: Foo = 1;
  constructor(a: Foo) { super(); }
  render(): JSX.Element { this.go(); ns.run(); pick(); new Card(); axios.get(); other.thing(); return <Box prop={1}><ns.Inner /></Box>; }
  go = () => { helper(); }
}
export interface Props extends Base { a: string; m(): void }
export type Alias = Props | Card;
export enum En { A }
export const useThing = (a: Foo): Props => { return helper(a); };
export const VALUE = make(Card);
export function plain<T>(x: T): T { return x; }
function helper(x) { return x; }
export default function Main() {}
namespace Ns { export const q = 1; }
const lazy = () => import('./lazy');
const hidden = 5;
"#;

fn card() -> nullradix_domain::ParsedFile {
    parse("web/src/features/Card.tsx", CARD)
}

const MODULE: &str = "web/src/features/Card";

#[test]
fn symbols_cover_classes_interfaces_functions_types_and_exported_consts() {
    let file = card();
    let module = &file.symbols[0];
    assert_eq!(
        (
            module.kind,
            module.name.as_str(),
            module.qualified_name.as_str()
        ),
        (SymbolKind::Module, "Card", MODULE)
    );
    let expected = [
        ("Card", SymbolKind::Class),
        ("Props", SymbolKind::Interface),
        ("Alias", SymbolKind::Type),
        ("En", SymbolKind::Enum),
        ("useThing", SymbolKind::Function),
        ("VALUE", SymbolKind::Const),
        ("plain", SymbolKind::Function),
        ("helper", SymbolKind::Function),
        ("Main", SymbolKind::Function),
        ("Ns", SymbolKind::Namespace),
        ("lazy", SymbolKind::Function),
    ];
    for (name, kind) in expected {
        assert_eq!(
            symbol(&file, &format!("{MODULE}::{name}")).kind,
            kind,
            "{name}"
        );
    }
    assert_eq!(
        symbol(&file, &format!("{MODULE}::Ns::q")).kind,
        SymbolKind::Const
    );
    assert!(
        !file.symbols.iter().any(|symbol| symbol.name == "hidden"),
        "a constant nobody exports is no symbol"
    );
}

#[test]
fn members_lines_signatures_and_docs_are_recorded() {
    let file = card();
    let card = symbol(&file, &format!("{MODULE}::Card"));
    assert_eq!((card.start_line, card.end_line), (9, 14));
    assert_eq!(card.doc, "Card doc.");
    assert_eq!(card.signature, "class Card extends Base<T> implements I, J");
    let render = symbol(&file, &format!("{MODULE}::Card::render"));
    assert_eq!(render.kind, SymbolKind::Method);
    assert_eq!(render.signature, "render(): JSX.Element");
    assert_eq!(
        render.parent,
        Some(position(&file, &format!("{MODULE}::Card")))
    );
    assert_eq!(
        symbol(&file, &format!("{MODULE}::Card::go")).kind,
        SymbolKind::Method,
        "a field holding an arrow function is a method"
    );
    assert_eq!(
        symbol(&file, &format!("{MODULE}::Props::m")).kind,
        SymbolKind::Method
    );
    assert_eq!(
        symbol(&file, &format!("{MODULE}::useThing")).signature,
        "useThing = (a: Foo): Props =>"
    );
}

#[test]
fn imports_name_modules_and_their_members() {
    let file = card();
    assert_eq!(
        edges(&file, MODULE, EdgeKind::Imports),
        vec![
            edge("React", Some("web/src/features/x::React")),
            edge("useState", Some("web/src/features/x::useState")),
            edge("Foo", Some("web/src/features/x::Foo")),
            edge("y", Some("web/src/y")),
            edge("side", Some("web/src/features/side")),
            edge("axios", None),
            edge("a", Some("web/src/features/z::a")),
            edge("b", Some("web/src/features/z::b")),
            edge("all", Some("web/src/features/all")),
            edge("m", Some("web/src/features/m")),
        ]
    );
    assert_eq!(
        edges(&file, &format!("{MODULE}::lazy"), EdgeKind::Imports),
        vec![edge("lazy", Some("web/src/features/lazy"))]
    );
}

#[test]
fn a_package_import_keeps_its_path_in_the_name_so_no_local_symbol_matches() {
    let file = parse(
        "web/src/a.ts",
        "import { Select } from 'antd';\nimport { z } from 'zod';\nexport const f = () => z.string();\n",
    );
    assert_eq!(
        edges(&file, "web/src/a", EdgeKind::Imports),
        vec![edge("antd::Select", None), edge("zod::z", None)]
    );
    assert_eq!(
        edges(&file, "web/src/a::f", EdgeKind::Calls),
        vec![edge("zod::z::string", None)]
    );
}

#[test]
fn classes_and_interfaces_extend_and_implement() {
    let file = card();
    let class = format!("{MODULE}::Card");
    assert_eq!(
        edges(&file, &class, EdgeKind::Extends),
        vec![edge("Base", None)]
    );
    assert_eq!(
        edges(&file, &class, EdgeKind::Implements),
        vec![edge("I", None), edge("J", None)]
    );
    assert_eq!(
        edges(&file, &format!("{MODULE}::Props"), EdgeKind::Extends),
        vec![edge("Base", None)]
    );
    let local = parse(
        "web/src/b.ts",
        "import { Base } from './base';\nclass Local extends Base implements Contract {}\ninterface Contract {}\n",
    );
    assert_eq!(
        edges(&local, "web/src/b::Local", EdgeKind::Extends),
        vec![edge("Base", Some("web/src/base::Base"))]
    );
    assert_eq!(
        edges(&local, "web/src/b::Local", EdgeKind::Implements),
        vec![edge("Contract", Some("web/src/b::Contract"))]
    );
}

#[test]
fn calls_cover_this_namespaces_imports_constructors_and_elements() {
    let file = card();
    assert_eq!(
        edges(&file, &format!("{MODULE}::Card::render"), EdgeKind::Calls),
        vec![
            edge("go", Some("web/src/features/Card::Card::go")),
            edge("run", Some("web/src/y::run")),
            edge("useState", Some("web/src/features/x::useState")),
            edge("Card", Some("web/src/features/Card::Card")),
            edge("axios::get", None),
            edge("thing", None),
            edge("Inner", Some("web/src/y::Inner")),
        ]
    );
    assert_eq!(
        edges(&file, &format!("{MODULE}::Card::go"), EdgeKind::Calls),
        vec![edge("helper", Some("web/src/features/Card::helper"))]
    );
    assert_eq!(
        edges(&file, &format!("{MODULE}::VALUE"), EdgeKind::Calls),
        Vec::new(),
        "a function nobody declared or imported is a global"
    );
}

#[test]
fn types_in_annotations_and_aliases_are_uses_of_known_types() {
    let file = card();
    assert_eq!(
        edges(&file, &format!("{MODULE}::useThing"), EdgeKind::UsesType),
        vec![
            edge("Foo", Some("web/src/features/x::Foo")),
            edge("Props", Some("web/src/features/Card::Props"))
        ]
    );
    assert_eq!(
        edges(&file, &format!("{MODULE}::Alias"), EdgeKind::UsesType),
        vec![
            edge("Props", Some("web/src/features/Card::Props")),
            edge("Card", Some("web/src/features/Card::Card"))
        ]
    );
    assert_eq!(
        edges(&file, &format!("{MODULE}::Card"), EdgeKind::UsesType),
        vec![edge("Foo", Some("web/src/features/x::Foo"))]
    );
}

#[test]
fn relative_imports_resolve_exactly_and_names_by_name() {
    let mapped = map(&[
        (
            "web/src/shared/Select.tsx",
            "export function Select() { return null; }\nexport const useSelect = () => 1;\n",
        ),
        (
            "web/src/shared/index.ts",
            "export { Select } from './Select';\n",
        ),
        (
            "web/src/features/Card.tsx",
            "import { Select } from '../shared/Select';\nimport { useSelect as pick } from '../shared/Select';\nimport * as shared from '../shared';\nexport class Card { render() { pick(); this.go(); other.unique(); return <Select />; } go() {} }\n",
        ),
        (
            "web/src/features/Other.ts",
            "export class Other { unique() {} }\n",
        ),
    ]);
    let render = "web/src/features/Card::Card::render";
    assert_eq!(
        mapped.target(render, EdgeKind::Calls, "Select"),
        Some((
            "web/src/shared/Select::Select".to_owned(),
            Resolution::Exact
        ))
    );
    assert_eq!(
        mapped.target(render, EdgeKind::Calls, "useSelect"),
        Some((
            "web/src/shared/Select::useSelect".to_owned(),
            Resolution::Exact
        ))
    );
    assert_eq!(
        mapped.target(render, EdgeKind::Calls, "go"),
        Some((
            "web/src/features/Card::Card::go".to_owned(),
            Resolution::Exact
        ))
    );
    // a method on a receiver of unknown type is not matched by its name
    assert_eq!(mapped.target(render, EdgeKind::Calls, "unique"), None);
    // a folder import lands on the index file, which stands for the folder
    assert_eq!(
        mapped.target("web/src/features/Card", EdgeKind::Imports, "shared"),
        Some(("web/src/shared".to_owned(), Resolution::Exact))
    );
    assert_eq!(
        mapped.target("web/src/features/Card", EdgeKind::Imports, "Select"),
        Some((
            "web/src/shared/Select::Select".to_owned(),
            Resolution::Exact
        ))
    );
    assert_eq!(
        mapped.target("web/src/shared", EdgeKind::Imports, "Select"),
        Some((
            "web/src/shared/Select::Select".to_owned(),
            Resolution::Exact
        ))
    );
}

#[test]
fn javascript_files_use_the_same_extraction_with_jsx() {
    let file = parse(
        "app/index.jsx",
        "import Widget from './Widget';\nclass View extends Widget { draw() { this.paint(); } paint() {} }\nfunction start() { return <Widget />; }\nmodule.exports = { start };\n",
    );
    assert_eq!(file.symbols[0].qualified_name, "app");
    assert_eq!(symbol(&file, "app::View").kind, SymbolKind::Class);
    assert_eq!(
        edges(&file, "app::View", EdgeKind::Extends),
        vec![edge("Widget", Some("app/Widget::Widget"))]
    );
    assert_eq!(
        edges(&file, "app::View::draw", EdgeKind::Calls),
        vec![edge("paint", Some("app::View::paint"))]
    );
    assert_eq!(
        edges(&file, "app::start", EdgeKind::Calls),
        vec![edge("Widget", Some("app/Widget::Widget"))]
    );
    let required = parse(
        "lib/a.js",
        "const b = require('./b');\nconst fs = require('fs');\nfunction f() { return import('./c'); }\n",
    );
    assert_eq!(
        edges(&required, "lib/a", EdgeKind::Imports),
        vec![edge("b", Some("lib/b")), edge("fs", None)]
    );
    assert_eq!(
        edges(&required, "lib/a::f", EdgeKind::Imports),
        vec![edge("c", Some("lib/c"))]
    );
}

#[test]
fn plain_typescript_uses_the_typescript_grammar() {
    let file = parse(
        "src/a.ts",
        "export const f = <T,>(x: T): T => x;\nexport abstract class Base { abstract run(): void; }\n",
    );
    assert_eq!(symbol(&file, "src/a::f").kind, SymbolKind::Function);
    assert_eq!(symbol(&file, "src/a::Base").kind, SymbolKind::Class);
}

#[test]
fn calls_inside_template_substitutions_are_seen_also_in_tagged_templates() {
    let file = parse(
        "web/src/t.ts",
        "import { fmt, css } from './u';\nexport function a(x: number) { return `n ${fmt(x)} and ${`${fmt(1)}`} ${other.go()} fmt(0)`; }\nexport const b = () => css`color: ${fmt(2)}; ${pick()}`;\nfunction pick() {}\n",
    );
    assert_eq!(
        edges(&file, "web/src/t::a", EdgeKind::Calls),
        vec![edge("fmt", Some("web/src/u::fmt")), edge("go", None)]
    );
    assert_eq!(
        edges(&file, "web/src/t::b", EdgeKind::Calls),
        vec![
            edge("css", Some("web/src/u::css")),
            edge("fmt", Some("web/src/u::fmt")),
            edge("pick", Some("web/src/t::pick"))
        ]
    );
}

#[test]
fn text_of_a_template_outside_its_substitutions_names_nothing() {
    let file = parse(
        "web/src/t.ts",
        "import { fmt } from './u';\nexport function a() { return `fmt(1) ${1}`; }\nexport function b() { return 'fmt(1)'; }\n",
    );
    assert_eq!(edges(&file, "web/src/t::a", EdgeKind::Calls), Vec::new());
    assert_eq!(edges(&file, "web/src/t::b", EdgeKind::Calls), Vec::new());
}

fn sdk() -> CodeWorkspace {
    CodeWorkspace::new(
        Vec::new(),
        vec![NpmPackage {
            name: "@nullradix/theme-sdk".to_owned(),
            entry: "sdk/theme/src".to_owned(),
            subpaths: vec![("parts".to_owned(), "sdk/theme/src/parts".to_owned())],
        }],
    )
}

#[test]
fn imports_of_an_npm_workspace_package_lead_to_its_source() {
    let file = parse_with(
        &python_packages(),
        &sdk(),
        "web/src/a.tsx",
        "import { useThing } from '@nullradix/theme-sdk';\nimport { Part } from '@nullradix/theme-sdk/parts';\nimport { Hidden } from '@nullradix/theme-sdk/hidden';\nimport React from 'react';\nexport const A = () => { useThing(); return <Part />; };\n",
    );
    assert_eq!(
        edges(&file, "web/src/a", EdgeKind::Imports),
        vec![
            edge("useThing", Some("sdk/theme/src::useThing")),
            edge("Part", Some("sdk/theme/src/parts::Part")),
            edge("@nullradix/theme-sdk/hidden::Hidden", None),
            edge("react", None),
        ]
    );
    assert_eq!(
        edges(&file, "web/src/a::A", EdgeKind::Calls),
        vec![
            edge("useThing", Some("sdk/theme/src::useThing")),
            edge("Part", Some("sdk/theme/src/parts::Part")),
        ]
    );
}

#[test]
fn a_workspace_package_import_is_proven_exact_against_its_source() {
    let mapped = map_with(
        &python_packages(),
        &sdk(),
        &[
            ("sdk/theme/src/index.ts", "export function useThing() {}\n"),
            (
                "sdk/theme/src/parts.tsx",
                "export function Part() { return null; }\n",
            ),
            (
                "web/src/a.tsx",
                "import { useThing } from '@nullradix/theme-sdk';\nimport { Part } from '@nullradix/theme-sdk/parts';\nexport const A = () => { useThing(); return <Part />; };\n",
            ),
        ],
    );
    let exact = |path: &str| Some((path.to_owned(), Resolution::Exact));
    assert_eq!(
        mapped.target("web/src/a::A", EdgeKind::Calls, "useThing"),
        exact("sdk/theme/src::useThing")
    );
    assert_eq!(
        mapped.target("web/src/a::A", EdgeKind::Calls, "Part"),
        exact("sdk/theme/src/parts::Part")
    );
    assert_eq!(
        mapped.target("web/src/a", EdgeKind::Imports, "useThing"),
        exact("sdk/theme/src::useThing")
    );
}
