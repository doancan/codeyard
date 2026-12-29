//! The API's values as authors use them. One type per `codeyard:api` type; the WebAssembly glue (`wasm.rs`) converts
//! them to and from the generated bindings, and the mock host (`ext-test`) uses them directly.

/// A host call that finishes later (`types.ticket`).
pub type Ticket = u64;

/// A file or folder. Opaque: the same code works on local and SSH folders.
pub type Uri = String;

/// Zero-based line and UTF-16 column, as in JavaScript strings and the Language Server Protocol.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Position {
    pub line: u32,
    pub character: u32,
}

impl Position {
    pub fn new(line: u32, character: u32) -> Position {
        Position { line, character }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Range {
    pub start: Position,
    pub end: Position,
}

impl Range {
    pub fn new(start: Position, end: Position) -> Range {
        Range { start, end }
    }

    /// One line, from column `start` to `end`.
    pub fn line(line: u32, start: u32, end: u32) -> Range {
        Range { start: Position::new(line, start), end: Position::new(line, end) }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextEdit {
    pub range: Range,
    pub new_text: String,
}

impl TextEdit {
    pub fn replace(range: Range, new_text: impl Into<String>) -> TextEdit {
        TextEdit { range, new_text: new_text.into() }
    }
}

/// Colour roles: extensions pick a tone, the theme picks the colour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Tone {
    #[default]
    Neutral,
    Accent,
    Success,
    Warning,
    Danger,
    Muted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DiagnosticSeverity {
    Error,
    Warning,
    Information,
    Hint,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub range: Range,
    pub severity: DiagnosticSeverity,
    pub message: String,
    pub code: Option<String>,
}

impl Diagnostic {
    pub fn new(range: Range, severity: DiagnosticSeverity, message: impl Into<String>) -> Diagnostic {
        Diagnostic { range, severity, message: message.into(), code: None }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    pub uri: Uri,
    pub language: String,
    /// Increases with every change; edits made against an older version are refused.
    pub version: u32,
    pub text: String,
}

/// What happened to a document a [`Context::on_documents`] watch follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DocumentChange {
    /// Opened in an editor, or already open when the watch started.
    Opened,
    /// Edited; debounced, so one event carries the latest version.
    Changed,
    Saved,
}

/// One event of a [`Context::on_documents`] watch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentEvent {
    pub change: DocumentChange,
    pub uri: Uri,
    pub language: String,
    /// As [`Document::version`]: edits made against it apply.
    pub version: u32,
    /// The whole text, when the watch asked for it and the document fits in one call.
    pub text: Option<String>,
}

/// What happened to a file a [`Context::on_files`] watch follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileChange {
    Created,
    Changed,
    Deleted,
}

/// One event of a [`Context::on_files`] watch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEvent {
    pub change: FileChange,
    pub uri: Uri,
}

/// What [`Context::search`](crate::Context::search) looks for (`workspace.search-query`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchQuery {
    pub pattern: String,
    pub regex: bool,
    pub case_sensitive: bool,
    pub whole_word: bool,
    /// Only files matching these globs; empty means every file the extension may read.
    pub include: Vec<String>,
    /// At most this many matches.
    pub max: u32,
}

impl SearchQuery {
    /// A plain-text, case-insensitive search of every file the extension may read, for at most 1000 matches.
    pub fn new(pattern: impl Into<String>) -> SearchQuery {
        SearchQuery { pattern: pattern.into(), regex: false, case_sensitive: false, whole_word: false, include: Vec::new(), max: 1000 }
    }
}

/// A match [`Context::search`](crate::Context::search) found. It spans several lines only for a pattern that holds a line break.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchMatch {
    pub uri: Uri,
    pub range: Range,
    /// The line the match is on, or the lines it spans with `\n` between them; long text is cut around the match.
    pub line: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStat {
    pub is_dir: bool,
    pub size: u64,
    /// Unix milliseconds.
    pub modified: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub provider: String,
    pub label: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Info,
    Warning,
    Error,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PickItem {
    pub label: String,
    pub detail: Option<String>,
    pub picked: bool,
}

impl<S: Into<String>> From<S> for PickItem {
    fn from(label: S) -> PickItem {
        PickItem { label: label.into(), ..PickItem::default() }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PickOptions {
    pub title: Option<String>,
    pub placeholder: Option<String>,
    pub many: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InputOptions {
    pub title: Option<String>,
    pub prompt: Option<String>,
    pub value: Option<String>,
    pub placeholder: Option<String>,
    pub password: bool,
}

impl InputOptions {
    pub fn prompt(prompt: impl Into<String>) -> InputOptions {
        InputOptions { prompt: Some(prompt.into()), ..InputOptions::default() }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatusItem {
    /// Local to the extension.
    pub id: String,
    pub text: String,
    pub tooltip: Option<String>,
    /// A command id to run on click.
    pub command: Option<String>,
    pub tone: Tone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecorationPlace {
    Gutter,
    Line,
    /// Text after the range's end, like an inline hint.
    After,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decoration {
    pub range: Range,
    pub place: DecorationPlace,
    pub tone: Tone,
    pub text: Option<String>,
    pub hover: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FormatOptions {
    pub tab_size: u32,
    pub insert_spaces: bool,
}

/// A code action a provider offers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodeAction {
    /// Passed back to `on_code_action` when chosen and `command` is set.
    pub id: String,
    pub title: String,
    /// Edits per document, applied when chosen.
    pub edits: Vec<(Uri, Vec<TextEdit>)>,
    pub command: Option<String>,
    pub preferred: bool,
    /// The diagnostics this action fixes.
    pub fixes: Vec<Diagnostic>,
}

/// A code lens: clickable text above a line, from `ctx.code_lenses`. A lens without a command is shown once
/// `ctx.resolve_code_lens` gave it one, asked only for lenses on screen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodeLens {
    /// Passed back to `resolve_code_lens`.
    pub id: String,
    /// The lens shows above the range's first line.
    pub range: Range,
    pub command: Option<LensCommand>,
}

impl CodeLens {
    /// A lens on `line` that runs `command` with `args` when clicked: the extension's own command (local or full id), a
    /// dependency's full id, or a `core:` command the manifest lists in `permissions.commands`.
    pub fn new(line: u32, title: impl Into<String>, command: impl Into<String>, args: serde_json::Value) -> CodeLens {
        let command = LensCommand { title: title.into(), command: command.into(), args };
        CodeLens { id: String::new(), range: Range::line(line, 0, 0), command: Some(command) }
    }

    /// A lens on `line` whose title and command come later, from `resolve_code_lens` (for work worth doing only for
    /// lenses on screen).
    pub fn unresolved(line: u32, id: impl Into<String>) -> CodeLens {
        CodeLens { id: id.into(), range: Range::line(line, 0, 0), command: None }
    }
}

/// What a code lens shows and runs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LensCommand {
    pub title: String,
    pub command: String,
    /// The command's argument, as its handler receives it.
    pub args: serde_json::Value,
}

/// An inlay hint: short text shown at the end of its line, such as a type, from `ctx.inlay_hints`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InlayHint {
    pub position: Position,
    pub label: String,
    pub tooltip: Option<String>,
}

impl InlayHint {
    pub fn new(position: Position, label: impl Into<String>) -> InlayHint {
        InlayHint { position, label: label.into(), tooltip: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeKind {
    Light,
    Dark,
    HighContrastLight,
    HighContrastDark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Macos,
    Linux,
    Windows,
}

/// What the extension runs in (`env.info`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Env {
    pub codeyard_version: String,
    pub api_version: String,
    /// The interface language, such as `en` or `tr`.
    pub language: String,
    pub theme: ThemeKind,
    pub platform: Platform,
    /// The workspace is on an SSH host.
    pub remote: bool,
    pub workspace_trusted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

/// An HTTPS request (`net.fetch`). Build one with [`Request::get`](crate::net::Request::get) and friends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub timeout_ms: Option<u32>,
}

/// A program to run (`process.spawn`). Build one with [`Command::new`](crate::process::Command::new).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProcessCommand {
    /// A name from `run`, or a path inside the package.
    pub program: String,
    pub args: Vec<String>,
    /// Defaults to the first workspace folder.
    pub cwd: Option<Uri>,
    pub env: Vec<(String, String)>,
    pub stdin: Option<Vec<u8>>,
}

/// What a hover provider describes (`responses.hover`), shown next to the language server's under the extension's
/// name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hover {
    /// Markdown; Codeyard shows it as plain text.
    pub contents: String,
    /// The range described; the word at the position when none.
    pub range: Option<Range>,
}

impl Hover {
    pub fn new(contents: impl Into<String>) -> Hover {
        Hover { contents: contents.into(), range: None }
    }
}

/// The icon a completion item shows, as in the Language Server Protocol (`responses.completion-kind`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CompletionKind {
    #[default]
    Text,
    Method,
    Function,
    Constructor,
    Field,
    Variable,
    Class,
    Interface,
    Module,
    Property,
    Unit,
    Value,
    Enum,
    Keyword,
    Snippet,
    Color,
    File,
    Reference,
    Folder,
    EnumMember,
    Constant,
    Struct,
    Event,
    Operator,
    TypeParameter,
}

/// A completion a provider offers (`responses.completion-item`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CompletionItem {
    /// Shown in the list, and inserted when `insert_text` is none.
    pub label: String,
    pub kind: CompletionKind,
    /// One line shown next to the label, such as a type.
    pub detail: Option<String>,
    /// Markdown shown beside the list while the item is selected.
    pub documentation: Option<String>,
    pub insert_text: Option<String>,
    /// `insert_text` is a snippet: `$1`, `${1:default}` and `$0` are tab stops.
    pub snippet: bool,
    /// The text replaced; the word before the cursor when none.
    pub range: Option<Range>,
    /// More edits made when the item is chosen, such as an import.
    pub additional_edits: Vec<TextEdit>,
    /// Matched against what the user typed; the label when none.
    pub filter_text: Option<String>,
    /// Orders items that match equally well; the label when none.
    pub sort_text: Option<String>,
}

impl CompletionItem {
    pub fn new(label: impl Into<String>, kind: CompletionKind) -> CompletionItem {
        CompletionItem { label: label.into(), kind, ..CompletionItem::default() }
    }
}

/// A completion provider's answer (`responses.completion-list`). A `Vec<CompletionItem>` converts into one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CompletionList {
    pub items: Vec<CompletionItem>,
    /// More typing changes the answer: Codeyard asks again as the user types, instead of only filtering.
    pub incomplete: bool,
}

impl From<Vec<CompletionItem>> for CompletionList {
    fn from(items: Vec<CompletionItem>) -> CompletionList {
        CompletionList { items, incomplete: false }
    }
}
