//! The settings that are only set in the file, for the reference (`settings_docs`) and for the suggestions while editing the
//! file (`settings_schema`).

/// Settings not shown in the Settings page but valid in `settings.jsonc`: (key, value format, default, description).
pub const FILE_ONLY: &[(&str, &str, &str, &str)] = &[
    ("theme", "theme id or `auto`", "`auto`", "Colour theme; `auto` follows the system light/dark setting. Picked with the theme picker (⌘K ⌘T)."),
    ("editor.rulers", "list of columns", "`[]`", "Draw vertical rulers at these columns, e.g. `[80, 120]`."),
    (
        "workbench.statusBar.hidden",
        "list of entry ids",
        "`[]`",
        "Status bar entries left out of the bar; set by right-clicking the bar (or *View: Choose Status Bar Items…*) and cleared by *View: Show All Status Bar Items*. Built-in ids: `remote`, `git.branch`, `git.sync`, `problems`, `ports`, `profile`, `languageServer.progress`, `rust`, `rust.features`, `testing.continuous`, `webPreview`, `terminal`, `data.path`, `editor.position`, `editor.indentation`, `editor.encoding`, `editor.eol`, `editor.language`; an extension's entry is hidden by its id, `publisher.name.item`.",
    ),
    ("files.exclude", "list of globs", "`[]`", "Hide matching paths from the explorer and from file lists, e.g. `[\"**/node_modules\"]`."),
    (
        "explorer.fileNesting.patterns",
        "object of pattern → file names",
        "built-in rules (see the user guide)",
        "Which files the explorer lists under another file when `explorer.fileNesting.enabled` is on, added to the built-in rules. The key is a file name or a pattern with one `*`; the value is a comma-separated list of names (or a list of texts) in the same folder, where `${capture}` stands for the text the `*` matched, e.g. `{ \"*.c\": \"${capture}.h\" }`. An entry replaces the built-in rule with the same key; `false` removes it. A file is nested under one parent only (the first matching rule wins). Names are case-sensitive.",
    ),
    ("search.exclude", "list of globs", "`[]`", "Skip matching paths in Find in Files."),
    (
        "testing.coverageFiles",
        "list of paths or globs",
        "`[\"lcov.info\", \"coverage/lcov.info\", \"coverage.out\"]`",
        "Coverage reports *Test: Toggle Coverage* reads, relative to the folder: LCOV (`SF`/`DA`) or Go's `-coverprofile`. `*`, `?` and `**` match; entries outside the folder are ignored. Reports over 32 MB are not read. Nothing is run to make them, except by *Test: Run All Tests with Coverage*.",
    ),
    (
        "localHistory.exclude",
        "list of globs",
        "`[]`",
        "Files Local History does not copy, added to the built-in list: `.env` and `.env.*` (not `.env.example` or `.env.sample`), `*.pem`, `*.key`, `*.p12`, `*.pfx`, `id_rsa*`, `id_ed25519*`, `id_ecdsa*`, `*.kdbx`, `.netrc`, `.npmrc`, `.pypirc`, `credentials*.json` and `*.tfstate`. A pattern without `/` matches a file or folder name, one with `/` a run of folders and the file at its end (`config/*.secret.yaml`). Case is ignored. Copies that already exist of a file that matches are deleted the next time it is saved. Only your own settings file counts; a folder's setting is ignored.",
    ),
    (
        "compare.folders.ignore",
        "list of globs",
        "`[\".git\", \"node_modules\", \"target\"]`",
        "Names and paths *Compare: Folders…* leaves out on both sides (gitignore syntax).",
    ),
    ("workbench.startupEditor", "string", "`welcome`", "Alias of `window.startup`, kept for settings imported from another editor."),
    (
        "editor.codeActionsOnSave",
        "object",
        "`{}`",
        "Code actions to run on save before formatting, e.g. `{ \"source.organizeImports\": \"explicit\" }`; each gives up after 2 s.",
    ),
    ("files.associations", "object of glob → language", "`{}`", "Force a language mode for matching files, e.g. `{ \"*.tpl\": \"html\" }`."),
    (
        "editor.formatters",
        "object of language → formatter",
        "`{}`",
        "Who formats a language: `\"lsp\"` or the id of an extension that formats it, e.g. `{ \"toml\": \"you.taplo\" }`. Without an entry the language server formats, or else the only extension that formats the language.",
    ),
    (
        "terminal.profiles.macos",
        "object of name → profile",
        "`{}`",
        "Profiles for terminals on macOS: `{ \"zsh\": { \"path\": \"/bin/zsh\", \"args\": [\"-l\"], \"env\": { … }, \"color\": \"info\" } }`; `args` replace the login flag, `color` is accent, success, warning, danger, info or muted. Needs a trusted folder in a project file.",
    ),
    (
        "terminal.commands",
        "list of commands",
        "`[]`",
        "Commands kept for a quick start, e.g. `[\"claude\", \"codex\"]`: each is at the top of the New Terminal menu (and *Terminal: Run Saved Command…*) and opens a terminal that runs it in the shell, so aliases work, locally or on the SSH host. *Terminal: Save Command…* adds one. Needs a trusted folder in a project file.",
    ),
    (
        "terminal.commandsToSkipShell",
        "list of command ids",
        "`[]`",
        "While a terminal has the focus, function keys, Ctrl+letter and Alt+letter go to the program in it. The commands listed here keep their shortcut there, e.g. `[\"workbench.quickOpen\", \"debug.start\"]` (ids as in `keybindings.jsonc`). Only your own settings are read.",
    ),
    ("terminal.profiles.linux", "object of name → profile", "`{}`", "Profiles for terminals on Linux (also SSH hosts), like `terminal.profiles.macos`."),
    ("terminal.profiles.windows", "object of name → profile", "`{}`", "Profiles for terminals on Windows, like `terminal.profiles.macos`."),
    (
        "ports.rules",
        "object of port or range → rule",
        "`{}`",
        "Label, protocol (`http`, `https`, `tcp`) and detection behaviour (`notify`, `silent`, `openBrowser`, `ignore`) per forwarded port, e.g. `{ \"3000\": { \"label\": \"web\", \"onForward\": \"openBrowser\" } }`; a single port beats a range.",
    ),
    (
        "json.schemas",
        "list of `{ fileMatch, url }`",
        "`[]`",
        "Associate JSON files with a schema (URL or path relative to the workspace). Ignored in untrusted folders.",
    ),
    ("yaml.schemas", "object of schema → globs", "`{}`", "Associate YAML files with a schema. Ignored in untrusted folders."),
    (
        "lsp.servers",
        "object of language → `{ command, args, settings, initializationOptions }` or `null`",
        "built-in servers",
        "Replace, configure or turn off (`null`) the language server of a language. `settings` is what the server reads as its configuration (dotted keys are nested objects; a change reaches a running server without a restart), `initializationOptions` is sent when it starts; without `command` the default server is used. Keys: `rust`, `c`, `go`, `python`, `typescript`, `java`, `csharp`, `php`, `ruby`, `kotlin`, `swift`, `lua`, `bash`, `html`, `css`; `json`, `yaml` and `toml` have no default and are opt-in. Ignored in untrusted folders.",
    ),
    (
        "extensions.registries",
        "list of `{ name, url, root-keys, threshold }`",
        "`[]`",
        "Extension registries besides the public one, e.g. a company's own `yard`: a short `name`, its `https://` address, the hex public keys that sign its `root.json` and how many of them must (default: all). User settings only.",
    ),
    ("spelling.languages", "list of dictionary ids", "`[\"en\"]`", "Dictionaries used together; install more with *Spelling: Install Dictionary…*."),
    (
        "rust.features",
        "list of feature names",
        "`[]`",
        "Cargo features Run, Debug, the tasks and rust-analyzer build with, besides a target's required features; rust-analyzer gets those some package declares, unless your `rust-analyzer.cargo.features` says otherwise. *Rust: Select Features…* sets it.",
    ),
    (
        "rust.semanticModifiers",
        "list of `unsafe`, `mutable`, `consumed`",
        "`[\"unsafe\"]`",
        "Which semantic token modifiers from rust-analyzer are drawn over the colours: `unsafe` is underlined in the warning colour, `mutable` is underlined and `consumed` (a value moved out by that use) is in italics. Needs `editor.semanticHighlighting`.",
    ),
    ("workbench.colorCustomizations", "object", "`{}`", "Override single colour roles; an entry in `[Theme Name]` applies to that theme only."),
];
