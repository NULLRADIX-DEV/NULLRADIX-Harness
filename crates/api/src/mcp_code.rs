//! The code tools of the memory MCP server: answers as compact text of at most 8 KiB.

use std::collections::HashMap;
use std::fmt::Write as _;

use nullradix_app::AppError;
use nullradix_app::code_map::invalid_query;
use nullradix_app::code_query::{
    CodeScope, DepsFound, DepsRequest, Mapped, ModulesFound, Outline, ScopeRequest, SymbolDeps,
    SymbolsFound, direction_of, edge_kinds_of, symbol_kinds_of,
};
use nullradix_domain::{
    CodeIndex, Dependency, EdgeEnd, EntryKind, FolderEntry, FoundSymbol, IndexState, ModulesQuery,
    OutlineSymbol, Resolution, SymbolId, SymbolQuery,
};
use serde_json::{Map, Value, json};

use crate::ApiState;
use crate::mcp::{arguments_problem, number_argument, string_schema, text_argument};

/// Bytes an answer has at most, its hint included.
pub(crate) const TEXT_MAX: usize = 8 * 1024;
/// Bytes kept free for the hint at the end of a cut answer.
const HINT_ROOM: usize = 512;
/// Characters of a signature shown in a line.
const SIGNATURE_SHOWN: usize = 160;
/// Characters of a failure the note of a map shows.
const ERROR_SHOWN: usize = 160;

/// Where a call comes from, as its headers say.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Origin<'a> {
    pub run: Option<&'a str>,
    pub session: Option<&'a str>,
}

/// What a code tool answers: its text and a small summary of the data behind it.
pub(crate) struct Answer {
    pub text: String,
    pub data: Value,
}

pub(crate) fn is_code_tool(name: &str) -> bool {
    matches!(
        name,
        "code_overview" | "code_find" | "code_outline" | "code_deps"
    )
}

fn repository_schema() -> Value {
    string_schema(
        "Name of one repository of the project; needed to continue after a cursor when the project has several",
    )
}

fn project_schema() -> Value {
    string_schema(
        "Project key such as ARC, or project id; the project of the run or session when left out",
    )
}

/// The input schemas of the four tools.
pub(crate) fn tools() -> Value {
    let read_only = json!({ "readOnlyHint": true, "openWorldHint": false });
    json!([
        {
            "name": "code_overview",
            "title": "Overview of the code",
            "description": "Lists the folders of the project's repositories as modules, each with \
                the files in it and the folders its code refers to. Start here to find your way \
                around; the answer holds at most 8 KiB and says how to continue.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": project_schema(),
                    "repository": repository_schema(),
                    "after": string_schema("The folder to continue after, from the hint of the answer before")
                },
                "additionalProperties": false
            },
            "annotations": read_only
        },
        {
            "name": "code_find",
            "title": "Find symbols",
            "description": "Finds symbols (types, functions, methods, constants) whose name or \
                qualified name contains the query, exact names first. Returns kind, qualified \
                name, path:line and signature. Prefer this to searching files for a definition.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": string_schema("Part of a name or qualified name, at most 200 characters"),
                    "kind": string_schema("Only symbols of this kind: module, namespace, class, struct, enum, trait, interface, function, method, type, const or impl"),
                    "limit": { "type": "integer", "minimum": 1, "maximum": 200,
                        "description": "Symbols to return, 50 when left out" },
                    "project": project_schema(),
                    "repository": repository_schema()
                },
                "required": ["query"],
                "additionalProperties": false
            },
            "annotations": read_only
        },
        {
            "name": "code_outline",
            "title": "Outline of a file or module",
            "description": "Shows the symbols of a file as a tree with lines and signatures, the \
                files and folders of a folder, or the symbols below a module, namespace or type \
                named by its qualified name.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": string_schema("A file or folder relative to the repository root (. is the root), or the qualified name of a module, namespace or type"),
                    "module": string_schema("The same as path, for a module or namespace"),
                    "after": string_schema("The entry of a folder to continue after, from the hint of the answer before"),
                    "project": project_schema(),
                    "repository": repository_schema()
                },
                "additionalProperties": false
            },
            "annotations": read_only
        },
        {
            "name": "code_deps",
            "title": "References to and from a symbol",
            "description": "Shows what refers to a symbol (in) or what it refers to (out) with \
                path:line. References found only by name, or reached through such a step at depth \
                2 or 3, are marked not proven; calls on a receiver of unknown type are listed apart as name-only and are not proven callers; \
                references to code outside the repository are marked external.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "symbol": string_schema("A name, a qualified name or path:line of the symbol"),
                    "direction": { "type": "string", "enum": ["in", "out", "both"],
                        "description": "in: what refers to it; out: what it refers to; both when left out" },
                    "kinds": { "type": "array", "maxItems": 5,
                        "items": { "type": "string", "enum": ["imports", "calls", "extends", "implements", "uses-type"] },
                        "description": "Only references of these kinds" },
                    "depth": { "type": "integer", "minimum": 1, "maximum": 3,
                        "description": "Steps to follow, 1 when left out" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 200,
                        "description": "References to return, 50 when left out" },
                    "project": project_schema(),
                    "repository": repository_schema()
                },
                "required": ["symbol"],
                "additionalProperties": false
            },
            "annotations": read_only
        }
    ])
}

/// Where an answer goes on for one repository: the entry to continue after, none to start over.
struct Resume {
    repository: String,
    after: Option<String>,
}

/// Lines added to a text while they fit; what does not fit is left out and noted.
struct Page {
    text: String,
    cut: bool,
    /// Repositories whose section found no room.
    dropped: Vec<String>,
    /// Repositories with more to show than this answer holds.
    resume: Vec<Resume>,
}

/// What a hint says when its cursors do not fit the room it has; no cursor is ever cut.
const HINT_TOO_LONG: &str =
    "More follows, but the cursors are too long to show; ask with repository and a narrower path.";

impl Page {
    fn new() -> Self {
        Self {
            text: String::new(),
            cut: false,
            dropped: Vec::new(),
            resume: Vec::new(),
        }
    }

    /// Adds a line unless the text would outgrow its room; false once something was left out.
    fn line(&mut self, line: &str) -> bool {
        if self.cut || self.text.len() + line.len() + 1 > TEXT_MAX - HINT_ROOM {
            self.cut = true;
            return false;
        }
        self.text.push_str(line);
        self.text.push('\n');
        true
    }

    /// Notes that a repository has more to show, from `after` on.
    fn go_on(&mut self, repository: &str, after: Option<String>) {
        self.resume.push(Resume {
            repository: repository.to_owned(),
            after,
        });
    }

    /// How to ask for what this answer leaves out of the repositories; none when nothing is.
    fn follow_up(&self, tool: &str) -> Option<String> {
        let quoted =
            |text: &str| serde_json::to_string(text).unwrap_or_else(|_| String::from("\"\""));
        let mut asks: Vec<String> = Vec::new();
        for resume in &self.resume {
            let mut ask = format!("repository={}", quoted(&resume.repository));
            if let Some(after) = &resume.after {
                ask.push_str(" after=");
                ask.push_str(&quoted(after));
            }
            asks.push(ask);
        }
        asks.extend(
            self.dropped
                .iter()
                .map(|name| format!("repository={}", quoted(name))),
        );
        (!asks.is_empty()).then(|| format!("call {tool} again with {}", asks.join(" or ")))
    }

    /// The text with the hint; a hint that does not fit is replaced, never cut.
    fn finish(mut self, hint: Option<String>) -> String {
        if let Some(hint) = hint {
            let hint = if hint.len() < HINT_ROOM {
                hint
            } else {
                String::from(HINT_TOO_LONG)
            };
            self.text.push_str(&hint);
            self.text.push('\n');
        }
        self.text
    }
}

/// The words that name the repositories an answer had no room for.
fn dropped_words(page: &Page) -> String {
    if page.dropped.is_empty() {
        String::new()
    } else {
        format!(" (no room for {})", page.dropped.join(", "))
    }
}

fn shown(text: &str, max: usize) -> String {
    let flat = text.replace(['\r', '\n'], " ");
    let mut chars = flat.chars();
    let head: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() {
        format!("{head}...")
    } else {
        head
    }
}

/// A word about a map that is missing, being built or broken; none when it is in order.
fn map_note(name: &str, index: Option<&CodeIndex>) -> Option<String> {
    let Some(index) = index else {
        return Some(format!(
            "The code map of {name} is not built yet; the daemon maps a repository after it starts or is added."
        ));
    };
    match index.state() {
        IndexState::Idle if index.record().indexed_at.is_none() => {
            Some(format!("The code map of {name} is not built yet."))
        }
        IndexState::Idle => None,
        IndexState::Indexing => Some(format!(
            "The code map of {name} is being rebuilt; the answer may be old or incomplete."
        )),
        IndexState::Failed => Some(format!(
            "The last indexing of {name} failed ({}); the answer comes from the map before.",
            shown(
                index
                    .record()
                    .last_error
                    .as_deref()
                    .unwrap_or("no reason kept"),
                ERROR_SHOWN
            )
        )),
    }
}

/// Whether a map has anything to answer from.
fn has_map(index: Option<&CodeIndex>) -> bool {
    index.is_some_and(|index| {
        index.state() != IndexState::Idle || index.record().indexed_at.is_some()
    })
}

/// The state words of a repository for the data of an answer.
fn state_word(index: Option<&CodeIndex>) -> &'static str {
    match index.map(CodeIndex::state) {
        None => "missing",
        Some(IndexState::Idle) => "idle",
        Some(IndexState::Indexing) => "indexing",
        Some(IndexState::Failed) => "failed",
    }
}

/// Opens the section of a repository; true when its answers follow, else it is dropped.
fn section<T>(page: &mut Page, scope: &CodeScope, answer: &Mapped<T>) -> bool {
    let name = &answer.repository.name;
    if page.cut {
        page.dropped.push(name.clone());
        return false;
    }
    if scope.repositories.len() > 1 && !page.line(&format!("== {name} ==")) {
        page.dropped.push(name.clone());
        return false;
    }
    if let Some(note) = map_note(name, answer.index.as_ref()) {
        page.line(&note);
    }
    answer.found.is_some() && has_map(answer.index.as_ref())
}

fn omitted_note(page: &mut Page, scope: &CodeScope) {
    if scope.omitted > 0 {
        page.line(&format!(
            "{} more repositories of the project are left out; only the first {} by name are searched.",
            scope.omitted,
            scope.repositories.len()
        ));
    }
}

fn summary<T>(answers: &[Mapped<T>], more: impl Fn(&T) -> bool, page: &Page) -> Value {
    let repositories: Vec<Value> = answers
        .iter()
        .map(|answer| {
            json!({
                "repository": answer.repository.name,
                "map": state_word(answer.index.as_ref()),
                "more": answer.found.as_ref().is_some_and(&more),
                "shown": !page.dropped.contains(&answer.repository.name),
            })
        })
        .collect();
    json!({ "repositories": repositories, "cut": page.cut })
}

pub(crate) fn render_overview(
    scope: &CodeScope,
    answers: &[Mapped<ModulesFound>],
    after: Option<&str>,
) -> Answer {
    let mut page = Page::new();
    for answer in answers {
        if !section(&mut page, scope, answer) {
            continue;
        }
        let Some(found) = &answer.found else {
            continue;
        };
        if found.modules.is_empty() {
            page.line(match after {
                Some(_) => "No folders after that one.",
                None => "The map holds no files.",
            });
            continue;
        }
        let mut last = None;
        let mut all_shown = true;
        for module in &found.modules {
            let mut line = format!(
                "{}  {} files, {} symbols",
                module.folder, module.files, module.symbols
            );
            if !module.depends_on.is_empty() {
                let links: Vec<String> = module
                    .depends_on
                    .iter()
                    .map(|link| format!("{} ({})", link.folder, link.edges))
                    .collect();
                let _ = write!(line, "  -> {}", links.join(", "));
            }
            if !page.line(&line) {
                all_shown = false;
                break;
            }
            last = Some(module.folder.clone());
        }
        if !all_shown || found.more {
            page.go_on(
                &answer.repository.name,
                last.or_else(|| after.map(str::to_owned)),
            );
        }
    }
    omitted_note(&mut page, scope);
    let hint = page.follow_up("code_overview").map(|ask| {
        format!(
            "More folders follow{}: {ask}; code_outline lists the files of one folder.",
            dropped_words(&page)
        )
    });
    Answer {
        data: summary(answers, |found| found.more, &page),
        text: page.finish(hint),
    }
}

pub(crate) fn render_find(
    scope: &CodeScope,
    query: &SymbolQuery,
    answers: &[Mapped<SymbolsFound>],
) -> Answer {
    let mut page = Page::new();
    let mut more = false;
    for answer in answers {
        if !section(&mut page, scope, answer) {
            continue;
        }
        let Some(found) = &answer.found else {
            continue;
        };
        if found.symbols.is_empty() {
            page.line(&format!("No symbol matches {:?}.", query.text));
            continue;
        }
        more |= found.more;
        for symbol in &found.symbols {
            let line = format!(
                "{} {} {}:{}",
                symbol.site.kind.as_str(),
                symbol.site.qualified_name,
                symbol.site.path,
                symbol.site.line
            );
            if !page.line(&line) {
                break;
            }
            if !symbol.signature.is_empty()
                && !page.line(&format!("  {}", shown(&symbol.signature, SIGNATURE_SHOWN)))
            {
                break;
            }
        }
    }
    omitted_note(&mut page, scope);
    let mut hint = (page.cut || more).then(|| {
        String::from(
            "More symbols match; narrow the query, pass kind, or lower limit and ask again.",
        )
    });
    if let Some(ask) = page.follow_up("code_find") {
        let lead = hint.take().unwrap_or_default();
        let names = page.dropped.join(", ");
        hint = Some(format!(
            "{lead} Not shown for lack of room: {names}; {ask}."
        ));
    }
    Answer {
        data: summary(answers, |found| found.more, &page),
        text: page.finish(hint),
    }
}

/// Depth of each symbol below the symbols that are not inside another of the list.
fn depths(symbols: &[OutlineSymbol]) -> HashMap<SymbolId, usize> {
    let mut depth: HashMap<SymbolId, usize> = HashMap::new();
    for symbol in symbols {
        let level = symbol
            .parent
            .and_then(|parent| depth.get(&parent))
            .map_or(0, |parent| parent + 1);
        depth.insert(symbol.id, level);
    }
    depth
}

fn outline_lines(page: &mut Page, symbols: &[OutlineSymbol]) {
    let depth = depths(symbols);
    for symbol in symbols {
        let indent = "  ".repeat(depth.get(&symbol.id).copied().unwrap_or(0));
        let what = if symbol.signature.is_empty() {
            symbol.name.clone()
        } else {
            shown(&symbol.signature, SIGNATURE_SHOWN)
        };
        let line = format!(
            "{indent}{}-{} {} {what}",
            symbol.start_line,
            symbol.end_line,
            symbol.kind.as_str()
        );
        if !page.line(&line) {
            return;
        }
    }
}

/// The entries of a folder; the last one shown, and whether all of them were.
fn folder_lines(page: &mut Page, path: &str, entries: &[FolderEntry]) -> (Option<String>, bool) {
    page.line(&format!("{path}/"));
    let mut last = None;
    for entry in entries {
        let line = match entry.kind {
            EntryKind::Folder => format!(
                "{}/  {} files, {} symbols",
                entry.name, entry.files, entry.symbols
            ),
            EntryKind::File(language) => format!(
                "{}  {} {} symbols",
                entry.name,
                language.as_str(),
                entry.symbols
            ),
        };
        if !page.line(&line) {
            return (last, false);
        }
        last = Some(entry.name.clone());
    }
    (last, true)
}

pub(crate) fn render_outline(
    scope: &CodeScope,
    target: &str,
    after: Option<&str>,
    answers: &[Mapped<Outline>],
) -> Answer {
    let mut page = Page::new();
    let mut narrow = false;
    for answer in answers {
        if !section(&mut page, scope, answer) {
            continue;
        }
        match answer.found.as_ref() {
            None => {}
            Some(Outline::Unknown) => {
                page.line(&format!(
                    "No file, folder or symbol {target:?} in this map."
                ));
            }
            Some(Outline::File {
                path,
                symbols,
                more: cut,
            }) => {
                page.line(&format!("{path}  {} symbols", symbols.len()));
                outline_lines(&mut page, symbols);
                narrow |= *cut || page.cut;
            }
            Some(Outline::Symbol {
                symbol,
                symbols,
                more: cut,
                others,
            }) => {
                page.line(&format!(
                    "{} {} {}:{}",
                    symbol.site.kind.as_str(),
                    symbol.site.qualified_name,
                    symbol.site.path,
                    symbol.site.line
                ));
                if *others > 0 {
                    page.line(&format!(
                        "{others} more symbols of that name exist in other files; code_find lists them."
                    ));
                }
                if symbols.is_empty() {
                    page.line("Nothing is defined below it.");
                }
                outline_lines(&mut page, symbols);
                narrow |= *cut || page.cut;
            }
            Some(Outline::Folder {
                path,
                entries,
                more: cut,
            }) => {
                let (last, all_shown) = folder_lines(&mut page, path, entries);
                if !all_shown || *cut {
                    page.go_on(
                        &answer.repository.name,
                        last.or_else(|| after.map(str::to_owned)),
                    );
                }
            }
        }
    }
    omitted_note(&mut page, scope);
    let mut parts: Vec<String> = Vec::new();
    if let Some(ask) = page.follow_up("code_outline") {
        parts.push(format!(
            "More follows{}: {ask}, with the same path.",
            dropped_words(&page)
        ));
    }
    if narrow {
        parts.push(String::from(
            "The outline is cut; outline a module or type inside the file by its qualified name, or use code_find.",
        ));
    }
    let hint = (!parts.is_empty()).then(|| parts.join(" "));
    Answer {
        data: summary(
            answers,
            |found| match found {
                Outline::File { more, .. }
                | Outline::Folder { more, .. }
                | Outline::Symbol { more, .. } => *more,
                Outline::Unknown => false,
            },
            &page,
        ),
        text: page.finish(hint),
    }
}

/// The mark of a reference that is a guess: found by its name, or reached through such a step.
fn proof_mark(dependency: &Dependency) -> &'static str {
    if dependency.resolution == Some(Resolution::ByName) {
        " [by name, not proven]"
    } else if !dependency.proven && dependency.end != EdgeEnd::NameOnly {
        " [not proven: reached through a by-name step]"
    } else {
        ""
    }
}

/// What a reference leads to, as a line writes it.
fn target_text(dependency: &Dependency) -> String {
    match (&dependency.to, dependency.end) {
        (Some(to), _) => {
            format!(
                "{} ({}:{}){}",
                to.qualified_name,
                to.path,
                to.line,
                proof_mark(dependency)
            )
        }
        (None, EdgeEnd::External) => {
            format!(
                "{} [external]{}",
                dependency.target_name,
                proof_mark(dependency)
            )
        }
        (None, EdgeEnd::NameOnly) => format!(
            ".{} [name-only, receiver type unknown]",
            dependency.target_name
        ),
        (None, _) => format!(
            "{} [unresolved]{}",
            dependency.target_name,
            proof_mark(dependency)
        ),
    }
}

/// One reference as a line: where it is, its kind and the two symbols it joins.
fn dependency_line(dependency: &Dependency, root: SymbolId) -> String {
    let at = format!(
        "{}:{} {}",
        dependency.from.path,
        dependency.line,
        dependency.kind.as_str()
    );
    let toward_root = dependency.to.as_ref().is_some_and(|to| to.id == root);
    let body = if dependency.from.id == root {
        target_text(dependency)
    } else if toward_root && dependency.depth == 1 {
        format!(
            "<- {}{}",
            dependency.from.qualified_name,
            proof_mark(dependency)
        )
    } else {
        format!(
            "{} -> {}",
            dependency.from.qualified_name,
            target_text(dependency)
        )
    };
    if dependency.depth > 1 {
        format!("d{} {at} {body}", dependency.depth)
    } else {
        format!("{at} {body}")
    }
}

fn dependency_section(page: &mut Page, title: &str, root: SymbolId, dependencies: &[&Dependency]) {
    if dependencies.is_empty() {
        return;
    }
    page.line(title);
    for dependency in dependencies {
        if !page.line(&dependency_line(dependency, root)) {
            return;
        }
    }
}

fn render_deps_of(page: &mut Page, found: &SymbolDeps, request: &DepsRequest<'_>, depth: u8) {
    let symbol = &found.symbol;
    page.line(&format!(
        "{} {} {}:{}  direction {}, depth {depth}",
        symbol.site.kind.as_str(),
        symbol.site.qualified_name,
        symbol.site.path,
        symbol.site.line,
        request.direction.as_str()
    ));
    let root = symbol.site.id;
    let by_end = |end: EdgeEnd| -> Vec<&Dependency> {
        found
            .dependencies
            .iter()
            .filter(|dependency| dependency.end == end)
            .collect()
    };
    let referring = by_end(EdgeEnd::Symbol);
    if found.dependencies.is_empty() && found.name_only.is_empty() {
        page.line("No references.");
    }
    dependency_section(page, "References (exact unless marked):", root, &referring);
    dependency_section(
        page,
        "External references:",
        root,
        &by_end(EdgeEnd::External),
    );
    dependency_section(
        page,
        "Name-only references (the receiver type is unknown, so the callee is not proven):",
        root,
        &by_end(EdgeEnd::NameOnly),
    );
    dependency_section(
        page,
        "Unresolved references:",
        root,
        &by_end(EdgeEnd::Unmatched),
    );
    if !found.name_only.is_empty() {
        page.line(
            "Name-only callers (the receiver type is unknown, so they may or may not call it):",
        );
        for caller in &found.name_only {
            let line = format!(
                "{}:{} {} <- {}",
                caller.from.path,
                caller.line,
                caller.kind.as_str(),
                caller.from.qualified_name
            );
            if !page.line(&line) {
                return;
            }
        }
    }
}

pub(crate) fn render_deps(
    scope: &CodeScope,
    request: &DepsRequest<'_>,
    depth: u8,
    answers: &[Mapped<DepsFound>],
) -> Answer {
    let mut page = Page::new();
    let mut more = false;
    for answer in answers {
        if !section(&mut page, scope, answer) {
            continue;
        }
        match answer.found.as_ref() {
            None => {}
            Some(DepsFound::Unknown) => {
                page.line(&format!("No symbol {:?} in this map.", request.symbol));
            }
            Some(DepsFound::Ambiguous(candidates)) => {
                page.line(&format!(
                    "{:?} fits several symbols; ask again with a qualified name or path:line:",
                    request.symbol
                ));
                for symbol in candidates {
                    if !page.line(&candidate_line(symbol)) {
                        break;
                    }
                }
            }
            Some(DepsFound::Found(found)) => {
                more |= found.more || found.name_only_more;
                render_deps_of(&mut page, found, request, depth);
            }
        }
    }
    omitted_note(&mut page, scope);
    let mut hint = if page.cut {
        Some(String::from(
            "The answer is capped at 8 KiB; narrow it with kinds, direction in or out, depth 1, or a repository.",
        ))
    } else {
        more.then(|| {
            String::from(
                "More references exist; raise limit (at most 200), lower depth or pass kinds and ask again.",
            )
        })
    };
    if let Some(ask) = page.follow_up("code_deps") {
        let lead = hint.take().unwrap_or_default();
        let names = page.dropped.join(", ");
        hint = Some(format!(
            "{lead} Not shown for lack of room: {names}; {ask}."
        ));
    }
    Answer {
        data: summary(
            answers,
            |found| matches!(found, DepsFound::Found(found) if found.more || found.name_only_more),
            &page,
        ),
        text: page.finish(hint),
    }
}

fn candidate_line(symbol: &FoundSymbol) -> String {
    format!(
        "{} {} {}:{}",
        symbol.site.kind.as_str(),
        symbol.site.qualified_name,
        symbol.site.path,
        symbol.site.line
    )
}

async fn scope_of(
    state: &ApiState,
    origin: &Origin<'_>,
    arguments: &Map<String, Value>,
) -> Result<CodeScope, AppError> {
    let project = text_argument(arguments, "project")?;
    let repository = text_argument(arguments, "repository")?;
    state
        .code_query
        .scope(&ScopeRequest {
            project: project.as_deref(),
            run: origin.run,
            session: origin.session,
        })
        .await?
        .only(repository.as_deref())
}

/// A limit or depth as the domain checks it: a number out of range is passed on to be refused.
fn limit_argument(arguments: &Map<String, Value>, name: &str) -> Result<Option<u32>, AppError> {
    Ok(number_argument(arguments, name)?.map(|value| u32::try_from(value).unwrap_or(u32::MAX)))
}

fn kinds_text(arguments: &Map<String, Value>) -> Result<Option<String>, AppError> {
    match arguments.get("kinds") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(Value::Array(items)) => {
            let mut words = Vec::with_capacity(items.len());
            for item in items {
                words.push(
                    item.as_str()
                        .ok_or_else(|| arguments_problem("kinds must be strings"))?,
                );
            }
            Ok(Some(words.join(",")))
        }
        Some(_) => Err(arguments_problem("kinds must be a list of strings")),
    }
}

pub(crate) async fn call(
    state: &ApiState,
    origin: &Origin<'_>,
    name: &str,
    arguments: &Map<String, Value>,
) -> Result<Answer, AppError> {
    let scope = scope_of(state, origin, arguments).await?;
    match name {
        "code_overview" => {
            let after = text_argument(arguments, "after")?;
            let query = ModulesQuery::parse(after.as_deref(), None)
                .map_err(|error| invalid_query(&error))?;
            let answers = state.code_query.overview(&scope, &query).await?;
            Ok(render_overview(&scope, &answers, after.as_deref()))
        }
        "code_find" => {
            let text = text_argument(arguments, "query")?
                .ok_or_else(|| arguments_problem("query is required"))?;
            let kinds = symbol_kinds_of(text_argument(arguments, "kind")?.as_deref())?;
            let query = SymbolQuery::parse(&text, kinds, limit_argument(arguments, "limit")?)
                .map_err(|error| invalid_query(&error))?;
            let answers = state.code_query.find(&scope, &query).await?;
            Ok(render_find(&scope, &query, &answers))
        }
        "code_outline" => {
            let target = match text_argument(arguments, "path")? {
                Some(path) => path,
                None => text_argument(arguments, "module")?
                    .ok_or_else(|| arguments_problem("path or module is required"))?,
            };
            let after = text_argument(arguments, "after")?;
            let answers = state
                .code_query
                .outline(&scope, &target, after.as_deref(), None)
                .await?;
            Ok(render_outline(&scope, &target, after.as_deref(), &answers))
        }
        "code_deps" => {
            let symbol = text_argument(arguments, "symbol")?
                .ok_or_else(|| arguments_problem("symbol is required"))?;
            let depth = number_argument(arguments, "depth")?
                .map(|value| u8::try_from(value).unwrap_or(u8::MAX));
            let request = DepsRequest {
                symbol: &symbol,
                pick: None,
                direction: direction_of(text_argument(arguments, "direction")?.as_deref())?,
                kinds: edge_kinds_of(kinds_text(arguments)?.as_deref())?,
                depth,
                limit: limit_argument(arguments, "limit")?,
            };
            let answers = state.code_query.dependencies(&scope, &request).await?;
            Ok(render_deps(&scope, &request, depth.unwrap_or(1), &answers))
        }
        other => Err(arguments_problem(&format!("there is no tool {other}"))),
    }
}

#[cfg(test)]
mod tests;
